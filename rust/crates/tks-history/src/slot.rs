//! The statements of a slot and the walk that turns them into episodes (`tks/history.py`, "statements of a slot"; `_groups`,
//! `episodes`, `_label_sections`, `item_episodes`). Pure apart from [`slot_rows`], [`statement`] (registry lookups) and the document
//! texts read for rule L.

use crate::rows::quote_of;
use crate::util::{day, s, t};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tks_core::CollectBTree;
use tks_core::SortDyn;
use tks_dates::items::py::chars;
use tks_engine::read::Retriever;
use tks_ontology::{DERIVED, ELIGIBLE_MODES};
use tks_search::doccat::row_doc;
use tks_search::query::Registry as _;
use tks_store::{Result, Row};
use tks_textnorm::{casefold, is_py_space, loose_key};

/// A `(first day, last day)` span of a target date.
pub type Span = (String, String);

/// One statement of a slot (`_statement`).
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // the reference's statement dict
pub struct Stmt {
    pub fact_id: String,
    pub value: String,
    pub raw: Option<String>,
    pub valid_from: Option<String>,
    pub span: Option<Span>,
    pub observed_at: String,
    pub doc_id: String,
    pub quote: Option<String>,
    pub mode: String,
    pub confirmed: bool,
    pub eligible: bool,
    pub cue: bool,
    pub item: Option<String>,
    pub item_label: Option<String>,
    pub item_rule: Option<&'static str>,
    pub date_other_clause: Option<String>,
    pub revision: Option<i64>,
    pub withdrawn_in_revision: Option<i64>,
}

fn norm_value(predicate: &str, v: Option<&str>) -> String {
    let x = v.unwrap_or("").trim_matches(is_py_space);
    if predicate == "status" {
        casefold(x)
    } else {
        x.to_string()
    }
}

fn is_iso10(v: &str) -> bool {
    let c: Vec<char> = v.chars().collect();
    c.len() == 10
        && c.iter().enumerate().all(|(k, ch)| {
            if k == 4 || k == 7 {
                *ch == '-'
            } else {
                unicode_general_category::get_general_category(*ch)
                    == unicode_general_category::GeneralCategory::DecimalNumber
            }
        })
}

static YEAR_END: std::sync::LazyLock<tks_dates::pyre::Regex> = std::sync::LazyLock::new(|| {
    tks_dates::items::py::constant(
        r"^\s*(?:eoy|end\s+of\s+(?:the\s+)?(?:year|calendar\s+year)|year[\s-]+end)\W*(?:cy)?'?(\d{2}|\d{4})\s*$",
        true,
    )
});

fn digits_value(x: &str) -> Option<i64> {
    let mut n: i64 = 0;
    for c in x.chars() {
        n = n * 10 + i64::from(c.to_digit(10)?);
    }
    Some(n)
}

/// `_text_span`: the span of a target date the extractor left as text (a year end, a quarter or half with its year).
fn text_span(v: &str) -> Option<Span> {
    let vc = chars(v);
    if let Some(m) = YEAR_END.match_start(&vc) {
        let g = m.text(&vc, 1)?;
        let y = digits_value(&g)? + if g.chars().count() == 2 { 2000 } else { 0 };
        return Some((format!("{y}-12-31"), format!("{y}-12-31")));
    }
    if vc.len() > 20 {
        return None;
    }
    let p = tks_dates::parse_partial(v, None).ok()??;
    let (period, year) = (p.period.as_ref()?, p.year?);
    let (a, b) = tks_dates::period_bounds(period, year)?;
    Some((a.format("%Y-%m-%d").to_string(), b.format("%Y-%m-%d").to_string()))
}

/// `_span(r)`: the `(first day, last day)` of a target date: the period of its date basis (`end`), else the day itself.
fn span_of(r: &Row) -> Option<Span> {
    let obj = s(r, "object").unwrap_or("");
    let v: String = obj.chars().take(10).collect();
    if !is_iso10(&v) {
        return text_span(obj);
    }
    let b: Value = tks_core::json::parse_str(t(r, "date_basis").unwrap_or("null")).unwrap_or(Value::Null);
    let end = b.get("object").and_then(|o| o.get("end")).and_then(Value::as_str);
    let end10: Option<String> = end.map(|e| e.chars().take(10).collect());
    let last = match end10 {
        Some(e) if e > v => e,
        _ => v.clone(),
    };
    Some((v, last))
}

/// `_compatible(a, b)`: two target dates that are one date at another precision (one is a period and they overlap).
#[must_use]
pub fn compatible(a: Option<&Span>, b: Option<&Span>) -> bool {
    let (Some(a), Some(b)) = (a, b) else { return false };
    if a.0 == a.1 && b.0 == b.1 {
        return false;
    }
    a.0 <= b.1 && b.0 <= a.1
}

/// `slot_rows`: `[(row, confirmed)]` of one slot: the confirmed facts and, with `include_unconfirmed`, the open staged facts whose
/// endpoint is the entity or a surface naming it. Dismissed claims are left out.
pub fn slot_rows(
    rt: &Retriever<'_>,
    subject: Option<&str>,
    predicate: &str,
    via_object: bool,
    include_unconfirmed: bool,
    surface: Option<&str>,
) -> Result<Vec<(Row, bool)>> {
    let st = rt.store;
    let mut out: Vec<(Row, bool)> = Vec::new();
    if let Some(subj) = subject.filter(|x| !x.is_empty()) {
        let sql = if via_object {
            "SELECT * FROM facts WHERE predicate=? AND object_entity_id=? ORDER BY fact_id"
        } else {
            "SELECT * FROM facts WHERE subject=? AND predicate=? ORDER BY fact_id"
        };
        let params = if via_object {
            [json!(predicate), json!(subj)]
        } else {
            [json!(subj), json!(predicate)]
        };
        for r in st.query(sql, &params)? {
            if !rt.dismissed.contains(s(&r, "claim_key").unwrap_or("")) {
                out.push((r, true));
            }
        }
    }
    if include_unconfirmed && st.has_table("staged_facts")? {
        let key = loose_key(surface.unwrap_or(""), false);
        let subject = subject.filter(|x| !x.is_empty());
        for r in st.query(
            "SELECT * FROM staged_facts WHERE predicate=? AND status='open' ORDER BY fact_id",
            &[json!(predicate)],
        )? {
            if rt.dismissed.contains(s(&r, "claim_key").unwrap_or("")) {
                continue;
            }
            let e = if via_object {
                t(&r, "object_entity_id")
            } else {
                t(&r, "subject_entity_id")
            };
            let surf = if via_object {
                t(&r, "object_surface")
            } else {
                t(&r, "subject_surface").or_else(|| if e.is_some() { None } else { t(&r, "subject") })
            };
            let ok = if subject.is_some() && e == subject {
                true
            } else if e.is_none()
                && let Some(sf) = surf
            {
                match subject {
                    Some(subj) => rt.exact_entities(sf).contains(subj),
                    None => !key.is_empty() && loose_key(sf, false) == key,
                }
            } else {
                false
            };
            if ok {
                out.push((r, false));
            }
        }
    }
    Ok(out)
}

/// `_statement`: one statement of a slot. `forms` (the names of the slot's subject) turns on the date-of-another-clause projection
/// and the item the statement is about.
#[must_use]
pub fn statement(
    rt: &Retriever<'_>,
    r: &Row,
    confirmed: bool,
    predicate: &str,
    via_object: bool,
    forms: Option<&[String]>,
) -> Stmt {
    let q = quote_of(if confirmed { "fact" } else { "staged" }, r);
    let val: Option<String> = if via_object {
        if confirmed {
            s(r, "subject").map(str::to_string)
        } else {
            t(r, "subject_entity_id")
                .or_else(|| t(r, "subject_surface"))
                .or_else(|| s(r, "subject"))
                .map(str::to_string)
        }
    } else {
        t(r, "object_entity_id")
            .or_else(|| s(r, "object"))
            .map(str::to_string)
    };
    let mut mode = s(r, "assertion_mode").unwrap_or("").to_string();
    let mut other = None;
    if let Some(f) = forms
        && predicate == "target_date"
        && mode != "HEDGED"
    {
        other = tks_dates::items::other_clause(q.as_deref(), f);
        if other.is_some() {
            mode = "HEDGED".into();
        }
    }
    let eligible = ELIGIBLE_MODES.contains(&mode.as_str())
        && t(r, "valid_from").is_some()
        && s(r, "source_fidelity") != Some(DERIVED);
    let span = if predicate == "target_date" {
        span_of(r)
    } else {
        None
    };
    let cue = q
        .as_deref()
        .is_some_and(|x| !x.is_empty() && tks_dates::items::cues::has_change_cue(x));
    let fact_id = s(r, "fact_id").unwrap_or("").to_string();
    let mut st = Stmt {
        fact_id: fact_id.clone(),
        value: norm_value(predicate, val.as_deref()),
        raw: val,
        valid_from: s(r, "valid_from").map(str::to_string),
        span,
        observed_at: day(s(r, "observed_at")),
        doc_id: row_doc(s(r, "doc_id"), s(r, "source_doc")),
        quote: q.clone(),
        mode,
        confirmed,
        eligible,
        cue,
        item: None,
        item_label: None,
        item_rule: None,
        date_other_clause: other,
        revision: None,
        withdrawn_in_revision: None,
    };
    if let Some(f) = forms {
        let mut forms: Vec<String> = f.to_vec();
        let own = if via_object {
            t(r, "object_surface")
        } else {
            t(r, "subject_surface")
        };
        if let Some(o) = own
            && !forms.iter().any(|x| x == o)
        {
            forms.push(o.to_string());
        }
        let milestone = milestone_of(t(r, "qualifiers_json"));
        if let Some(it) = tks_dates::items::item_of(q.as_deref(), &forms, predicate, milestone.as_deref()) {
            st.item = Some(it.key);
            st.item_label = Some(it.label);
            st.item_rule = Some(it.rule);
        }
    }
    if rt.rev.active
        && let Some(inf) = rt.rev.info(
            if confirmed { "fact" } else { "staged" },
            s(r, "source_doc"),
            &fact_id,
        )
    {
        st.revision = inf.get("revision").and_then(Value::as_i64);
        st.withdrawn_in_revision = inf
            .get("withdrawn_in_revision")
            .and_then(Value::as_i64)
            .filter(|w| *w != 0);
    }
    st
}

/// `dict(x.split("=", 1) for x in json.loads(qualifiers_json or "[]"))["milestone"]`; an unreadable list gives no qualifiers.
fn milestone_of(q: Option<&str>) -> Option<String> {
    let v: Value = tks_core::json::parse_str(q.unwrap_or("[]")).ok()?;
    let mut out: Option<String> = None;
    for x in v.as_array()? {
        let x = x.as_str()?;
        let (k, val) = x.split_once('=')?;
        if k == "milestone" {
            out = Some(val.to_string());
        }
    }
    out
}

/// `_order_key` of a statement.
pub type OrderKey = (String, String, String, i64, String);

/// `_order_key`.
#[must_use]
pub fn order_key(s: &Stmt) -> OrderKey {
    (
        s.valid_from
            .clone()
            .filter(|x| !x.is_empty())
            .unwrap_or_else(|| s.observed_at.clone()),
        s.observed_at.clone(),
        s.doc_id.clone(),
        s.revision.filter(|r| *r != 0).unwrap_or(1),
        s.fact_id.clone(),
    )
}

/// The statements of one document revision and one `valid_from` day (`_groups`).
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // the reference's group dict
pub struct Group {
    pub stmts: Vec<Stmt>,
    pub doc_id: String,
    pub revision: Option<i64>,
    pub valid_from: Option<String>,
    pub observed_at: String,
    pub eligible: bool,
    pub mixed: bool,
    pub value: String,
    pub values: Vec<String>,
    pub cue: bool,
    pub confirmed: bool,
    pub lead: usize,
    pub spans: Vec<Span>,
    pub role: Option<&'static str>,
    pub same_day_conflict: bool,
}

impl Group {
    #[must_use]
    pub fn lead(&self) -> &Stmt {
        &self.stmts[self.lead]
    }
}

/// `_groups(stmts)`: groups in time order.
#[must_use]
pub fn groups(stmts: &[Stmt]) -> Vec<Group> {
    let mut sorted: Vec<&Stmt> = stmts.iter().collect();
    sorted.sort_by_cached_key_dyn(|x| order_key(x));
    let mut out: Vec<Group> = Vec::new();
    let mut by: BTreeMap<(String, i64, String, bool), usize> = BTreeMap::new();
    for x in sorted {
        let k = (
            x.doc_id.clone(),
            x.revision.filter(|r| *r != 0).unwrap_or(1),
            x.valid_from.clone().unwrap_or_default(),
            x.eligible,
        );
        let gi = *by.entry(k).or_insert_with(|| {
            out.push(Group {
                stmts: Vec::new(),
                doc_id: x.doc_id.clone(),
                revision: x.revision,
                valid_from: x.valid_from.clone(),
                observed_at: x.observed_at.clone(),
                eligible: x.eligible,
                mixed: false,
                value: String::new(),
                values: Vec::new(),
                cue: false,
                confirmed: false,
                lead: 0,
                spans: Vec::new(),
                role: None,
                same_day_conflict: false,
            });
            out.len() - 1
        });
        out[gi].stmts.push(x.clone());
    }
    for g in &mut out {
        // D38: a retraction ends its value, it does not state it: in a group that also states a value (`I'm taking over X from
        // Ivo`: Ivo retracted, the writer stated), the group's value is what it states, so the walk sees the change
        let states = |x: &Stmt| x.mode != tks_ontology::RETRACTION;
        let any_stated = g.stmts.iter().any(states);
        let mut vals: Vec<String> = g
            .stmts
            .iter()
            .filter(|x| !any_stated || states(x))
            .map(|x| x.value.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let cued: Vec<String> = g
            .stmts
            .iter()
            .filter(|x| x.cue && (!any_stated || states(x)))
            .map(|x| x.value.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if vals.len() > 1 && cued.len() == 1 {
            vals.clone_from(&cued);
        }
        g.mixed = vals.len() > 1;
        g.value = if vals.len() == 1 {
            vals[0].clone()
        } else {
            vals.join(" + ")
        };
        g.cue = !cued.is_empty();
        g.confirmed = g.stmts.iter().any(|x| x.confirmed);
        g.lead = g
            .stmts
            .iter()
            .position(|x| vals.contains(&x.value) && (x.cue || cued.is_empty()))
            .unwrap_or(0);
        g.spans = g
            .stmts
            .iter()
            .filter(|x| vals.contains(&x.value))
            .filter_map(|x| x.span.clone())
            .collect();
        g.values = vals;
    }
    out
}

/// One episode: a value from the statement that brought it to the one that replaced it.
#[derive(Debug, Clone)]
pub struct Episode {
    pub value: String,
    pub span: Option<Span>,
    pub start: usize,
    pub restated: Vec<usize>,
    pub stale: Vec<usize>,
    pub superseded_by: Option<usize>,
    pub contested: bool,
    pub contested_by: Vec<usize>,
    pub mixed: Option<Vec<String>>,
}

/// The walk over the statements of one item: `{episodes, groups, current}`.
#[derive(Debug, Clone, Default)]
pub struct Walk {
    pub episodes: Vec<Episode>,
    pub groups: Vec<Group>,
}

impl Walk {
    #[must_use]
    pub fn current(&self) -> Option<&Episode> {
        self.episodes.last()
    }

    /// Groups with `role`.
    #[must_use]
    pub fn count_role(&self, role: &str) -> usize {
        self.groups.iter().filter(|g| g.role == Some(role)).count()
    }
}

fn restates(g: &Group, e: &Episode) -> bool {
    if g.value == e.value || (g.values.len() > 1 && g.values.contains(&e.value)) {
        return true;
    }
    g.spans.iter().any(|sp| compatible(Some(sp), e.span.as_ref()))
}

/// `_day(g)`.
#[must_use]
pub fn gday(g: &Group) -> String {
    g.valid_from
        .clone()
        .filter(|x| !x.is_empty())
        .unwrap_or_else(|| g.observed_at.clone())
}

/// `_gkey(g)`.
#[must_use]
pub fn gkey(g: &Group) -> (String, String, String, i64) {
    (
        gday(g),
        g.observed_at.clone(),
        g.doc_id.clone(),
        g.revision.filter(|r| *r != 0).unwrap_or(1),
    )
}

/// `max(seq, key=_gkey)`: the first maximal group.
#[must_use]
pub fn max_gkey(groups: &[Group], idx: &[usize]) -> usize {
    let mut best = idx[0];
    for &k in &idx[1..] {
        if gkey(&groups[k]) > gkey(&groups[best]) {
            best = k;
        }
    }
    best
}

/// `episodes(stmts, mixing)`: the walk of the module docstring over the statements of ONE item.
#[must_use]
#[allow(clippy::too_many_lines)] // one function in the reference
pub fn episodes(stmts: &[Stmt], mixing: bool) -> Walk {
    let mut gs = groups(stmts);
    let mut eps: Vec<Episode> = Vec::new();
    let mut old: BTreeSet<String> = BTreeSet::new();
    let mut old_spans: Vec<Span> = Vec::new();
    for gi in 0..gs.len() {
        if !gs[gi].eligible {
            gs[gi].role = Some("evidence");
            continue;
        }
        let v = gs[gi].value.clone();
        let span = if gs[gi].values.len() == 1 {
            gs[gi].spans.first().cloned()
        } else {
            None
        };
        let Some(ci) = eps.len().checked_sub(1) else {
            gs[gi].role = Some("initial");
            eps.push(Episode {
                value: v,
                span,
                start: gi,
                restated: Vec::new(),
                stale: Vec::new(),
                superseded_by: None,
                contested: false,
                contested_by: Vec::new(),
                mixed: None,
            });
            continue;
        };
        if restates(&gs[gi], &eps[ci]) {
            gs[gi].role = Some("restated");
            eps[ci].restated.push(gi);
        } else if (old.contains(&v)
            || gs[gi]
                .spans
                .iter()
                .any(|sp| old_spans.iter().any(|o| compatible(Some(sp), Some(o)))))
            && !gs[gi].cue
        {
            gs[gi].role = Some("restated_old");
            eps[ci].stale.push(gi);
        } else {
            gs[gi].role = Some("change");
            eps[ci].superseded_by = Some(gi);
            if let Some(sp) = eps[ci].span.clone() {
                old_spans.push(sp);
            }
            let st = eps[ci].start;
            if gs[st].valid_from == gs[gi].valid_from
                && gs[st].doc_id != gs[gi].doc_id
                && !gs[gi].cue
                && eps[ci].restated.is_empty()
            {
                eps[ci].contested = true;
                gs[gi].same_day_conflict = true;
            }
            old.insert(eps[ci].value.clone());
            let same_day: Vec<usize> = eps[ci]
                .restated
                .iter()
                .copied()
                .filter(|&x| {
                    gs[x].valid_from == gs[gi].valid_from && gs[x].doc_id != gs[gi].doc_id && !gs[x].cue
                })
                .collect();
            for x in &same_day {
                eps[ci].restated.retain(|y| y != x);
                gs[*x].role = Some("restated_old");
            }
            let contested = gs[gi].same_day_conflict;
            eps.push(Episode {
                value: v,
                span,
                start: gi,
                restated: Vec::new(),
                stale: same_day,
                superseded_by: None,
                contested,
                contested_by: Vec::new(),
                mixed: None,
            });
        }
    }
    for e in &mut eps {
        if e.contested && !e.restated.is_empty() {
            e.contested = false;
        }
        let said: Vec<usize> = std::iter::once(e.start)
            .chain(e.restated.iter().copied())
            .collect();
        let unanswered: Vec<usize> = e
            .stale
            .iter()
            .copied()
            .filter(|&x| !said.iter().any(|&y| gday(&gs[y]) > gday(&gs[x])))
            .collect();
        if !unanswered.is_empty() && e.superseded_by.is_none() {
            e.contested = true;
            e.contested_by = unanswered;
        }
    }
    let n = eps.len();
    if n >= 2 && eps[n - 1].contested && gs[eps[n - 1].start].same_day_conflict {
        eps[n - 2].contested = true;
    }
    if mixing {
        for e in &mut eps {
            let said: Vec<usize> = std::iter::once(e.start)
                .chain(e.restated.iter().copied())
                .collect();
            let last = max_gkey(&gs, &said);
            if gs[last].mixed || (gs[e.start].mixed && e.restated.is_empty()) {
                e.contested = true;
                let src = if gs[last].mixed {
                    &gs[last].values
                } else {
                    &gs[e.start].values
                };
                e.mixed = Some(src.iter().cloned().collect::<BTreeSet<_>>().into_iter().collect());
            }
        }
    }
    Walk {
        episodes: eps,
        groups: gs,
    }
}

/// `MIXING_PREDICATES`: single-value predicates whose mixed documents contest the value.
pub const MIXING_PREDICATES: [&str; 2] = ["target_date", "status"];

/// The texts of document revisions read for rule L (`_doc_text`), memoised per retriever.
fn doc_text(rt: &Retriever<'_>, doc_id: &str, revision: i64) -> Option<String> {
    let cache = rt.memo("_history_doc_text", || {
        std::cell::RefCell::new(BTreeMap::<(String, i64), Option<String>>::new())
    });
    let k = (doc_id.to_string(), revision);
    if let Some(v) = cache.borrow().get(&k) {
        return v.clone();
    }
    let mut txt = tks_engine::revisions::revision_text(rt.store, doc_id, revision)
        .ok()
        .flatten();
    if txt.is_none()
        && let Some(dir) = rt.catalog.docs_dir()
    {
        let mut cands: Vec<String> = Vec::new();
        if let Some(f) = rt
            .catalog
            .entry(doc_id)
            .and_then(|m| m.get("file"))
            .and_then(Value::as_str)
        {
            cands.push(f.to_string());
        }
        cands.push(format!("{doc_id}.md"));
        for c in cands {
            let p = dir.join(c);
            if p.is_file() {
                txt = std::fs::read(&p)
                    .ok()
                    .map(|b| String::from_utf8_lossy(&b).into_owned());
                break;
            }
        }
    }
    let mut c = cache.borrow_mut();
    if c.len() > 256 {
        c.clear();
    }
    c.insert(k, txt.clone());
    txt
}

/// `_label_sections` (rule L): when one document revision states several values of one item, each statement takes its section label.
fn label_sections(rt: &Retriever<'_>, stmts: &mut [Stmt]) {
    let mut order: Vec<(String, i64, Option<String>)> = Vec::new();
    let mut by: BTreeMap<(String, i64, Option<String>), Vec<usize>> = BTreeMap::new();
    for (k, x) in stmts.iter().enumerate() {
        if x.eligible {
            let key = (
                x.doc_id.clone(),
                x.revision.filter(|r| *r != 0).unwrap_or(1),
                x.item.clone(),
            );
            by.entry(key.clone()).or_insert_with(|| {
                order.push(key);
                Vec::new()
            });
            if let Some(v) = by.get_mut(
                &order
                    .iter()
                    .find(|o| {
                        **o == (
                            x.doc_id.clone(),
                            x.revision.filter(|r| *r != 0).unwrap_or(1),
                            x.item.clone(),
                        )
                    })
                    .cloned()
                    .unwrap_or_default(),
            ) {
                v.push(k);
            }
        }
    }
    for key in order {
        let ss = &by[&key];
        let distinct: BTreeSet<&String> = ss.iter().map(|&k| &stmts[k].value).collect();
        if distinct.len() < 2 || ss.iter().any(|&k| stmts[k].cue) {
            continue;
        }
        let Some(text) = doc_text(rt, &key.0, key.1) else {
            continue;
        };
        if text.is_empty() {
            continue;
        }
        let labels: BTreeMap<String, Option<String>> = ss
            .iter()
            .map(|&k| {
                (
                    stmts[k].fact_id.clone(),
                    tks_dates::items::section_label(Some(&text), stmts[k].quote.as_deref()),
                )
            })
            .collect_btree();
        let distinct_labels: BTreeSet<String> = labels
            .values()
            .flatten()
            .filter(|l| !l.is_empty())
            .map(|l| casefold(l))
            .collect();
        if distinct_labels.len() < 2 {
            continue;
        }
        for &k in ss {
            if let Some(Some(lb)) = labels
                .get(&stmts[k].fact_id)
                .filter(|l| l.as_ref().is_some_and(|x| !x.is_empty()))
            {
                let x = &mut stmts[k];
                let base = x.item_label.clone();
                x.item = Some(format!(
                    "section: {}{}",
                    casefold(lb),
                    x.item.as_ref().map(|i| format!(" / {i}")).unwrap_or_default()
                ));
                x.item_label = Some(format!(
                    "{lb}{}",
                    base.map(|b| format!(" / {b}")).unwrap_or_default()
                ));
                x.item_rule = Some("L");
            }
        }
    }
}

/// One item of a slot: `(key, label, rule, walk)`.
pub type ItemWalk = (String, String, Option<&'static str>, Walk);

/// `item_episodes`: the statements split by the item they are about, one walk per item; `main` is the walk of the subject itself.
pub fn item_episodes(
    rt: Option<&Retriever<'_>>,
    stmts: &mut [Stmt],
    predicate: &str,
) -> (Option<Walk>, Vec<ItemWalk>) {
    if let Some(rt) = rt {
        label_sections(rt, stmts);
    }
    let mut keys: Vec<String> = Vec::new();
    for x in stmts.iter_mut() {
        if let Some(k) = x.item.clone() {
            let k = keys
                .iter()
                .find(|y| tks_dates::items::same_item(y, &k))
                .cloned()
                .unwrap_or(k);
            if !keys.contains(&k) {
                keys.push(k.clone());
            }
            x.item = Some(k);
        }
    }
    let mut order: Vec<Option<String>> = Vec::new();
    let mut by: BTreeMap<Option<String>, Vec<Stmt>> = BTreeMap::new();
    for x in stmts.iter() {
        if !by.contains_key(&x.item) {
            order.push(x.item.clone());
        }
        by.entry(x.item.clone()).or_default().push(x.clone());
    }
    let mixing = MIXING_PREDICATES.contains(&predicate);
    let main = by.remove(&None).map(|ss| episodes(&ss, mixing));
    let mut items: Vec<(ItemWalk, OrderKey)> = Vec::new();
    for k in order.into_iter().flatten() {
        let ss = by.remove(&Some(k.clone())).unwrap_or_default();
        let mut lead = 0;
        for (j, x) in ss.iter().enumerate() {
            if order_key(x) > order_key(&ss[lead]) {
                lead = j;
            }
        }
        let label = ss[lead].item_label.clone().unwrap_or_else(|| k.clone());
        let rule = ss[lead].item_rule;
        let ok = order_key(&ss[lead]);
        items.push(((k, label, rule, episodes(&ss, mixing)), ok));
    }
    items.sort_by_dyn(|a, b| b.1.cmp(&a.1));
    (main, items.into_iter().map(|(w, _)| w).collect())
}

/// `_delta_days(a, b)`.
#[must_use]
pub fn delta_days(a: Option<&str>, b: Option<&str>) -> Option<i64> {
    let (a, b) = (crate::util::iso_day(a?)?, crate::util::iso_day(b?)?);
    Some((b - a).num_days())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(id: &str, value: &str, vf: &str, doc: &str, cue: bool) -> Stmt {
        Stmt {
            fact_id: id.into(),
            value: value.into(),
            raw: Some(value.into()),
            valid_from: Some(vf.into()),
            span: Some((value.into(), value.into())),
            observed_at: vf.into(),
            doc_id: doc.into(),
            quote: None,
            mode: "OBSERVATION".into(),
            confirmed: true,
            eligible: true,
            cue,
            item: None,
            item_label: None,
            item_rule: None,
            date_other_clause: None,
            revision: None,
            withdrawn_in_revision: None,
        }
    }

    #[test]
    fn change_restatement_and_stale() {
        let w = episodes(
            &[
                st("a", "2026-05-01", "2026-01-01", "d1", false),
                st("b", "2026-06-01", "2026-02-01", "d2", true),
                st("c", "2026-05-01", "2026-03-01", "d3", false),
                st("d", "2026-06-01", "2026-04-01", "d4", false),
            ],
            true,
        );
        assert_eq!(w.episodes.len(), 2);
        let cur = w
            .current()
            .map(|e| (e.value.clone(), e.contested, e.stale.len(), e.restated.len()));
        assert_eq!(cur, Some(("2026-06-01".into(), false, 1, 1)));
        assert_eq!(w.count_role("restated_old"), 1);
    }

    #[test]
    fn a_stale_restatement_left_unanswered_contests() {
        let w = episodes(
            &[
                st("a", "x", "2026-01-01", "d1", false),
                st("b", "y", "2026-02-01", "d2", true),
                st("c", "x", "2026-03-01", "d3", false),
            ],
            false,
        );
        assert!(
            w.current()
                .is_some_and(|e| e.contested && e.contested_by.len() == 1)
        );
    }

    #[test]
    fn periods_are_compatible() {
        let m = ("2026-05-01".to_string(), "2026-05-31".to_string());
        let d = ("2026-05-14".to_string(), "2026-05-14".to_string());
        assert!(compatible(Some(&m), Some(&d)));
        assert!(!compatible(Some(&d), Some(&d)));
        assert_eq!(
            text_span("EOY 2026"),
            Some(("2026-12-31".into(), "2026-12-31".into()))
        );
    }
}
