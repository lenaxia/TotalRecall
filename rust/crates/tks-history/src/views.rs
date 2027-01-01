//! The history views of `facts.history` (`tks/history.py`, "rendering" and "the views"): `slot_history`, `change_events` (slips,
//! owner history), `decision_chains`, the `history` dispatch and the text view `format_history`.

use crate::rows::{RowSet, doc_rows, known, known_valid};
use crate::slot::{
    Episode, Group, Stmt, Walk, delta_days, groups, item_episodes, max_gkey, slot_rows, statement,
};
use crate::util::{Obj, bad, check_date, check_limit, day, int_or_zero, js, round2, s, t, truthy};
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use tks_core::Error;
use tks_core::SortDyn;
use tks_dates::items::cues::REVERSAL_RX;
use tks_dates::items::py::chars;
use tks_engine::read::Retriever;
use tks_engine::retrieve::resolve_subject;
use tks_ontology::ELIGIBLE_MODES;
use tks_store::Row;
use tks_textnorm::loose_key;

pub const LIMIT_DEFAULT: i64 = 50;
pub const LIMIT_MAX: i64 = 500;
pub const RESTATED_SHOWN: usize = 3;
pub const TOPIC_MIN: f64 = 0.5;
pub const REPLACED_MIN: f64 = 0.75;
pub const ITEMS_SHOWN: usize = 10;

type R<T> = Result<T, Error>;

/// `_Docs`: document date / title lookups for the rows a view returns.
pub struct Docs<'r, 'a> {
    rt: &'r Retriever<'a>,
    cache: RefCell<BTreeMap<String, (Value, Value)>>,
}

impl std::fmt::Debug for Docs<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Docs").finish_non_exhaustive()
    }
}

impl<'r, 'a> Docs<'r, 'a> {
    #[must_use]
    pub fn new(rt: &'r Retriever<'a>) -> Self {
        Self {
            rt,
            cache: RefCell::new(BTreeMap::new()),
        }
    }

    /// `(doc_date, doc_title)`.
    #[must_use]
    pub fn get(&self, doc_id: &str) -> (Value, Value) {
        if let Some(v) = self.cache.borrow().get(doc_id) {
            return v.clone();
        }
        let it = self.rt.catalog.item(doc_id, false);
        let v = (
            it.get("date").cloned().unwrap_or(Value::Null),
            it.get("title").cloned().unwrap_or(Value::Null),
        );
        self.cache.borrow_mut().insert(doc_id.to_string(), v.clone());
        v
    }

    #[must_use]
    pub fn title(&self, doc_id: &str) -> Value {
        self.get(doc_id).1
    }
}

/// `_name(rt, v)`.
#[must_use]
pub fn name(rt: &Retriever<'_>, v: Option<&str>) -> Value {
    v.filter(|x| !x.is_empty())
        .and_then(|x| rt.names.get(x))
        .map_or(Value::Null, |n| json!(n))
}

fn opt_js(v: Option<&String>) -> Value {
    js(v.map(String::as_str))
}

/// `_show_value(rt, predicate, g)`: `{value, name?}`.
fn show_value(rt: &Retriever<'_>, g: &Group) -> Obj {
    let lead = g.lead();
    let mut out = Obj::new();
    if g.values.len() == 1 {
        out.insert("value".into(), opt_js(lead.raw.as_ref()));
        let nm = name(rt, lead.raw.as_deref());
        if !nm.is_null() {
            out.insert("name".into(), nm);
        }
    } else {
        out.insert("value".into(), json!(g.value));
    }
    out
}

fn show_value_str(rt: &Retriever<'_>, g: &Group) -> Value {
    show_value(rt, g).remove("value").unwrap_or(Value::Null)
}

fn stmt_out(rt: &Retriever<'_>, docs: &Docs<'_, '_>, g: &Group, with_quote: bool) -> Obj {
    let lead = g.lead();
    let mut out = show_value(rt, g);
    out.insert("valid_from".into(), opt_js(g.valid_from.as_ref()));
    out.insert("stated_on".into(), json!(g.observed_at));
    out.insert("doc_id".into(), json!(g.doc_id));
    out.insert("doc_title".into(), docs.title(&g.doc_id));
    out.insert("role".into(), js(g.role));
    out.insert("fact_id".into(), json!(lead.fact_id));
    out.insert("confirmed".into(), json!(g.confirmed));
    if let Some(r) = g.revision.filter(|r| *r != 0) {
        out.insert("revision".into(), json!(r));
    }
    if let Some(w) = lead.withdrawn_in_revision {
        out.insert("withdrawn_in_revision".into(), json!(w));
    }
    if with_quote {
        out.insert("quote".into(), opt_js(lead.quote.as_ref()));
    }
    if g.values.len() > 1 {
        out.insert("values".into(), json!(g.values));
    }
    if !ELIGIBLE_MODES.contains(&lead.mode.as_str()) {
        out.insert("mode".into(), json!(lead.mode));
    }
    out
}

fn tail<T>(v: &[T], n: usize) -> &[T] {
    &v[v.len().saturating_sub(n)..]
}

fn episode_out(rt: &Retriever<'_>, docs: &Docs<'_, '_>, w: &Walk, e: &Episode, restated_shown: usize) -> Obj {
    let gs = &w.groups;
    let start = &gs[e.start];
    let mut out = show_value(rt, start);
    out.insert("since".into(), opt_js(start.valid_from.as_ref()));
    out.insert("stated_in".into(), Value::Object(stmt_out(rt, docs, start, true)));
    out.insert("restated".into(), json!(e.restated.len()));
    let shown: Vec<Value> = if restated_shown > 0 {
        tail(&e.restated, restated_shown)
            .iter()
            .map(|&k| Value::Object(stmt_out(rt, docs, &gs[k], false)))
            .collect()
    } else {
        Vec::new()
    };
    out.insert("restated_in".into(), Value::Array(shown));
    if !e.stale.is_empty() {
        // `e["stale"][-restated_shown or 1:]`: the last `restated_shown`, and with 0 every one but the first (`[1:]`)
        let picked: &[usize] = if restated_shown == 0 {
            &e.stale[1..]
        } else {
            tail(&e.stale, restated_shown)
        };
        out.insert(
            "stale_restatements".into(),
            Value::Array(
                picked
                    .iter()
                    .map(|&k| Value::Object(stmt_out(rt, docs, &gs[k], true)))
                    .collect(),
            ),
        );
    }
    if let Some(sb) = e.superseded_by {
        let g = &gs[sb];
        let mut o = show_value(rt, g);
        o.insert("on".into(), opt_js(g.valid_from.as_ref()));
        o.insert("doc_id".into(), json!(g.doc_id));
        o.insert("fact_id".into(), json!(g.lead().fact_id));
        out.insert("superseded_by".into(), Value::Object(o));
        out.insert("until".into(), opt_js(g.valid_from.as_ref()));
    }
    if e.contested {
        out.insert("contested".into(), json!(true));
        if let Some(m) = &e.mixed {
            out.insert("mixed".into(), json!(m));
        }
        if !e.contested_by.is_empty() {
            out.insert(
                "contested_by".into(),
                Value::Array(
                    tail(&e.contested_by, 3)
                        .iter()
                        .map(|&k| Value::Object(stmt_out(rt, docs, &gs[k], true)))
                        .collect(),
                ),
            );
        }
    }
    out
}

fn current_out(rt: &Retriever<'_>, docs: &Docs<'_, '_>, w: &Walk, e: &Episode) -> Obj {
    let gs = &w.groups;
    let said: Vec<usize> = std::iter::once(e.start)
        .chain(e.restated.iter().copied())
        .collect();
    let last = &gs[max_gkey(gs, &said)];
    let start = &gs[e.start];
    let mut out = show_value(rt, start);
    out.insert("since".into(), opt_js(start.valid_from.as_ref()));
    out.insert("doc_id".into(), json!(start.doc_id));
    out.insert("quote".into(), opt_js(start.lead().quote.as_ref()));
    out.insert("last_stated".into(), json!(last.observed_at));
    out.insert("last_doc_id".into(), json!(last.doc_id));
    out.insert(
        "state".into(),
        json!(if e.contested { "contested" } else { "settled" }),
    );
    if let Some(m) = &e.mixed {
        out.insert("mixed".into(), json!(m));
    }
    if !e.contested_by.is_empty() {
        out.insert(
            "contested_by".into(),
            Value::Array(
                tail(&e.contested_by, 3)
                    .iter()
                    .map(|&k| Value::Object(stmt_out(rt, docs, &gs[k], true)))
                    .collect(),
            ),
        );
    }
    out
}

fn item_out(rt: &Retriever<'_>, docs: &Docs<'_, '_>, label: &str, rule: Option<&str>, w: &Walk) -> Obj {
    let eps = &w.episodes;
    let mut out = Obj::new();
    out.insert("item".into(), json!(label));
    out.insert("rule".into(), js(rule));
    out.insert(
        "current".into(),
        w.current()
            .map_or(Value::Null, |e| Value::Object(current_out(rt, docs, w, e))),
    );
    out.insert("changes".into(), json!(eps.len().saturating_sub(1)));
    out.insert(
        "episodes".into(),
        Value::Array(
            eps.iter()
                .rev()
                .take(5)
                .map(|e| Value::Object(episode_out(rt, docs, w, e, 0)))
                .collect(),
        ),
    );
    if eps.is_empty() {
        let ev: Vec<&Group> = w.groups.iter().filter(|g| g.role == Some("evidence")).collect();
        out.insert(
            "evidence".into(),
            Value::Array(
                tail(&ev, 1)
                    .iter()
                    .map(|g| Value::Object(stmt_out(rt, docs, g, true)))
                    .collect(),
            ),
        );
    }
    out
}

/// `_resolve(rt, text)`: `(entity id or None, surface)`.
pub fn resolve(rt: &Retriever<'_>, text: &str) -> R<(Option<String>, String)> {
    let t = text.trim_matches(tks_textnorm::is_py_space).to_string();
    if rt.idx.position(&t).is_some() {
        return Ok((Some(t.clone()), t));
    }
    let res = resolve_subject(rt, &t)?;
    Ok((
        if res.status == "resolved" {
            res.entity_id
        } else {
            None
        },
        t,
    ))
}

/// `_page(limit, offset)`.
pub fn page(limit: &Value, offset: &Value) -> R<(usize, usize)> {
    let lim = check_limit(limit, LIMIT_DEFAULT)?.min(LIMIT_MAX);
    let off = int_or_zero(offset, "offset")?;
    if off < 0 {
        return Err(bad("offset must be >= 0", "offset"));
    }
    Ok((
        usize::try_from(lim).unwrap_or(0),
        usize::try_from(off).unwrap_or(0),
    ))
}

/// `SLOT_PREDICATES`: `owner` / `owns` are read from the object side.
#[must_use]
pub fn via_object_of(predicate: &str) -> bool {
    matches!(predicate, "owner" | "owns")
}

/// `subject_forms(rt, eid, surface)`: the entity id, its names and aliases (readproj order), their leading acronyms, the surface.
pub fn subject_forms(rt: &Retriever<'_>, eid: Option<&str>, surface: Option<&str>) -> R<Vec<String>> {
    let mut forms: Vec<String> = match eid {
        Some(e) => tks_engine::readproj::subject_forms(rt.store, &[e.to_string()])?
            .remove(e)
            .unwrap_or_default(),
        None => Vec::new(),
    };
    for x in tks_dates::items::short_names(&forms) {
        if !forms.contains(&x) {
            forms.push(x);
        }
    }
    if let Some(sf) = surface.filter(|x| !x.is_empty())
        && !forms.iter().any(|f| f == sf)
    {
        forms.push(sf.to_string());
    }
    Ok(forms)
}

/// Arguments of `slot_history`.
#[derive(Debug, Clone)]
pub struct SlotArgs {
    pub as_of: Value,
    pub include_unconfirmed: bool,
    pub doc: Value,
    pub revision: Value,
    pub limit: Value,
    pub offset: Value,
    pub restated_shown: usize,
}

impl Default for SlotArgs {
    fn default() -> Self {
        Self {
            as_of: Value::Null,
            include_unconfirmed: true,
            doc: Value::Null,
            revision: Value::Null,
            limit: Value::Null,
            offset: Value::Null,
            restated_shown: RESTATED_SHOWN,
        }
    }
}

/// `slot_history`: every value of one slot in order (`facts.history` view slot).
#[allow(clippy::too_many_lines)] // one function in the reference
pub fn slot_history(rt: &Retriever<'_>, text: &str, predicate: &Value, a: &SlotArgs) -> R<Value> {
    let as_of = check_date("as_of", &a.as_of)?;
    let (lim, off) = page(&a.limit, &a.offset)?;
    let predicate = match predicate {
        Value::String(p) if !p.is_empty() => p.clone(),
        _ => {
            return Err(bad(
                "history needs a predicate (target_date, status, owner, or any slot predicate)",
                "predicate",
            ));
        }
    };
    let via_object = via_object_of(&predicate);
    let pred = if predicate == "owner" {
        "owns".to_string()
    } else {
        predicate.clone()
    };
    let (eid, surf) = resolve(rt, text)?;
    let pairs = slot_rows(
        rt,
        eid.as_deref(),
        &pred,
        via_object,
        a.include_unconfirmed,
        Some(&surf),
    )?;
    let keep: Option<RowSet> = if !a.doc.is_null() || !a.revision.is_null() {
        Some(doc_rows(rt, &a.doc, &a.revision, as_of.as_deref())?)
    } else {
        None
    };
    let forms = subject_forms(rt, eid.as_deref(), Some(&surf))?;
    let (mut stmts, mut announced): (Vec<Stmt>, Vec<Stmt>) = (Vec::new(), Vec::new());
    for (r, conf) in &pairs {
        if keep
            .as_ref()
            .is_some_and(|k| !k.contains(s(r, "fact_id").unwrap_or("")))
        {
            continue;
        }
        if !known(r, as_of.as_deref()) {
            continue;
        }
        let st = statement(rt, r, *conf, &pred, via_object, Some(&forms));
        if let (Some(ao), Some(vf)) = (
            as_of.as_deref(),
            st.valid_from.as_deref().filter(|x| !x.is_empty()),
        ) && vf > ao
        {
            announced.push(st);
            continue;
        }
        stmts.push(st);
    }
    let (main, mut items) = item_episodes(Some(rt), &mut stmts, &pred);
    let mut promoted: Option<(String, String, Option<&'static str>, Walk)> = None;
    if main.as_ref().is_none_or(|m| m.episodes.is_empty()) {
        let live: Vec<usize> = items
            .iter()
            .enumerate()
            .filter(|(_, x)| !x.3.episodes.is_empty())
            .map(|(k, _)| k)
            .collect();
        if live.len() == 1 {
            promoted = Some(items.remove(live[0]));
        }
    }
    let empty = Walk::default();
    let w: &Walk = promoted
        .as_ref()
        .map(|p| &p.3)
        .or(main.as_ref())
        .unwrap_or(&empty);
    let docs = Docs::new(rt);
    let eps = &w.episodes;
    let total = eps.len();
    let shown: Vec<&Episode> = eps.iter().rev().skip(off).take(lim).collect();
    let mut cur_out = w.current().map(|e| current_out(rt, &docs, w, e));
    if let (Some(c), Some(p)) = (cur_out.as_mut(), promoted.as_ref()) {
        c.insert("item".into(), json!(p.1));
    }
    let mut out = Obj::new();
    out.insert(
        "subject".into(),
        json!({"entity_id": eid, "name": name(rt, eid.as_deref()), "surface": if eid.is_some() { Value::Null } else { json!(surf) }}),
    );
    out.insert("predicate".into(), json!(predicate));
    out.insert("as_of".into(), js(as_of.as_deref()));
    out.insert("current".into(), cur_out.map_or(Value::Null, Value::Object));
    out.insert(
        "episodes".into(),
        Value::Array(
            shown
                .iter()
                .map(|e| Value::Object(episode_out(rt, &docs, w, e, a.restated_shown)))
                .collect(),
        ),
    );
    let mut counts = Obj::new();
    counts.insert("statements".into(), json!(stmts.len()));
    counts.insert("changes".into(), json!(total.saturating_sub(1)));
    counts.insert("restated".into(), json!(w.count_role("restated")));
    counts.insert("restated_old".into(), json!(w.count_role("restated_old")));
    counts.insert("evidence".into(), json!(w.count_role("evidence")));
    counts.insert(
        "unconfirmed".into(),
        json!(stmts.iter().filter(|x| !x.confirmed).count()),
    );
    counts.insert(
        "contested".into(),
        json!(eps.iter().filter(|e| e.contested).count()),
    );
    if !items.is_empty() {
        counts.insert("items".into(), json!(items.len()));
    }
    out.insert("counts".into(), Value::Object(counts));
    out.insert("total".into(), json!(total));
    out.insert("offset".into(), json!(off));
    out.insert("truncated".into(), json!(off + shown.len() < total));
    if let Some(p) = &promoted {
        out.insert("item".into(), json!({"label": p.1, "rule": p.2}));
    }
    if !items.is_empty() {
        out.insert(
            "items".into(),
            Value::Array(
                items
                    .iter()
                    .take(ITEMS_SHOWN)
                    .map(|(_, lab, rule, iw)| Value::Object(item_out(rt, &docs, lab, *rule, iw)))
                    .collect(),
            ),
        );
        if items.len() > ITEMS_SHOWN {
            out.insert("items_truncated".into(), json!(true));
        }
    }
    if !announced.is_empty() {
        let g = groups(&announced);
        out.insert(
            "announced".into(),
            Value::Array(
                g.iter()
                    .take(10)
                    .map(|x| Value::Object(stmt_out(rt, &docs, x, true)))
                    .collect(),
            ),
        );
    }
    if !a.doc.is_null() || !a.revision.is_null() {
        out.insert(
            "doc_scope".into(),
            keep.map_or(Value::Null, |k| Value::Object(k.meta)),
        );
    }
    Ok(Value::Object(out))
}

// ---------------------------------------------------------------------------------------------------------------------------
// change events (slips, owner history)
// ---------------------------------------------------------------------------------------------------------------------------

fn changes(
    rt: &Retriever<'_>,
    docs: &Docs<'_, '_>,
    pred: &str,
    w: &Walk,
    subject: &str,
    since: Option<&str>,
    until: Option<&str>,
) -> Vec<Obj> {
    let mut out = Vec::new();
    let gs = &w.groups;
    for pair in w.episodes.windows(2) {
        let (before, e) = (&pair[0], &pair[1]);
        let g = &gs[e.start];
        let on = g.valid_from.as_deref().unwrap_or("");
        if since.is_some_and(|x| on < x) || until.is_some_and(|x| on > x) {
            continue;
        }
        let ps = &gs[before.start];
        let mut row = Obj::new();
        row.insert("subject".into(), json!(subject));
        row.insert("subject_name".into(), name(rt, Some(subject)));
        row.insert("old".into(), show_value_str(rt, ps));
        row.insert("new".into(), show_value_str(rt, g));
        row.insert("changed_on".into(), opt_js(g.valid_from.as_ref()));
        row.insert("stated_on".into(), json!(g.observed_at));
        row.insert("doc_id".into(), json!(g.doc_id));
        row.insert("doc_title".into(), docs.title(&g.doc_id));
        row.insert("quote".into(), opt_js(g.lead().quote.as_ref()));
        row.insert("fact_id".into(), json!(g.lead().fact_id));
        row.insert("old_since".into(), opt_js(ps.valid_from.as_ref()));
        row.insert("confirmed".into(), json!(g.confirmed));
        if pred == "target_date" {
            let d = delta_days(row["old"].as_str(), row["new"].as_str());
            row.insert("delta_days".into(), d.map_or(Value::Null, |x| json!(x)));
        }
        if let Some(r) = g.revision.filter(|r| *r != 0) {
            row.insert("revision".into(), json!(r));
        }
        if e.contested || before.contested {
            row.insert("contested".into(), json!(true));
        }
        for k in ["old", "new"] {
            let nm = name(rt, row[k].as_str());
            if !nm.is_null() {
                row.insert(format!("{k}_name"), nm);
            }
        }
        out.push(row);
    }
    out
}

/// Arguments of `change_events`.
#[derive(Debug, Clone, Default)]
pub struct ChangeArgs {
    pub text: Option<String>,
    pub since: Value,
    pub until: Value,
    pub as_of: Value,
    pub limit: Value,
    pub offset: Value,
    pub include_unconfirmed: bool,
}

#[allow(clippy::too_many_lines)] // one function in the reference
/// `change_events`: every change of one slot predicate for one subject or for every subject, in a window (`slips`, `owner_history`).
pub fn change_events(rt: &Retriever<'_>, predicate: &str, a: &ChangeArgs) -> R<Value> {
    let (since, until, as_of) = (
        check_date("since", &a.since)?,
        check_date("until", &a.until)?,
        check_date("as_of", &a.as_of)?,
    );
    let (lim, off) = page(&a.limit, &a.offset)?;
    let via_object = via_object_of(predicate);
    let pred = if predicate == "owner" { "owns" } else { predicate };
    let docs = Docs::new(rt);
    let text = a.text.as_deref().filter(|x| !x.is_empty());
    let mut subj: Option<String> = None;
    let subjects: Vec<String> = if let Some(tx) = text {
        let (eid, _) = resolve(rt, tx)?;
        let Some(eid) = eid else {
            return Err(bad(
                format!("{} names no entity", tks_core::pyval::py_repr_str(tx)),
                "text",
            ));
        };
        subj = Some(eid.clone());
        vec![eid]
    } else {
        let col = if via_object { "object_entity_id" } else { "subject" };
        rt.store
            .query(
                &format!(
                    "SELECT DISTINCT {col} AS s FROM facts WHERE predicate=? AND {col} IS NOT NULL ORDER BY 1"
                ),
                &[json!(pred)],
            )?
            .iter()
            .filter_map(|r| s(r, "s").map(str::to_string))
            .collect()
    };
    let mut rows: Vec<Obj> = Vec::new();
    let mut n_subjects = 0;
    for sj in &subjects {
        let forms = subject_forms(rt, Some(sj), None)?;
        let mut stmts: Vec<Stmt> = Vec::new();
        for (r, conf) in slot_rows(
            rt,
            Some(sj),
            pred,
            via_object,
            a.include_unconfirmed && text.is_some(),
            None,
        )? {
            if known_valid(&r, as_of.as_deref()) || as_of.is_none() {
                stmts.push(statement(rt, &r, conf, pred, via_object, Some(&forms)));
            }
        }
        let (main, items) = item_episodes(Some(rt), &mut stmts, pred);
        let mut ch = main.as_ref().map_or_else(Vec::new, |m| {
            changes(rt, &docs, pred, m, sj, since.as_deref(), until.as_deref())
        });
        for (_, lab, _, iw) in &items {
            for mut row in changes(rt, &docs, pred, iw, sj, since.as_deref(), until.as_deref()) {
                row.insert("item".into(), json!(lab));
                ch.push(row);
            }
        }
        if !ch.is_empty() {
            n_subjects += 1;
        }
        rows.extend(ch);
    }
    rows.sort_by_cached_key_dyn(|x| {
        (
            x["changed_on"].as_str().unwrap_or("").to_string(),
            x["subject"].as_str().unwrap_or("").to_string(),
            x["fact_id"].as_str().unwrap_or("").to_string(),
        )
    });
    let total = rows.len();
    let pg: Vec<Value> = rows
        .iter()
        .skip(off)
        .take(lim)
        .cloned()
        .map(Value::Object)
        .collect();
    let view = match pred {
        "target_date" => "slips",
        "owns" => "owner_history",
        _ => "changes",
    };
    let mut counts = Obj::new();
    counts.insert("subjects".into(), json!(n_subjects));
    if pred == "target_date" {
        let ds: Vec<i64> = rows
            .iter()
            .filter_map(|r| r.get("delta_days").and_then(Value::as_i64))
            .collect();
        counts.insert("later".into(), json!(ds.iter().filter(|d| **d > 0).count()));
        counts.insert("earlier".into(), json!(ds.iter().filter(|d| **d < 0).count()));
        counts.insert(
            "days_total".into(),
            json!(ds.iter().filter(|d| **d > 0).sum::<i64>()),
        );
    }
    let n = pg.len();
    let mut out = Obj::new();
    out.insert("view".into(), json!(view));
    out.insert("predicate".into(), json!(predicate));
    out.insert(
        "subject".into(),
        subj.as_ref().map_or(
            Value::Null,
            |e| json!({"entity_id": e, "name": name(rt, Some(e))}),
        ),
    );
    out.insert("since".into(), js(since.as_deref()));
    out.insert("until".into(), js(until.as_deref()));
    out.insert("as_of".into(), js(as_of.as_deref()));
    out.insert("changes".into(), Value::Array(pg));
    out.insert("total".into(), json!(total));
    out.insert("offset".into(), json!(off));
    out.insert("truncated".into(), json!(off + n < total));
    out.insert("counts".into(), Value::Object(counts));
    Ok(Value::Object(out))
}

// ---------------------------------------------------------------------------------------------------------------------------
// decision chains
// ---------------------------------------------------------------------------------------------------------------------------

/// `_topic(text)`: content stems (three letters or more, and numbers).
#[must_use]
pub fn topic(text: Option<&str>) -> BTreeSet<String> {
    tks_search::tokens::stems(text.unwrap_or(""))
        .into_iter()
        .filter(|x| x.chars().count() > 2 || crate::util::py_isdigit(x))
        .collect()
}

/// One supersession link between two decision records.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub old: String,
    pub new: String,
    pub basis: &'static str,
    pub score: f64,
    pub on: String,
    pub cue: Option<String>,
}

/// `{by_old, by_new}` of the decision records of one subject.
#[derive(Debug, Clone, Default)]
pub struct Links {
    pub by_old: BTreeMap<String, Link>,
    pub by_new: BTreeMap<String, Vec<Link>>,
}

fn decisions_of(rt: &Retriever<'_>, eid: &str) -> R<Vec<Row>> {
    let st = rt.store;
    if st.has_column("commitments", "project_entity_id")? {
        return st.query(
            "SELECT * FROM commitments WHERE kind='decision' AND (subject_entity_id=? OR project_entity_id=?) ORDER BY rec_id",
            &[json!(eid), json!(eid)],
        );
    }
    st.query(
        "SELECT * FROM commitments WHERE kind='decision' AND subject_entity_id=? ORDER BY rec_id",
        &[json!(eid)],
    )
}

/// `decision_links(rt, subject)`: memoised per database state. The links of the subject's own records ([`base_links`]) and the
/// floating reversals that resolve to one of them ([`floating_links`], QB-5).
pub fn decision_links(rt: &Retriever<'_>, subject: Option<&str>) -> R<std::rc::Rc<Links>> {
    let key = format!("_hist_decision_all\u{0}{}", subject.unwrap_or("\u{1}"));
    let cell = rt.memo(&key, || RefCell::new(None::<std::rc::Rc<Links>>));
    if let Some(l) = cell.borrow().as_ref() {
        return Ok(std::rc::Rc::clone(l));
    }
    let base = base_links(rt, subject)?;
    let float = floating_links(rt)?;
    let mut l = (*base).clone();
    if !float.is_empty() {
        let mine: Option<BTreeSet<String>> = match subject.filter(|x| !x.is_empty()) {
            Some(sj) => Some(
                decisions_of(rt, sj)?
                    .iter()
                    .map(|r| s(r, "rec_id").unwrap_or("").to_string())
                    .collect(),
            ),
            None => None,
        };
        for k in float.iter() {
            if mine.as_ref().is_none_or(|m| m.contains(&k.old)) && !l.by_old.contains_key(&k.old) {
                l.by_old.insert(k.old.clone(), k.clone());
                l.by_new.entry(k.new.clone()).or_default().push(k.clone());
            }
        }
    }
    let l = std::rc::Rc::new(l);
    *cell.borrow_mut() = Some(std::rc::Rc::clone(&l));
    Ok(l)
}

/// The topic rule of [`links_of`] for a link by cue: the share of what only the earlier record says (>= `REPLACED_MIN`) and of the shared
/// topic (>= `TOPIC_MIN`) that the later record's words repeat; `None` below either.
fn cue_score(ot: &BTreeSet<String>, nt: &BTreeSet<String>, said: &BTreeSet<String>) -> Option<f64> {
    if ot.is_disjoint(nt) {
        return None;
    }
    let shared: BTreeSet<&String> = ot.intersection(nt).collect();
    if shared.is_empty() || ot == nt {
        return None;
    }
    let old_only: Vec<&String> = ot.difference(nt).collect();
    #[allow(clippy::cast_precision_loss)]
    let rep = if old_only.is_empty() {
        1.0
    } else {
        old_only.iter().filter(|x| said.contains(**x)).count() as f64 / old_only.len() as f64
    };
    if rep < REPLACED_MIN {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let score = rep.min(shared.iter().filter(|x| said.contains(**x)).count() as f64 / shared.len() as f64);
    (score >= TOPIC_MIN).then_some(score)
}

/// QB-5: a decision record whose words say it reverses or replaces an earlier decision (`DECISION_REVERSAL_CUES`) but that no record of
/// its own subject or project took it as a successor of (a team meeting's "the earlier decision to X is reversed" has no subject, or
/// another one than the record it reverses) is matched against every earlier decision with the same topic rule as [`links_of`]. It
/// links only to the single best match (a tie links nothing), only when every name of the earlier record (a word no dictionary has:
/// a service, a component, a project) is in the later one's words, and not when its cue is part of what the earlier record says too
/// (`... instead of a new table` restated). An earlier record a link of its own subject already supersedes is not taken. Memoised per
/// database state.
pub fn floating_links(rt: &Retriever<'_>) -> R<std::rc::Rc<Vec<Link>>> {
    let cell = rt.memo("_hist_decision_float", || {
        RefCell::new(None::<std::rc::Rc<Vec<Link>>>)
    });
    if let Some(l) = cell.borrow().as_ref() {
        return Ok(std::rc::Rc::clone(l));
    }
    // a whole-store pass (every decision against every earlier one): kept on disk for the next process while the database is
    // unchanged (`read::persisted`)
    let links = tks_engine::read::persisted(
        rt.store,
        "decision_float",
        || floating_scan(rt),
        |v: &Vec<Link>, w| {
            w.usize(v.len());
            for k in v {
                w.str(&k.old);
                w.str(&k.new);
                w.f64(k.score);
                w.str(&k.on);
                w.opt_str(k.cue.as_deref());
            }
        },
        |r| {
            let n = r.usize()?;
            let mut v = Vec::with_capacity(n.min(1 << 20));
            for _ in 0..n {
                v.push(Link {
                    old: r.str()?,
                    new: r.str()?,
                    basis: "cue",
                    score: r.f64()?,
                    on: r.str()?,
                    cue: r.opt_str()?,
                });
            }
            Some(v)
        },
    )?;
    let l = std::rc::Rc::new(links);
    *cell.borrow_mut() = Some(std::rc::Rc::clone(&l));
    Ok(l)
}

/// [`floating_links`] computed from the store.
fn floating_scan(rt: &Retriever<'_>) -> R<Vec<Link>> {
    let rows = if rt.store.has_table("commitments")? {
        rt.store.query(
            "SELECT * FROM commitments WHERE kind='decision' ORDER BY rec_id",
            &[],
        )?
    } else {
        Vec::new()
    };
    let base = base_links(rt, None)?;
    let guard = tks_registry::alias_guard::guard_for(None, None);
    let said_of = |r: &Row| format!("{} {}", s(r, "quote").unwrap_or(""), s(r, "text").unwrap_or(""));
    let names = |text: &str| -> Vec<String> {
        let mut out = Vec::new();
        for w in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
            let w = w.trim_matches('-');
            if w.chars().count() > 3
                && w.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && !guard.dictionary_word(w)
            {
                out.push(w.to_lowercase());
            }
        }
        out
    };
    let topics: Vec<BTreeSet<String>> = rows.iter().map(|r| topic(s(r, "text"))).collect();
    let days: Vec<String> = rows.iter().map(|r| day(s(r, "observed_at"))).collect();
    let texts: Vec<Option<&str>> = rows.iter().map(|r| s(r, "text")).collect();
    // per earlier record, its lowered words and its names: computed once, when a later record first gets that far
    let lowered: Vec<std::cell::OnceCell<(String, Vec<String>)>> =
        rows.iter().map(|_| std::cell::OnceCell::new()).collect();
    let mut chosen: BTreeMap<String, Link> = BTreeMap::new();
    for (j, n) in rows.iter().enumerate() {
        let nid = s(n, "rec_id").unwrap_or("").to_string();
        if base.by_new.contains_key(&nid) {
            continue;
        }
        let nsaid = said_of(n);
        if !tks_dates::items::cues::may_reverse(&nsaid) {
            continue;
        }
        let sc = chars(&nsaid);
        let Some(cue) = REVERSAL_RX
            .search(&sc)
            .map(|m| sc[m.start()..m.end()].iter().collect::<String>())
        else {
            continue;
        };
        let (n_on, n_low, said_topic) = (
            day(s(n, "observed_at")),
            nsaid.to_lowercase(),
            topic(Some(&nsaid)),
        );
        let cue_low = cue.to_lowercase();
        let nt = &topics[j];
        let mut best: Vec<(f64, usize)> = Vec::new();
        for (i, o) in rows.iter().enumerate() {
            if i == j || days[i] >= n_on || texts[i] == texts[j] {
                continue;
            }
            let Some(score) = cue_score(&topics[i], nt, &said_topic) else {
                continue;
            };
            let (osaid, onames) =
                lowered[i].get_or_init(|| (said_of(o).to_lowercase(), names(s(o, "text").unwrap_or(""))));
            if osaid.contains(&cue_low) || !onames.iter().all(|w| n_low.contains(w.as_str())) {
                continue;
            }
            best.push((score, i));
        }
        best.sort_by_dyn(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let Some(&(score, i)) = best.first() else { continue };
        if best.get(1).is_some_and(|x| (x.0 - score).abs() < f64::EPSILON) {
            continue; // two equally good earlier decisions: not decidable
        }
        let oid = s(&rows[i], "rec_id").unwrap_or("").to_string();
        if base.by_old.contains_key(&oid) {
            continue;
        }
        let link = Link {
            old: oid.clone(),
            new: nid,
            basis: "cue",
            score: round2(score),
            on: n_on,
            cue: Some(cue),
        };
        let take = chosen
            .get(&oid)
            .is_none_or(|p| (link.on.as_str(), -link.score) < (p.on.as_str(), -p.score));
        if take {
            chosen.insert(oid, link);
        }
    }
    Ok(chosen.into_values().collect())
}

/// The links among the decision records of one subject (or of all), memoised per database state.
pub fn base_links(rt: &Retriever<'_>, subject: Option<&str>) -> R<std::rc::Rc<Links>> {
    let key = format!("_hist_decision_links\u{0}{}", subject.unwrap_or("\u{1}"));
    let cell = rt.memo(&key, || RefCell::new(None::<std::rc::Rc<Links>>));
    if let Some(l) = cell.borrow().as_ref() {
        return Ok(std::rc::Rc::clone(l));
    }
    let rows = if !rt.store.has_table("commitments")? {
        Vec::new()
    } else if let Some(sj) = subject.filter(|x| !x.is_empty()) {
        decisions_of(rt, sj)?
    } else {
        rt.store.query(
            "SELECT * FROM commitments WHERE kind='decision' ORDER BY rec_id",
            &[],
        )?
    };
    let l = std::rc::Rc::new(links_of(rt, &rows)?);
    *cell.borrow_mut() = Some(std::rc::Rc::clone(&l));
    Ok(l)
}

struct Info<'r> {
    row: &'r Row,
    on: String,
    rev: i64,
    withdrawn: Option<i64>,
    cue: Option<String>,
    said: String,
}

#[allow(clippy::too_many_lines)] // one function in the reference
fn links_of(rt: &Retriever<'_>, rows: &[Row]) -> R<Links> {
    let st = rt.store;
    let mut revs: BTreeMap<String, (i64, Option<i64>)> = BTreeMap::new();
    if rt.rev.active && !rows.is_empty() {
        let ids: Vec<&str> = rows.iter().map(|r| s(r, "rec_id").unwrap_or("")).collect();
        for part in ids.chunks(500) {
            let marks = vec!["?"; part.len()].join(",");
            let params: Vec<Value> = part.iter().map(|x| json!(x)).collect();
            for r in st.query(
                &format!(
                    "SELECT row_id, revision, withdrawn_in_revision FROM row_revisions WHERE row_kind='commitment' AND row_id IN ({marks}) ORDER BY row_id"
                ),
                &params,
            )? {
                revs.insert(
                    s(&r, "row_id").unwrap_or("").to_string(),
                    (crate::util::i(&r, "revision").unwrap_or(1), crate::util::i(&r, "withdrawn_in_revision")),
                );
            }
        }
    }
    let mut info: BTreeMap<String, Info<'_>> = BTreeMap::new();
    let mut buckets: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for r in rows {
        let rid = s(r, "rec_id").unwrap_or("").to_string();
        let subj = t(r, "subject_entity_id")
            .map(str::to_string)
            .or_else(|| t(r, "subject_surface").map(|x| loose_key(x, false)))
            .filter(|x| !x.is_empty());
        let (rv, wd) = revs.get(&rid).copied().unwrap_or((1, None));
        let said = format!("{} {}", s(r, "quote").unwrap_or(""), s(r, "text").unwrap_or(""));
        let cue = if tks_dates::items::cues::may_reverse(&said) {
            let sc = chars(&said);
            REVERSAL_RX
                .search(&sc)
                .map(|m| sc[m.start()..m.end()].iter().collect::<String>())
        } else {
            None
        };
        info.insert(
            rid.clone(),
            Info {
                row: r,
                on: day(s(r, "observed_at")),
                rev: rv,
                withdrawn: wd.filter(|w| *w != 0),
                cue,
                said,
            },
        );
        let bk = subj
            .clone()
            .unwrap_or_else(|| format!("doc:{}", s(r, "source_doc").unwrap_or("")));
        buckets.entry(bk).or_default().push(rid.clone());
        if let Some(p) = t(r, "project_entity_id")
            && Some(p) != subj.as_deref()
        {
            buckets
                .entry(format!("project:{p}"))
                .or_default()
                .push(rid.clone());
        }
    }
    let mut topics: BTreeMap<(String, bool), BTreeSet<String>> = BTreeMap::new();
    let mut topic_of = |id: &str, said: bool, info: &BTreeMap<String, Info<'_>>| -> BTreeSet<String> {
        topics
            .entry((id.to_string(), said))
            .or_insert_with(|| {
                let x = &info[id];
                if said {
                    topic(Some(&x.said))
                } else {
                    topic(s(x.row, "text"))
                }
            })
            .clone()
    };
    let mut out = Links::default();
    for ids in buckets.values_mut() {
        ids.sort_by_dyn(|a, b| (&info[a].on, info[a].rev, a).cmp(&(&info[b].on, info[b].rev, b)));
        for j in 0..ids.len() {
            let new = ids[j].clone();
            for old in ids[..j].iter().cloned() {
                let (o, n) = (&info[&old], &info[&new]);
                if s(o.row, "text") == s(n.row, "text") {
                    continue;
                }
                let same_doc_edit = s(o.row, "source_doc") == s(n.row, "source_doc")
                    && o.withdrawn.is_some()
                    && o.withdrawn == Some(n.rev)
                    && n.rev > o.rev;
                if !same_doc_edit && (n.cue.is_none() || o.on >= n.on) {
                    continue;
                }
                let n_cue = n.cue.clone();
                let n_on = n.on.clone();
                let (ot, nt) = (topic_of(&old, false, &info), topic_of(&new, false, &info));
                let shared: BTreeSet<&String> = ot.intersection(&nt).collect();
                let old_only: BTreeSet<&String> = ot.difference(&nt).collect();
                if shared.is_empty() || ot == nt {
                    continue;
                }
                #[allow(clippy::cast_precision_loss)]
                let score = if same_doc_edit && n_cue.is_none() {
                    shared.len() as f64 / ot.len().min(nt.len()).max(1) as f64
                } else {
                    let said = topic_of(&new, true, &info);
                    let rep = if old_only.is_empty() {
                        1.0
                    } else {
                        old_only.iter().filter(|x| said.contains(**x)).count() as f64 / old_only.len() as f64
                    };
                    if rep >= REPLACED_MIN {
                        rep.min(
                            shared.iter().filter(|x| said.contains(**x)).count() as f64 / shared.len() as f64,
                        )
                    } else {
                        0.0
                    }
                };
                if score < TOPIC_MIN {
                    continue;
                }
                let basis = if same_doc_edit && n_cue.is_none() {
                    "revision"
                } else {
                    "cue"
                };
                let link = Link {
                    old: old.clone(),
                    new: new.clone(),
                    basis,
                    score: round2(score),
                    on: n_on,
                    cue: if basis == "cue" { n_cue } else { None },
                };
                let replace = out
                    .by_old
                    .get(&old)
                    .is_none_or(|p| (link.on.as_str(), -link.score) < (p.on.as_str(), -p.score));
                if replace {
                    if let Some(p) = out.by_old.get(&old).cloned() {
                        let v = out.by_new.entry(p.new.clone()).or_default();
                        v.retain(|x| x.old != old);
                    }
                    out.by_old.insert(old.clone(), link.clone());
                    out.by_new.entry(new.clone()).or_default().push(link);
                }
            }
        }
    }
    Ok(out)
}

fn rec(rt: &Retriever<'_>, rec_id: &str) -> R<Option<Row>> {
    Ok(rt
        .store
        .query(
            "SELECT * FROM commitments WHERE rec_id=? ORDER BY rec_id",
            &[json!(rec_id)],
        )?
        .into_iter()
        .next())
}

/// Arguments of `decision_chains`.
#[derive(Debug, Clone, Default)]
pub struct DecisionArgs {
    pub as_of: Value,
    pub only_changed: bool,
    pub since: Value,
    pub until: Value,
    pub limit: Value,
    pub offset: Value,
}

/// `decision_chains`: the decision records of a subject (or all), each with `superseded_by` / `supersedes`, newest first.
#[allow(clippy::too_many_lines)] // one function in the reference
pub fn decision_chains(rt: &Retriever<'_>, text: Option<&str>, a: &DecisionArgs) -> R<Value> {
    let as_of = check_date("as_of", &a.as_of)?;
    let (lim, off) = page(&a.limit, &a.offset)?;
    let text = text.filter(|x| !x.is_empty());
    let (eid, surf) = match text {
        Some(tx) => {
            let (e, sf) = resolve(rt, tx)?;
            (e, Some(sf))
        }
        None => (None, None),
    };
    let links = decision_links(rt, eid.as_deref())?;
    let key = surf
        .as_deref()
        .filter(|x| !x.is_empty() && eid.is_none())
        .map(|x| loose_key(x, false));
    let mut rows: Vec<Row> = if let Some(e) = eid.as_deref() {
        decisions_of(rt, e)?
    } else if let Some(k) = key.as_deref().filter(|k| !k.is_empty()) {
        rt.store
            .query("SELECT * FROM commitments WHERE kind='decision' AND subject_entity_id IS NULL ORDER BY rec_id", &[])?
            .into_iter()
            .filter(|r| loose_key(s(r, "subject_surface").unwrap_or(""), false) == k)
            .collect()
    } else {
        rt.store.query(
            "SELECT * FROM commitments WHERE kind='decision' ORDER BY rec_id",
            &[],
        )?
    };
    let (since, until) = (check_date("since", &a.since)?, check_date("until", &a.until)?);
    rows.retain(|r| {
        // WP3-1: `since` / `until` on the record's day, `as_of` (`known`) on the observation
        let d = tks_dates::record_day(s(r, "stated_at"), s(r, "observed_at")).unwrap_or_default();
        known(r, as_of.as_deref())
            && since.as_deref().is_none_or(|x| d.as_str() >= x)
            && until.as_deref().is_none_or(|x| d.as_str() <= x)
    });
    if a.only_changed {
        let mut kept = Vec::new();
        for r in rows {
            let rid = s(&r, "rec_id").unwrap_or("");
            if let Some(l) = links.by_old.get(rid) {
                let nr = rec(rt, &l.new)?.unwrap_or_default();
                if known(&nr, as_of.as_deref()) {
                    kept.push(r);
                }
            }
        }
        rows = kept;
    }
    rows.sort_by_cached_key_dyn(|r| {
        std::cmp::Reverse((day(s(r, "observed_at")), s(r, "rec_id").unwrap_or("").to_string()))
    });
    let docs = Docs::new(rt);
    let total = rows.len();
    let mut out_rows: Vec<Value> = Vec::new();
    for r in rows.iter().skip(off).take(lim) {
        let rid = s(r, "rec_id").unwrap_or("").to_string();
        let src = s(r, "source_doc").unwrap_or("");
        let mut row = Obj::new();
        row.insert("rec_id".into(), json!(rid));
        row.insert("text".into(), r.get("text").cloned().unwrap_or(Value::Null));
        row.insert("status".into(), r.get("status").cloned().unwrap_or(Value::Null));
        row.insert("stated_on".into(), json!(day(s(r, "observed_at"))));
        row.insert(
            "doc_id".into(),
            r.get("source_doc").cloned().unwrap_or(Value::Null),
        );
        row.insert("doc_title".into(), docs.title(src));
        row.insert("quote".into(), r.get("quote").cloned().unwrap_or(Value::Null));
        row.insert(
            "subject".into(),
            js(t(r, "subject_entity_id").or_else(|| s(r, "subject_surface"))),
        );
        if rt.rev.active
            && let Some(inf) = rt.rev.info("commitment", s(r, "source_doc"), &rid)
        {
            row.insert("revision".into(), inf["revision"].clone());
            if let Some(w) = inf.get("withdrawn_in_revision") {
                row.insert("withdrawn_in_revision".into(), w.clone());
            }
        }
        if let Some(lk) = links.by_old.get(&rid)
            && let Some(nr) = rec(rt, &lk.new)?
            && known(&nr, as_of.as_deref())
        {
            let mut sb = Obj::new();
            sb.insert("rec_id".into(), json!(lk.new));
            sb.insert("text".into(), nr.get("text").cloned().unwrap_or(Value::Null));
            sb.insert("on".into(), json!(lk.on));
            sb.insert(
                "doc_id".into(),
                nr.get("source_doc").cloned().unwrap_or(Value::Null),
            );
            sb.insert("basis".into(), json!(lk.basis));
            sb.insert("quote".into(), nr.get("quote").cloned().unwrap_or(Value::Null));
            if let Some(c) = lk.cue.as_ref().filter(|c| !c.is_empty()) {
                sb.insert("cue".into(), json!(c));
            }
            row.insert("superseded_by".into(), Value::Object(sb));
            row.insert("state".into(), json!("superseded"));
        }
        if let Some(sup) = links.by_new.get(&rid).filter(|v| !v.is_empty()) {
            let mut v = Vec::new();
            for x in sup.iter().take(5) {
                let old_text = rec(rt, &x.old)?
                    .and_then(|o| o.get("text").cloned())
                    .unwrap_or(Value::Null);
                v.push(json!({"rec_id": x.old, "text": old_text, "basis": x.basis}));
            }
            row.insert("supersedes".into(), Value::Array(v));
        }
        row.entry("state").or_insert_with(|| json!("active"));
        out_rows.push(Value::Object(row));
    }
    let n = out_rows.len();
    let mut out = Obj::new();
    out.insert("view".into(), json!("decisions"));
    out.insert(
        "subject".into(),
        if text.is_some() {
            json!({"entity_id": eid, "name": name(rt, eid.as_deref()), "surface": if eid.is_some() { Value::Null } else { js(surf.as_deref()) }})
        } else {
            Value::Null
        },
    );
    out.insert("as_of".into(), js(as_of.as_deref()));
    out.insert("decisions".into(), Value::Array(out_rows));
    out.insert("total".into(), json!(total));
    out.insert("offset".into(), json!(off));
    out.insert("truncated".into(), json!(off + n < total));
    out.insert(
        "counts".into(),
        json!({"superseded": rows.iter().filter(|r| links.by_old.contains_key(s(r, "rec_id").unwrap_or(""))).count()}),
    );
    Ok(Value::Object(out))
}

// ---------------------------------------------------------------------------------------------------------------------------
// one entry point (facts.history)
// ---------------------------------------------------------------------------------------------------------------------------

pub const VIEWS: [&str; 4] = ["slot", "slips", "owners", "decisions"];

fn arg<'v>(kw: &'v Map<String, Value>, k: &str) -> &'v Value {
    kw.get(k).unwrap_or(&Value::Null)
}

fn flag(kw: &Map<String, Value>, k: &str, default: bool) -> bool {
    kw.get(k).map_or(default, truthy)
}

/// `facts.history` (`history.history`): view `slot` (text + predicate), `slips`, `owners`, `decisions` (text optional). Unknown keys are
/// ignored, as the reference filters them.
pub fn facts_history(rt: &Retriever<'_>, kw: &Map<String, Value>) -> R<Value> {
    let view = match kw.get("view") {
        None | Some(Value::Null) => "slot".to_string(),
        Some(Value::String(v)) => v.clone(),
        Some(_) => String::new(),
    };
    if !VIEWS.contains(&view.as_str()) {
        return Err(bad(format!("view must be one of {}", VIEWS.join(", ")), "view"));
    }
    let text = match arg(kw, "text") {
        Value::String(x) if !x.is_empty() => Some(x.clone()),
        _ => None,
    };
    match view.as_str() {
        "slot" => {
            let Some(tx) = text else {
                return Err(bad("view slot needs text (the subject)", "text"));
            };
            let pred = match arg(kw, "predicate") {
                v if truthy(v) => v.clone(),
                _ => json!("target_date"),
            };
            let a = SlotArgs {
                as_of: arg(kw, "as_of").clone(),
                include_unconfirmed: flag(kw, "include_unconfirmed", true),
                doc: arg(kw, "doc").clone(),
                revision: arg(kw, "revision").clone(),
                limit: arg(kw, "limit").clone(),
                offset: arg(kw, "offset").clone(),
                restated_shown: RESTATED_SHOWN,
            };
            slot_history(rt, &tx, &pred, &a).map(|v| with_view("slot", v))
        }
        "slips" | "owners" => {
            let a = ChangeArgs {
                text,
                since: arg(kw, "since").clone(),
                until: arg(kw, "until").clone(),
                as_of: arg(kw, "as_of").clone(),
                limit: arg(kw, "limit").clone(),
                offset: arg(kw, "offset").clone(),
                include_unconfirmed: flag(kw, "include_unconfirmed", false),
            };
            change_events(rt, if view == "slips" { "target_date" } else { "owner" }, &a)
                .map(|v| with_view(&view, v))
        }
        _ => {
            let a = DecisionArgs {
                as_of: arg(kw, "as_of").clone(),
                only_changed: flag(kw, "only_changed", false),
                since: arg(kw, "since").clone(),
                until: arg(kw, "until").clone(),
                limit: arg(kw, "limit").clone(),
                offset: arg(kw, "offset").clone(),
            };
            decision_chains(rt, text.as_deref(), &a)
        }
    }
}

/// D29 (MCP-34): `facts.history` answers the view it was asked for: `view` first, the requested name (`owners`, not `change_events`'
/// own `owner_history`; `slot`, which `slot_history` leaves out because its other callers fold it into their own shapes).
fn with_view(view: &str, v: Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut out = Obj::new();
            out.insert("view".into(), json!(view));
            out.extend(m.into_iter().filter(|(k, _)| k != "view"));
            Value::Object(out)
        }
        other => other,
    }
}

/// `str(x)` of a JSON value for the text views (`None`, numbers, strings as themselves).
fn ps(v: &Value) -> String {
    tks_core::pyval::py_str(v)
}

fn get<'v>(v: &'v Value, k: &str) -> &'v Value {
    v.get(k).unwrap_or(&Value::Null)
}

fn or_val<'v>(a: &'v Value, b: &'v Value) -> &'v Value {
    if truthy(a) { a } else { b }
}

/// `format_history(res)`: the text view of `facts.history`.
#[must_use]
#[allow(clippy::too_many_lines)] // one function in the reference
pub fn format_history(res: &Value) -> String {
    let mut lines: Vec<String> = Vec::new();
    let view = or_val(get(res, "view"), &Value::Null)
        .as_str()
        .unwrap_or("slot")
        .to_string();
    if view == "slot" {
        let sj = get(res, "subject");
        let who = or_val(or_val(get(sj, "name"), get(sj, "entity_id")), get(sj, "surface"));
        let cur = get(res, "current");
        let mut head = format!("{} {}", ps(who), ps(get(res, "predicate")));
        if truthy(get(res, "as_of")) {
            head.push_str(&format!(" as of {}", ps(get(res, "as_of"))));
        }
        if truthy(cur) {
            head.push_str(&format!(
                ": {} since {} ({}; {} change(s))",
                ps(or_val(get(cur, "name"), get(cur, "value"))),
                ps(get(cur, "since")),
                ps(get(cur, "state")),
                ps(get(get(res, "counts"), "changes"))
            ));
        } else {
            head.push_str(": no statement");
        }
        lines.push(head);
        for e in get(res, "episodes").as_array().into_iter().flatten() {
            let si = get(e, "stated_in");
            let mut ln = format!(
                "  {}  from {}",
                ps(or_val(get(e, "name"), get(e, "value"))),
                ps(get(e, "since"))
            );
            if truthy(get(e, "until")) {
                ln.push_str(&format!(" until {}", ps(get(e, "until"))));
            }
            let rev = if truthy(get(si, "revision")) {
                format!(" r{}", ps(get(si, "revision")))
            } else {
                String::new()
            };
            ln.push_str(&format!(
                "  [{}{rev}] restated {}x",
                ps(get(si, "doc_id")),
                ps(get(e, "restated"))
            ));
            if truthy(get(e, "contested")) {
                ln.push_str("  CONTESTED");
            }
            lines.push(ln);
            if let Some(q) = get(si, "quote").as_str().filter(|q| !q.is_empty()) {
                lines.push(format!("      \"{}\"", q.chars().take(200).collect::<String>()));
            }
            for x in get(e, "stale_restatements").as_array().into_iter().flatten() {
                lines.push(format!(
                    "      stale restatement {} on {} [{}]",
                    ps(get(x, "value")),
                    ps(get(x, "stated_on")),
                    ps(get(x, "doc_id"))
                ));
            }
        }
        for x in get(res, "announced").as_array().into_iter().flatten() {
            lines.push(format!(
                "  announced: {} from {} [{}]",
                ps(get(x, "value")),
                ps(get(x, "valid_from")),
                ps(get(x, "doc_id"))
            ));
        }
    } else if matches!(view.as_str(), "slips" | "owners" | "owner_history" | "changes") {
        let mut h = format!(
            "{} change(s) of {}",
            ps(get(res, "total")),
            ps(get(res, "predicate"))
        );
        if truthy(get(res, "subject")) {
            h.push_str(&format!(" for {}", ps(get(get(res, "subject"), "name"))));
        }
        if truthy(get(res, "since")) {
            h.push_str(&format!(" from {}", ps(get(res, "since"))));
        }
        if truthy(get(res, "until")) {
            h.push_str(&format!(" to {}", ps(get(res, "until"))));
        }
        lines.push(h);
        for c in get(res, "changes").as_array().into_iter().flatten() {
            let d = get(c, "delta_days")
                .as_i64()
                .map(|d| format!(" ({d:+} d)"))
                .unwrap_or_default();
            lines.push(format!(
                "  {} {}: {} -> {}{d} [{}]{}",
                ps(get(c, "changed_on")),
                ps(or_val(get(c, "subject_name"), get(c, "subject"))),
                ps(or_val(get(c, "old_name"), get(c, "old"))),
                ps(or_val(get(c, "new_name"), get(c, "new"))),
                ps(get(c, "doc_id")),
                if truthy(get(c, "contested")) {
                    " CONTESTED"
                } else {
                    ""
                }
            ));
        }
    } else {
        lines.push(format!(
            "{} decision record(s), {} superseded",
            ps(get(res, "total")),
            ps(get(get(res, "counts"), "superseded"))
        ));
        for d in get(res, "decisions").as_array().into_iter().flatten() {
            let mut ln = format!(
                "  {} {} [{}]",
                ps(get(d, "stated_on")),
                ps(get(d, "text")),
                ps(get(d, "doc_id"))
            );
            let sb = get(d, "superseded_by");
            if truthy(sb) {
                ln.push_str(&format!(
                    "\n      -> superseded on {} by: {} ({})",
                    ps(get(sb, "on")),
                    ps(get(sb, "text")),
                    ps(get(sb, "basis"))
                ));
            }
            lines.push(ln);
        }
    }
    if truthy(get(res, "truncated")) {
        let shown = [get(res, "episodes"), get(res, "changes"), get(res, "decisions")]
            .into_iter()
            .find(|v| truthy(v))
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        let n = get(res, "total").as_i64().unwrap_or(0)
            - get(res, "offset").as_i64().unwrap_or(0)
            - i64::try_from(shown).unwrap_or(0);
        lines.push(format!("  ... {n} more (offset)"));
    }
    lines.join("\n")
}
