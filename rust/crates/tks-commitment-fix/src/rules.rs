//! The generic rules of `tks/commitment_fix.py` (layout, due, `stated_by`, status, stale, duplicate) over the stored rows of one
//! document; each returns `{rec_id: {set, evidence, hide?, canonical?}}`. Rows carry the values earlier rules set.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use tks_core::SortDyn;

use serde_json::{Map, Value, json};
use tks_chunker::correspondence::{Block, block_at, correspondence_blocks};
use tks_dates::pyre::Regex;
use tks_store::{Row, Store};
use tks_textnorm::{is_py_space, loose_key};
use tks_workspace::Workspace;

use crate::{OPEN, flags_of, hidden_reason};

pub const DUP_SAME_DOC: f64 = 0.7;
pub const DUP_CROSS_DOC: f64 = 1.0;
pub const STATUS_MIN_SHARED: usize = 3;
pub const STATUS_MIN_SHARE: f64 = 0.3;
pub const COMPLETION_CUES: [&str; 28] = [
    "done",
    "completed",
    "complete",
    "finished",
    "fixed",
    "resolved",
    "closed",
    "merged",
    "deployed",
    "shipped",
    "released",
    "verified",
    "mitigated",
    "delivered",
    "published",
    "submitted",
    "approved",
    "sent",
    "rolled out",
    "reached all",
    "no longer",
    "addressed",
    "taken care of",
    "cancelled",
    "canceled",
    "withdrawn",
    "not needed",
    "no longer needed",
];
pub const CONTAINER_WORDS: [&str; 7] = ["ticket", "issue", "request", "case", "incident", "thread", "task"];
pub const CLOSURE_VERBS: [&str; 10] = [
    "resolved",
    "closed",
    "completed",
    "complete",
    "done",
    "fixed",
    "cancelled",
    "canceled",
    "withdrawn",
    "mitigated",
];
pub const NOT_DONE_CUES: [&str; 34] = [
    "seems",
    "seem",
    "going",
    "likely",
    "maybe",
    "hopefully",
    "not",
    "never",
    "still",
    "pending",
    "will",
    "would",
    "should",
    "until",
    "once",
    "if",
    "when",
    "yet",
    "almost",
    "partially",
    "partly",
    "need",
    "needs",
    "waiting",
    "blocked",
    "stuck",
    "?",
    "can",
    "could",
    "please",
    "trying",
    "try",
    "planned",
    "plan",
];
const STOP: &str = "a an the and or of to in on at by for with from is are was were be been being this that these those it its as into over \
under will would should can could may might must shall do does did done not no yes we our us you your they their them he she his her i me my \
any all some each per via also just then than so if when once while about after before up out off more most less only new still there here \
which who whom what where why how has have had get got make made";
pub const PERIOD_KINDS: [&str; 3] = ["action", "milestone", "blocker"];
const CLEAR_REASONS: [&str; 2] = ["past_context", "not_a_deadline"];
const DUE_RESOLVED_FLAG: &str = "due_resolved_postpass";
const DUE_PERIOD_FLAG: &str = "due_period";

/// One rule's verdict for one row.
#[derive(Debug, Clone, Default)]
pub struct Change {
    pub set: Map<String, Value>,
    pub evidence: String,
    pub hide: Option<&'static str>,
    pub canonical: Option<String>,
}

pub type Changes = Vec<(String, Change)>;
/// `same_owner(a, b)`: two owner surfaces name one person.
pub type SameOwner<'a> = &'a dyn Fn(&str, &str) -> bool;
/// `addressee(row)`.
pub type AddresseeOf<'a> = &'a dyn Fn(&Row) -> Option<String>;

fn pats() -> &'static [Regex; 4] {
    static P: std::sync::OnceLock<[Regex; 4]> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        let c = |p: &str, i: bool| Regex::new_py(p, i).unwrap_or_else(|_| Regex::never());
        let closure = format!(
            r"\b(?:this|the)\s+(?:{})\s+(?:is|has been|was|has|is being|is now|was now)\s+(?:now\s+|being\s+|been\s+)?(?:\w+ly\s+)?(?:{})\b",
            CONTAINER_WORDS.join("|"),
            CLOSURE_VERBS.join("|")
        );
        [
            c(
                r"[A-Za-z]*[0-9][A-Za-z0-9]*|[A-Z][A-Za-z0-9]*[A-Z][A-Za-z0-9]*|(?<![.!?]\s)(?<!^)\b[A-Z][a-z]{2,}|\b[a-z]+(?:[-_.][a-z0-9]+)+\b",
                false,
            ),
            c(&closure, true),
            c(r"[^.!?\n]+[.!?]?", false),
            c(r"\s+", false),
        ]
    })
}

pub(crate) fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

pub(crate) fn s<'a>(r: &'a Row, k: &str) -> Option<&'a str> {
    r.get(k).and_then(Value::as_str)
}

pub(crate) fn st<'a>(r: &'a Row, k: &str) -> Option<&'a str> {
    s(r, k).filter(|x| !x.is_empty())
}

/// `content_words(s)`.
#[must_use]
pub fn content_words(text: Option<&str>) -> BTreeSet<String> {
    let stop: BTreeSet<&str> = STOP.split_whitespace().collect();
    tks_owner_rule::tokens(text.unwrap_or(""))
        .into_iter()
        .filter(|t| {
            t.chars().count() >= 3 && !stop.contains(t.as_str()) && !t.chars().all(|c| c.is_ascii_digit())
        })
        .collect()
}

/// `marked(s)`: the specifics of a text.
#[must_use]
pub fn marked(text: Option<&str>) -> BTreeSet<String> {
    let t = chars(text.unwrap_or(""));
    pats()[0]
        .find_all(&t)
        .iter()
        .map(|m| t[m.start()..m.end()].iter().collect::<String>().to_lowercase())
        .collect()
}

/// `siblings(a, b, either)`.
#[must_use]
pub fn siblings(a: &Row, b: &Row, either: bool) -> bool {
    let (ma, mb) = (marked(s(a, "text")), marked(s(b, "text")));
    let (x, y) = (
        ma.difference(&mb).next().is_some(),
        mb.difference(&ma).next().is_some(),
    );
    if either { x || y } else { x && y }
}

#[must_use]
pub fn jaccard(left: &BTreeSet<String>, right: &BTreeSet<String>) -> f64 {
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let inter = left.intersection(right).count();
    let union = left.union(right).count();
    #[allow(clippy::cast_precision_loss)]
    let ratio = inter as f64 / union as f64;
    ratio
}

/// `_set_flag(flags, add, remove)`.
#[must_use]
pub fn set_flag(flags: &[String], add: &[&str], remove: &[&str]) -> Value {
    let mut out: Vec<String> = flags
        .iter()
        .filter(|f| !remove.contains(&f.as_str()))
        .cloned()
        .collect();
    for a in add {
        if !out.iter().any(|x| x == a) {
            out.push((*a).to_string());
        }
    }
    if out.is_empty() {
        Value::Null
    } else {
        json!(out.join(","))
    }
}

pub fn doc_key(source_doc: &str) -> String {
    source_doc.strip_suffix(".md").unwrap_or(source_doc).to_string()
}

/// One document: text, manifest entry, correspondence blocks, the multi-pass session (read-only).
pub struct DocCtx<'a> {
    pub doc_id: String,
    pub meta: Value,
    pub text: String,
    pub store: &'a dyn Store,
    pub sess: tks_tasks::Session<'a>,
    blocks: std::cell::OnceCell<Vec<Block>>,
}

impl std::fmt::Debug for DocCtx<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocCtx")
            .field("doc_id", &self.doc_id)
            .finish_non_exhaustive()
    }
}

impl<'a> DocCtx<'a> {
    #[must_use]
    pub fn new(ws: &Workspace, store: &'a dyn Store, doc_id: &str, meta: Value, text: String) -> Self {
        let base = ws.passes_base();
        let persist = base.join("passes").join(doc_id).join("chunks.json").exists();
        let cfg = tks_tasks::PassConfig::default();
        let sess = tks_tasks::Session::new(doc_id, meta.clone(), text.clone(), store, &base, cfg, persist);
        Self {
            doc_id: doc_id.to_string(),
            meta,
            text,
            store,
            sess,
            blocks: std::cell::OnceCell::new(),
        }
    }

    /// `_skip_document(sess) is not None` (a session that cannot be read is not a meeting).
    #[must_use]
    pub fn is_meeting(&self) -> bool {
        tks_passes::analyse::skip_document(&self.sess).is_some()
    }

    #[must_use]
    pub fn blocks(&self) -> &[Block] {
        self.blocks.get_or_init(|| {
            if self.is_meeting() {
                Vec::new()
            } else {
                correspondence_blocks(&self.text, &self.meta)
            }
        })
    }

    /// `locate(text, norm_ws(quote))`.
    #[must_use]
    pub fn span(&self, quote: Option<&str>) -> Option<(usize, usize)> {
        let q = tks_chunker::norm_ws(quote.unwrap_or(""));
        tks_chunker::locate(&self.text, &q, 0)
    }

    /// The session's chunks can be read (the reference raises `SystemExit` when the document changed since it was chunked).
    fn readable(&self) -> bool {
        self.sess.chunks().is_ok()
    }
}

/// `_rec(row)`: a stored row as the record shape of the multi-pass rules.
#[must_use]
pub fn rec_of(r: &Row) -> Value {
    let g = |k: &str| r.get(k).cloned().unwrap_or(Value::Null);
    json!({"kind": g("kind"), "text": g("text"), "quote": g("quote"), "owner": g("owner_surface"), "due": g("due"),
           "due_raw": g("due_raw"), "status": g("status")})
}

/// `_due_cols(rec, meta, text)`: the due columns `commitments.validate_record` stores, and the due flag.
pub fn due_cols(
    rec: &Value,
    meta: &Value,
    text: &str,
) -> Result<(Map<String, Value>, Option<&'static str>), tks_core::Fault> {
    let raw = rec
        .get("due_raw")
        .filter(|v| tks_core::pyval::truthy(v))
        .cloned()
        .unwrap_or(Value::Null);
    let quote = rec.get("quote").and_then(Value::as_str).unwrap_or("");
    let dir = rec.get("date_direction").and_then(Value::as_str);
    let (mut due, mut info) = tks_dates::resolve_field(
        rec.get("due").unwrap_or(&Value::Null),
        &raw,
        meta,
        text,
        quote,
        dir,
        &Value::Null,
    )?;
    let mut flag = None;
    if let Some(dr) = rec.get("due_resolve").filter(|v| !v.is_null()) {
        let cur = due.as_deref().map_or(Value::Null, |d| json!(d));
        if let Some((d, i, f)) = tks_owner_rule::due_resolve::info_from_resolve(dr, &cur) {
            due = d;
            info = i;
            flag = Some(f);
            tks_dates::passed_before_document(&mut info, meta);
        }
    }
    let has = info.as_object().is_some_and(|m| !m.is_empty());
    let mut out = Map::new();
    out.insert("due".into(), due.map_or(Value::Null, |d| json!(d)));
    out.insert(
        "due_basis".into(),
        if has {
            json!(tks_core::pyval::py_json_dumps(&info))
        } else {
            Value::Null
        },
    );
    out.insert(
        "due_confidence".into(),
        info.get("confidence").cloned().unwrap_or(Value::Null),
    );
    out.insert("due_end".into(), info.get("end").cloned().unwrap_or(Value::Null));
    Ok((out, flag))
}

fn decision_fix(d: &Value, key: &str) -> Value {
    let g = |k: &str| d.get(k).cloned().unwrap_or(Value::Null);
    let rule = if g("rule").is_null() {
        g("relative_rule")
    } else {
        g("rule")
    };
    json!({"key": key, "kind": "due_resolve", "period": d["reason"] == "period", "iso": g("iso"), "end": g("end"), "rule": rule,
           "phrase": g("phrase"), "source": g("source"), "basis": g("basis"), "anchor": g("anchor"), "confidence": g("confidence"),
           "label": g("label")})
}

fn fault(f: &tks_core::Fault) -> tks_core::Error {
    f.clone().into()
}

type Res<T> = Result<T, tks_core::Error>;

/// `re.match(rf"^\W*{re.escape(old)}\b", text, re.I)`.
fn names_subject(old: &str, text: &str) -> bool {
    let p = format!(r"^\W*{}\b", tks_dates::items::py::re_escape(old));
    tks_dates::items::py::rx(&p, true)
        .match_start(&chars(text))
        .is_some()
}

/// `rule_layout`.
#[allow(clippy::too_many_lines)]
pub fn rule_layout(ctx: &DocCtx<'_>, rows: &[Row]) -> Res<Changes> {
    let mut recs: HashMap<String, &Row> = HashMap::new();
    let mut list = Vec::new();
    for r in rows {
        let rv = rec_of(r);
        recs.insert(tks_owner_rule::fix_key(&rv).map_err(|f| fault(&f))?, r);
        list.push(rv);
    }
    if !ctx.readable() {
        return Ok(Vec::new());
    }
    let analysis = tks_passes::analyse::fix_analyse(&ctx.sess, &list).map_err(|f| fault(&f))?;
    let mut out = Vec::new();
    for f in &analysis.fixes {
        if f.get("kind").and_then(Value::as_str) != Some("layout") {
            continue;
        }
        let Some(r) = f.get("key").and_then(Value::as_str).and_then(|k| recs.get(k)) else {
            continue;
        };
        let p = f
            .get("patch")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut new = Map::new();
        let mut flags = flags_of(s(r, "flags"));
        if let Some(o) = p.get("owner") {
            new.insert("owner_surface".into(), o.clone());
            let o_s = o.as_str().filter(|x| !x.is_empty());
            let eid = match o_s {
                Some(x) => ctx.store.resolve_entity(x)?,
                None => None,
            };
            new.insert("owner_entity_id".into(), eid.map_or(Value::Null, |e| json!(e)));
            if p.get("owner_tbd").is_some_and(tks_core::pyval::truthy) || o_s.is_none() {
                flags.retain(|x| x != "owner_unverified");
                flags.push("owner_tbd".into());
            } else {
                flags.retain(|x| x != "owner_tbd" && x != "owner_unverified");
            }
        }
        if let Some(dr) = p.get("due_raw") {
            let mut rec = rec_of(r);
            rec["due"] = Value::Null;
            rec["due_raw"] = dr.clone();
            rec["date_direction"] = p.get("date_direction").cloned().unwrap_or(Value::Null);
            if tks_core::pyval::truthy(dr) {
                let d = tks_owner_rule::due_resolve::decide(
                    &rec,
                    None,
                    &[],
                    ctx.is_meeting(),
                    &ctx.meta,
                    &ctx.text,
                )
                .map_err(|f| fault(&f))?;
                let reason = d["reason"].as_str().unwrap_or("");
                if reason == "resolved" || reason == "period" {
                    let key = tks_owner_rule::fix_key(&rec).map_err(|f| fault(&f))?;
                    let fix = decision_fix(&d, &key);
                    let mut one = vec![rec.clone()];
                    tks_owner_rule::due_resolve::apply_fixes(
                        &mut one,
                        &[fix],
                        Some(&ctx.meta),
                        &ctx.text,
                        true,
                    )
                    .map_err(|f| fault(&f))?;
                    rec = one.remove(0);
                }
            }
            let (cols, flag) = due_cols(&rec, &ctx.meta, &ctx.text).map_err(|f| fault(&f))?;
            new.extend(cols);
            new.insert("due_raw".into(), dr.clone());
            flags.retain(|x| x != DUE_RESOLVED_FLAG && x != DUE_PERIOD_FLAG);
            flags.extend(flag.map(str::to_string));
        }
        let old_o = f
            .get("old")
            .and_then(|o| o.get("owner"))
            .and_then(Value::as_str)
            .filter(|x| !x.is_empty());
        if p.contains_key("owner")
            && let Some(old) = old_o
            && names_subject(old, s(r, "text").unwrap_or(""))
            && let Some(full) = f
                .get("item_full")
                .and_then(Value::as_str)
                .filter(|x| !x.is_empty())
        {
            // the text named the wrong owner as its subject: the item line, verbatim
            let one = tks_dates::pyre::Regex::new_py(r"\s+", false)
                .map_or_else(|_| full.to_string(), |re| sub(&re, full, " "));
            new.insert("text".into(), json!(one.trim_matches(is_py_space)));
        }
        new.insert("flags".into(), set_flag(&flags, &[], &[]));
        let ev = format!(
            "item line: {} | label: {}",
            tks_core::pyval::py_str(f.get("item").unwrap_or(&Value::Null)),
            tks_core::pyval::py_str(f.get("tail").unwrap_or(&Value::Null))
        );
        out.push((
            s(r, "rec_id").unwrap_or("").to_string(),
            Change {
                set: new,
                evidence: ev,
                ..Change::default()
            },
        ));
    }
    Ok(out)
}

pub(crate) fn sub(re: &Regex, text: &str, repl: &str) -> String {
    let t = chars(text);
    let mut out = String::new();
    let mut pos = 0;
    for m in re.find_all(&t) {
        out.extend(&t[pos..m.start()]);
        out.push_str(repl);
        pos = m.end();
    }
    out.extend(&t[pos..]);
    out
}

/// `rule_due`: what version 2 of the due post-pass changes on a stored row.
#[allow(clippy::too_many_lines)]
pub fn rule_due(ctx: &DocCtx<'_>, rows: &[Row]) -> Res<Changes> {
    let mut out = Vec::new();
    let modified_only = tks_dates::modified_date_only(&ctx.meta, &ctx.text);
    for r in rows {
        let fl = flags_of(s(r, "flags"));
        let basis: Map<String, Value> = st(r, "due_basis")
            .and_then(|b| tks_core::json::parse_str(b).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        let rid = s(r, "rec_id").unwrap_or("").to_string();
        let basis_s = basis
            .get("basis")
            .map(tks_core::pyval::py_str)
            .unwrap_or_default();
        let basis_s = if basis.get("basis").is_some_and(tks_core::pyval::truthy) {
            basis_s
        } else {
            String::new()
        };
        if basis_s.contains("modified-date-anchor") && st(r, "due").is_some() {
            let mut nb = basis.clone();
            nb.insert("iso".into(), Value::Null);
            nb.insert("end".into(), Value::Null);
            nb.insert("basis".into(), json!("unresolved;modified-date-anchor"));
            nb.insert("confidence".into(), json!("low"));
            nb.insert("stored_iso".into(), r["due"].clone());
            let mut set = Map::new();
            set.insert("due".into(), Value::Null);
            set.insert("due_end".into(), Value::Null);
            set.insert("due_confidence".into(), json!("low"));
            set.insert(
                "due_basis".into(),
                json!(tks_core::pyval::py_json_dumps(&Value::Object(nb))),
            );
            set.insert("flags".into(), set_flag(&fl, &["due_unresolved"], &[]));
            out.push((
                rid,
                Change {
                    set,
                    evidence: "the only anchor is the page's modification date and the body writes no date"
                        .into(),
                    ..Change::default()
                },
            ));
            continue;
        }
        // FR-4: a stored due read with an explicit year from a raw phrase the date reader no longer sees a year in (`November 23
        // 1030 AM`: a time without its colon): the phrase is read again, as ingest reads it now
        if basis_s.contains("explicit-year")
            && let Some(due_now) = st(r, "due")
            && let Some(got) = reread_year(ctx, r, &basis)?
            && got.get("due").and_then(Value::as_str) != Some(due_now)
        {
            let mut set = got;
            set.insert("flags".into(), set_flag(&fl, &[], &[]));
            out.push((
                rid,
                Change {
                    set,
                    evidence: format!(
                        "the stored year of `{}` is not a year (a clock time or out of range); read again",
                        basis
                            .get("raw")
                            .and_then(Value::as_str)
                            .or_else(|| st(r, "due_raw"))
                            .unwrap_or("")
                    ),
                    ..Change::default()
                },
            ));
            continue;
        }
        let (day_pp, period_pp) = (
            fl.iter().any(|f| f == DUE_RESOLVED_FLAG),
            fl.iter().any(|f| f == DUE_PERIOD_FLAG),
        );
        if !(day_pp || period_pp) {
            continue;
        }
        let mut rec = rec_of(r);
        rec["due"] = Value::Null;
        rec["due_raw"] = basis
            .get("raw")
            .filter(|v| tks_core::pyval::truthy(v))
            .cloned()
            .unwrap_or_else(|| r.get("due_raw").cloned().unwrap_or(Value::Null));
        let span = if ctx.blocks().is_empty() {
            None
        } else {
            ctx.span(s(r, "quote"))
        };
        let mut d = tks_owner_rule::due_resolve::decide(
            &rec,
            span,
            ctx.blocks(),
            ctx.is_meeting(),
            &ctx.meta,
            &ctx.text,
        )
        .map_err(|f| fault(&f))?;
        // RX-1: the stored `raw` may be the bare weekday of a longer phrase the row's own `due_raw` still holds (`Friday` of `the
        // Friday after the holiday week`): decide again on that phrase, and keep the answer when it is an anchored day
        let anchored = |x: &Value| {
            x["reason"] == "resolved" && x["rule"].as_str().is_some_and(|r| r.starts_with("anchored:"))
        };
        if day_pp && !anchored(&d) && st(r, "due_raw").is_some_and(|raw| Some(raw) != rec["due_raw"].as_str())
        {
            let mut full = rec.clone();
            full["due_raw"] = r.get("due_raw").cloned().unwrap_or(Value::Null);
            let d2 = tks_owner_rule::due_resolve::decide(
                &full,
                span,
                ctx.blocks(),
                ctx.is_meeting(),
                &ctx.meta,
                &ctx.text,
            )
            .map_err(|f| fault(&f))?;
            if anchored(&d2) {
                rec = full;
                d = d2;
            }
        }
        let reason = d["reason"].as_str().unwrap_or("");
        let dget = |k: &str| d.get(k).filter(|v| !v.is_null());
        let due_now = st(r, "due");
        let kind = s(r, "kind").unwrap_or("");
        let mut why: Option<String> = None;
        let mut clear = false;
        let mut apply = false;
        if day_pp && due_now.is_some() {
            if CLEAR_REASONS.contains(&reason) || (reason == "no_anchor" && modified_only) {
                clear = true;
                why = Some(if reason == "no_anchor" {
                    "the document date is a modification date".into()
                } else {
                    reason.to_string()
                });
            } else if reason == "resolved"
                && dget("rule").and_then(Value::as_str) == Some("past_weekday")
                && d.get("iso").and_then(Value::as_str) != due_now
            {
                apply = true;
                why = Some("a past weekday".into());
            } else if reason == "resolved"
                && d.get("iso").and_then(Value::as_str) == due_now
                && dget("end").is_some_and(tks_core::pyval::truthy)
                && dget("end") != r.get("due_end")
            {
                apply = true;
                why = Some("a second day (`A or B`)".into());
            } else if anchored(&d) && d.get("iso").and_then(Value::as_str) != due_now {
                apply = true;
                why = Some("a day that depends on another day (RX-1)".into());
            }
        } else if period_pp
            && due_now.is_none()
            && PERIOD_KINDS.contains(&kind)
            && reason == "period"
            && dget("iso").is_some_and(tks_core::pyval::truthy)
            && dget("end").is_some_and(tks_core::pyval::truthy)
        {
            apply = true;
            why = Some("the span of a relative period".into());
        } else if period_pp
            && due_now.is_none()
            && PERIOD_KINDS.contains(&kind)
            && reason == "resolved"
            && dget("rule").and_then(Value::as_str) == Some("end_of_period")
        {
            apply = true;
            why = Some("the last day of the period".into());
        }
        let new: Map<String, Value> = if clear {
            let mut m = Map::new();
            for k in ["due", "due_end", "due_confidence", "due_basis"] {
                m.insert(k.into(), Value::Null);
            }
            m.insert("flags".into(), set_flag(&fl, &[], &[DUE_RESOLVED_FLAG]));
            m
        } else if apply {
            let key = tks_owner_rule::fix_key(&rec).map_err(|f| fault(&f))?;
            let mut fix = decision_fix(&d, &key);
            for k in ["header", "style", "direction"] {
                if let Some(v) = d.get(k).filter(|v| tks_core::pyval::truthy(v)) {
                    fix[k] = v.clone();
                }
            }
            let mut one = vec![rec.clone()];
            tks_owner_rule::due_resolve::apply_fixes(&mut one, &[fix], Some(&ctx.meta), &ctx.text, true)
                .map_err(|f| fault(&f))?;
            let rec2 = one.remove(0);
            let (cols, flag) = due_cols(&rec2, &ctx.meta, &ctx.text).map_err(|f| fault(&f))?;
            let mut m = cols;
            m.insert(
                "due_raw".into(),
                rec2.get("due_raw").cloned().unwrap_or(Value::Null),
            );
            let mut f2: Vec<String> = fl
                .iter()
                .filter(|x| *x != DUE_RESOLVED_FLAG && *x != DUE_PERIOD_FLAG)
                .cloned()
                .collect();
            f2.extend(flag.map(str::to_string));
            m.insert("flags".into(), set_flag(&f2, &[], &[]));
            m
        } else {
            continue;
        };
        let same = ["due", "due_end"]
            .iter()
            .all(|k| new.get(*k).unwrap_or(&Value::Null) == r.get(*k).unwrap_or(&Value::Null));
        if same {
            continue;
        }
        let phrase = d
            .get("phrase")
            .filter(|v| tks_core::pyval::truthy(v))
            .map(tks_core::pyval::py_str)
            .unwrap_or_default();
        let ev = format!(
            "due post-pass v{}: {} ({phrase})",
            tks_owner_rule::due_resolve::RULE_VERSION,
            why.unwrap_or_default()
        );
        out.push((
            rid,
            Change {
                set: new,
                evidence: ev,
                ..Change::default()
            },
        ));
    }
    Ok(out)
}

/// FR-4: the due columns of `r` read again from its raw phrase when the phrase no longer yields an explicit year; `None` when it still
/// does (the stored year stands) or there is no phrase.
fn reread_year(ctx: &DocCtx<'_>, r: &Row, basis: &Map<String, Value>) -> Res<Option<Map<String, Value>>> {
    let raw = basis
        .get("raw")
        .and_then(Value::as_str)
        .filter(|x| !x.is_empty())
        .or_else(|| st(r, "due_raw"));
    let Some(raw) = raw else { return Ok(None) };
    let quote = s(r, "quote").unwrap_or("");
    let order = tks_dates::order_hint(&ctx.meta, &[quote, &ctx.text]).map_err(|f| fault(&f))?;
    let Some(p) = tks_dates::parse_partial(raw, order).map_err(|f| fault(&f))? else {
        return Ok(None);
    };
    if p.year.is_some() {
        return Ok(None);
    }
    let mut rec = rec_of(r);
    rec["due"] = Value::Null;
    rec["due_raw"] = json!(raw);
    let (cols, _) = due_cols(&rec, &ctx.meta, &ctx.text).map_err(|f| fault(&f))?;
    if cols.get("due").is_none_or(Value::is_null) {
        return Ok(None);
    }
    let mut m = cols;
    m.insert("due_raw".into(), json!(raw));
    Ok(Some(m))
}

/// `rule_stated_by`.
pub fn rule_stated_by(ctx: &DocCtx<'_>, rows: &[Row]) -> Res<Changes> {
    let todo: Vec<&Row> = rows.iter().filter(|r| st(r, "stated_by").is_none()).collect();
    if todo.is_empty() || !ctx.readable() {
        return Ok(Vec::new());
    }
    let mut by_key: HashMap<String, &Row> = HashMap::new();
    let mut list = Vec::new();
    for r in &todo {
        let rv = rec_of(r);
        by_key.insert(tks_owner_rule::fix_key(&rv).map_err(|f| fault(&f))?, r);
        list.push(rv);
    }
    let res = tks_passes::analyse::stated_analyse(&ctx.sess, &list);
    let mut out = Vec::new();
    for f in res["fixes"].as_array().into_iter().flatten() {
        let Some(r) = f.get("key").and_then(Value::as_str).and_then(|k| by_key.get(k)) else {
            continue;
        };
        let mut set = Map::new();
        set.insert("stated_by".into(), f["stated_by"].clone());
        set.insert("stated_at".into(), f["stated_at"].clone());
        let hdr = tks_core::pyval::py_str(f["basis"].get("stated_by_header").unwrap_or(&Value::Null));
        out.push((
            s(r, "rec_id").unwrap_or("").to_string(),
            Change {
                set,
                evidence: format!("header: {hdr}"),
                ..Change::default()
            },
        ));
    }
    Ok(out)
}

/// `_completion_sentences(text, own, block_date)`: `[(sentence, start)]` of a block's own text that report completion.
fn completion_sentences(
    text: &[char],
    own: &[(usize, usize)],
    block_date: Option<&str>,
) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    let mut retracted = 0usize;
    let bd = block_date.and_then(|d| tks_dates::parse_date_value(&json!(d)));
    let sent_rx = &pats()[2];
    for (s0, e0) in own {
        let e = (*e0).min(text.len());
        let s = (*s0).min(e);
        let sub_t = &text[..e];
        let mut pos = s;
        while pos <= e {
            let Some(m) = sent_rx.search_from(sub_t, pos) else {
                break;
            };
            pos = if m.end() == m.start() {
                m.end() + 1
            } else {
                m.end()
            };
            let raw: String = sub_t[m.start()..m.end()].iter().collect();
            let sent = raw.trim_matches(is_py_space).to_string();
            if sent.is_empty() {
                continue;
            }
            let mut low = String::from(" ");
            let mut sep = false;
            for c in sent.to_lowercase().chars() {
                if c.is_ascii_lowercase() || c == '?' {
                    if sep {
                        low.push(' ');
                        sep = false;
                    }
                    low.push(c);
                } else {
                    sep = true;
                }
            }
            if sep {
                low.push(' ');
            }
            low.push(' ');
            let has = |c: &str| low.contains(&format!(" {c} "));
            if RETRACT_CUES.iter().any(|c| has(c)) {
                // FR-3b: a later sentence of the same block says the work is still open: the completions before it are taken back
                retracted = out.len();
            }
            if !COMPLETION_CUES.iter().any(|c| has(c)) {
                continue;
            }
            if NOT_DONE_CUES
                .iter()
                .any(|c| if *c == "?" { sent.contains('?') } else { has(c) })
            {
                continue;
            }
            if let Some(bd) = bd
                && tks_dates::full_dates(&sent, None)
                    .unwrap_or_default()
                    .iter()
                    .any(|x| x.date > bd)
            {
                continue;
            }
            out.push((sent, m.start()));
        }
    }
    out.split_off(retracted)
}

/// FR-3b: words of a sentence that keep the block's work open (`It will remain open until each check is marked fixed.`,
/// `The ticket was reopened.`), after a sentence of the same block that reported it complete.
const RETRACT_CUES: [&str; 12] = [
    "remain open",
    "remains open",
    "stay open",
    "stays open",
    "still open",
    "kept open",
    "reopen",
    "reopened",
    "reopens",
    "not yet resolved",
    "not yet complete",
    "not yet done",
];

/// The completion evidence of a document's correspondence: the person-written, dated, unquoted blocks and the sentences of them that
/// report completion (`done`) or close the thread's subject (`closures`). Read once per document by `rule_status` and `rule_thread`.
#[derive(Debug)]
pub struct Closure {
    done: Vec<((String, String), String, BTreeSet<String>)>,
    closures: Vec<((String, String), String)>,
    first: usize,
}

impl Closure {
    /// `None` when the document has fewer than 2 such blocks or no completion sentence.
    #[must_use]
    pub fn of(ctx: &DocCtx<'_>) -> Option<Self> {
        let all = ctx.blocks();
        let blocks: Vec<&Block> = all
            .iter()
            .filter(|b| {
                !b.quoted && b.block_date.as_ref().is_some_and(|d| !d.is_empty()) && b.author_kind == "person"
            })
            .collect();
        if blocks.len() < 2 {
            return None;
        }
        let t = chars(&ctx.text);
        let mut done: Vec<((String, String), String, BTreeSet<String>)> = Vec::new();
        let mut closures: Vec<((String, String), String)> = Vec::new();
        for b in &blocks {
            for (sent, _st) in completion_sentences(&t, &b.own, b.block_date.as_deref()) {
                let w = content_words(Some(&sent));
                if pats()[1].search(&chars(&sent)).is_some() {
                    closures.push((block_order(b), sent.clone()));
                }
                done.push((block_order(b), sent, w));
            }
        }
        if done.is_empty() {
            return None;
        }
        let first = blocks.iter().map(|b| b.start).min().unwrap_or(0);
        Some(Self {
            done,
            closures,
            first,
        })
    }

    /// The later block that reports the row's work complete (most shared content words), else the latest later closure of the
    /// thread: `(day, sentence)`. `None` when the row's quote is not found, or is in an undated block after the first dated one.
    #[must_use]
    pub fn evidence(&self, ctx: &DocCtx<'_>, r: &Row) -> Option<(String, String)> {
        let all = ctx.blocks();
        let sp = ctx.span(s(r, "quote"))?;
        let mut b = block_at(all, sp.0, Some(sp.1));
        while let Some(x) = b {
            if !(x.quoted && x.parent.is_some()) {
                break;
            }
            b = x.parent.and_then(|p| all.get(p));
        }
        let when = match b {
            Some(x) if x.block_date.as_ref().is_some_and(|d| !d.is_empty()) => block_order(x),
            _ if sp.1 <= self.first => (String::new(), String::new()),
            _ => return None,
        };
        let mut words = content_words(s(r, "text"));
        words.extend(content_words(s(r, "quote")));
        let mut best: Option<(usize, String, String)> = None;
        for (k, sent, w) in &self.done {
            if *k <= when {
                continue;
            }
            let shared = words.intersection(w).count();
            #[allow(clippy::cast_precision_loss)]
            let share = shared as f64 / words.len().max(1) as f64;
            if shared >= STATUS_MIN_SHARED
                && share >= STATUS_MIN_SHARE
                && best.as_ref().is_none_or(|b| shared > b.0)
            {
                best = Some((shared, k.0.clone(), sent.clone()));
            }
        }
        if best.is_none()
            && let Some(c) = self.closures.iter().filter(|c| c.0 > when).max()
        {
            best = Some((0, c.0.0.clone(), c.1.clone()));
        }
        best.map(|(_, day, sent)| (day, sent))
    }
}

fn block_order(b: &Block) -> (String, String) {
    (
        b.block_date.clone().unwrap_or_default(),
        b.timestamp.clone().unwrap_or_default(),
    )
}

/// `rule_status`: a LATER correspondence block of the thread reports the work complete, or closes the thread's subject.
pub fn rule_status(ctx: &DocCtx<'_>, rows: &[Row]) -> Changes {
    let Some(cl) = Closure::of(ctx) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for r in rows {
        let (status, kind) = (s(r, "status").unwrap_or(""), s(r, "kind").unwrap_or(""));
        if !OPEN.contains(&status) || !matches!(kind, "action" | "blocker") {
            continue;
        }
        if let Some((day, sent)) = cl.evidence(ctx, r) {
            let mut set = Map::new();
            set.insert("status".into(), json!("done"));
            set.insert("flags".into(), set_flag(&flags_of(s(r, "flags")), &[], &[]));
            let cut: String = sent.chars().take(200).collect();
            out.push((
                s(r, "rec_id").unwrap_or("").to_string(),
                Change {
                    set,
                    evidence: format!("later block {day}: {cut}"),
                    ..Change::default()
                },
            ));
        }
    }
    out
}

/// RX-13 `rule_thread`: the repairs of `tks_threads::repair` on stored rows: a `done` row whose quote only states a condition for
/// later becomes `hedged`; an owner text that is a role the reader holds (`interim manager`, with `poc.owner_roles`) becomes the
/// reader in a document that names the reader and gives that role to nobody else. `reader` = the reader and its entity id.
#[must_use]
pub fn rule_thread(
    ctx: &DocCtx<'_>,
    rows: &[Row],
    reader: Option<(&tks_threads::Reader<'_>, &str)>,
) -> Changes {
    let mentions = reader.is_some_and(|(r, _)| (r.mentioned_in)(&ctx.text));
    let mut out = Vec::new();
    // RT-2: a later message of the thread that lifts a stored blocked row (read once per document)
    let recs: Vec<Value> = rows
        .iter()
        .map(|r| json!({"kind": s(r, "kind"), "text": s(r, "text"), "quote": s(r, "quote"), "status": s(r, "status")}))
        .collect();
    let later = tks_threads::lifted(&ctx.text, &ctx.meta, &recs);
    // FR-3: a later message that reports the work complete (the `status` rule's evidence) outranks the quote's condition for later:
    // the condition was met, so a closed row is not reopened as `hedged`
    let closure = Closure::of(ctx);
    let closed = |r: &Row| {
        matches!(s(r, "kind"), Some("action" | "blocker"))
            && closure.as_ref().is_some_and(|c| c.evidence(ctx, r).is_some())
    };
    for (r, lt) in rows.iter().zip(later) {
        let owner_entity = s(r, "owner_entity_id").filter(|x| !x.is_empty());
        let rec = json!({"kind": s(r, "kind"), "text": s(r, "text"), "quote": s(r, "quote"), "status": s(r, "status"),
                         "owner": if owner_entity.is_some() { None } else { s(r, "owner_surface") }});
        let Some(rep) = tks_threads::repair(&ctx.text, &rec, reader.map(|x| x.0), mentions) else {
            if let Some(l) = lt {
                let mut set = Map::new();
                set.insert("status".into(), json!(l.status));
                let evidence = format!("blocker reported lifted by {} on {}: {}", l.by, l.day, l.reply);
                set.insert("flags".into(), set_flag(&flags_of(s(r, "flags")), &[], &[]));
                out.push((
                    s(r, "rec_id").unwrap_or("").to_string(),
                    Change {
                        set,
                        evidence,
                        ..Change::default()
                    },
                ));
            }
            continue;
        };
        let mut set = Map::new();
        let evidence = match rep {
            tks_threads::Repair::Conditional(_) if closed(r) => continue,
            tks_threads::Repair::Conditional(cue) => {
                set.insert("status".into(), json!("hedged"));
                format!("the quote states a condition for later (`{cue}`), no completion")
            }
            tks_threads::Repair::ReaderRole(role, qual) => {
                let Some((rd, eid)) = reader else { continue };
                set.insert("owner_surface".into(), json!(rd.display));
                set.insert("owner_entity_id".into(), json!(eid));
                format!(
                    "owner `{}` is the reader's role `{role}`{}",
                    s(r, "owner_surface").unwrap_or(""),
                    qual.map(|q| format!(" ({q})")).unwrap_or_default()
                )
            }
        };
        set.insert("flags".into(), set_flag(&flags_of(s(r, "flags")), &[], &[]));
        out.push((
            s(r, "rec_id").unwrap_or("").to_string(),
            Change {
                set,
                evidence,
                ..Change::default()
            },
        ));
    }
    out
}

/// R5-4 `rule_owner_name`: a stored row whose owner is a bare first name bound to the registry's holder of that alias, in a document
/// that names another person of that first name: bound to that person when the registry knows them, unbound otherwise (also when
/// several people share the first name). The rows the ingest rule (`tks_validate` via `tks_owner_rule::first_name`) would have bound so.
pub fn rule_owner_name(ctx: &DocCtx<'_>, rows: &[Row]) -> Changes {
    let reg = tks_engine::registry::StoreRegistry::new(ctx.store);
    let mut out = Vec::new();
    for r in rows {
        let (Some(owner), Some(eid)) = (
            s(r, "owner_surface"),
            s(r, "owner_entity_id").filter(|x| !x.is_empty()),
        ) else {
            continue;
        };
        let (set_to, evidence) = match tks_owner_rule::first_name::bind(owner, Some(eid), &ctx.text, &reg) {
            tks_owner_rule::first_name::Binding::Keep => continue,
            tks_owner_rule::first_name::Binding::Rebind(e, n) => (
                json!(e),
                format!("owner `{owner}` is {n}, whom the document names (not {eid})"),
            ),
            tks_owner_rule::first_name::Binding::Unbind(n) => (
                Value::Null,
                format!("owner `{owner}`: the document names {n}, not {eid}; left unbound"),
            ),
        };
        let mut set = Map::new();
        set.insert("owner_entity_id".into(), set_to);
        set.insert("flags".into(), set_flag(&flags_of(s(r, "flags")), &[], &[]));
        out.push((
            s(r, "rec_id").unwrap_or("").to_string(),
            Change {
                set,
                evidence,
                ..Change::default()
            },
        ));
    }
    out
}

/// OA-1 `rule_addressee`: a stored ask with no owner whose source words ask the person spoken to to do something
/// ([`tks_asks::direct::request_to_you`]), in a chat message spoken to the reader ([`tks_asks::direct::direct_to_reader`]: a two-person
/// conversation, or a short message answering the reader's): the reader's to do. `you` in a message to the reader is the reader; the
/// extractor wrote the row with no owner (or dropped one it could not find in the chunk) because the reader's name is not in it.
pub fn rule_addressee(ctx: &DocCtx<'_>, rows: &[Row], reader: Option<(&tks_asks::Owner, &str)>) -> Changes {
    let Some((owner, display)) = reader else {
        return Vec::new();
    };
    let mut out = causative(ctx, rows, owner, display);
    if !tks_asks::chat::is_chat(tks_asks::direct::source_type(&ctx.text).as_deref()) {
        return out;
    }
    let text: Vec<char> = ctx.text.chars().collect();
    out.extend(handoff(ctx, &text, rows, owner, display));
    for r in rows {
        if !matches!(s(r, "kind"), Some("action" | "milestone"))
            || !s(r, "status").is_some_and(|x| OPEN.contains(&x))
            || s(r, "owner_surface").is_some()
            || s(r, "owner_entity_id").is_some()
            || hidden_reason(s(r, "flags")).is_some()
        {
            continue;
        }
        let quote = s(r, "quote").unwrap_or("");
        // A6-9: in a one-to-one conversation a question or a link sent for review is put to the reader too (not a record the
        // extraction itself stored as a hedge: a suggestion put as a question, `maybe that would be a good way?`)
        if !(tks_asks::direct::request_to_you(quote)
            || (s(r, "status") != Some("hedged")
                && tks_asks::direct::one_to_one(&ctx.text)
                && tks_asks::direct::dm_request(quote)))
        {
            continue;
        }
        let Some(author) = tks_asks::direct::direct_to_reader(&text, &ctx.text, ctx.blocks(), quote, owner)
        else {
            continue;
        };
        let mut set = Map::new();
        set.insert("owner_surface".into(), json!(display));
        set.insert("owner_entity_id".into(), json!(owner.entity_id));
        set.insert(
            "flags".into(),
            set_flag(&flags_of(s(r, "flags")), &[], &["owner_unverified", "owner_tbd"]),
        );
        out.push((
            s(r, "rec_id").unwrap_or("").to_string(),
            Change {
                set,
                evidence: format!(
                    "{author} asks the reader in a message spoken to them: {}",
                    cut(quote, 120)
                ),
                ..Change::default()
            },
        ));
    }
    out
}

/// A6b-3: the reader's promise to have another person do something (`I will have Dana prioritize X`), stored with that person as its
/// owner: the reader is the one who committed, so the record is theirs (the person named does the work, and their own record of it,
/// if any, stays theirs). Only an open action, the reader's own words in a message of theirs, the owner the extraction gave is the
/// person the promise names.
fn causative(ctx: &DocCtx<'_>, rows: &[Row], owner: &tks_asks::Owner, display: &str) -> Changes {
    let mut out = Vec::new();
    for r in rows {
        let (Some(surface), Some(quote)) = (s(r, "owner_surface"), s(r, "quote")) else {
            continue;
        };
        if s(r, "kind") != Some("action")
            || !s(r, "status").is_some_and(|x| OPEN.contains(&x))
            || hidden_reason(s(r, "flags")).is_some()
            || owner.names(Some(surface))
            || s(r, "owner_entity_id").is_some_and(|e| e == owner.entity_id)
        {
            continue;
        }
        let Some(who) = tks_asks::direct::causative_doer(quote) else {
            continue;
        };
        let first = |x: &str| x.split([' ', ',']).find(|w| !w.is_empty()).map(str::to_lowercase);
        let named = surface.to_lowercase().contains(&who.to_lowercase())
            || (first(&who) == first(surface))
            || surface.split(", ").nth(1).map(str::to_lowercase) == first(&who);
        if !named || !tks_asks::direct::said_by_reader_in_block(&ctx.text, ctx.blocks(), quote, owner) {
            continue;
        }
        let mut set = Map::new();
        set.insert("owner_surface".into(), json!(display));
        set.insert("owner_entity_id".into(), json!(owner.entity_id));
        set.insert(
            "flags".into(),
            set_flag(&flags_of(s(r, "flags")), &[], &["owner_unverified", "owner_tbd"]),
        );
        out.push((
            s(r, "rec_id").unwrap_or("").to_string(),
            Change {
                set,
                evidence: format!("the reader commits to having {who} do it: {}", cut(quote, 120)),
                ..Change::default()
            },
        ));
    }
    out
}

/// LH-1: a stored `decision` that is another person's `let's` proposal handed to the reader in a message spoken to them
/// ([`tks_asks::direct::handoff_to_reader`]: conditioned on the reader, the speaker keeping the later step, or the reader taking it
/// on): an action of the reader. Only an open decision with no owner or the speaker as owner, not hidden; the text and the status
/// stay. The reader's own `let's` and a proposal to a group or a third person stay decisions.
fn handoff(ctx: &DocCtx<'_>, text: &[char], rows: &[Row], owner: &tks_asks::Owner, display: &str) -> Changes {
    let mut out = Vec::new();
    for r in rows {
        let Some(quote) = s(r, "quote") else { continue };
        if s(r, "kind") != Some("decision")
            || !s(r, "status").is_some_and(|x| OPEN.contains(&x))
            || hidden_reason(s(r, "flags")).is_some()
            || s(r, "owner_entity_id").is_some_and(|e| e == owner.entity_id)
            || owner.names(s(r, "owner_surface"))
        {
            continue;
        }
        let Some((author, why)) =
            tks_asks::direct::handoff_to_reader(text, &ctx.text, ctx.blocks(), quote, owner)
        else {
            continue;
        };
        // an owner the extraction gave must be the speaker (`Sorin decided ...`): a third person's decision is not handed over
        if let Some(o) = s(r, "owner_surface").filter(|o| !o.trim().is_empty()) {
            let words = |x: &str| -> BTreeSet<String> {
                x.split(|c: char| !c.is_alphanumeric())
                    .filter(|w| w.chars().count() >= 2)
                    .map(str::to_lowercase)
                    .collect()
            };
            let (ow, aw) = (words(o), words(&author));
            if ow.is_disjoint(&aw) {
                continue;
            }
        }
        let mut set = Map::new();
        set.insert("kind".into(), json!("action"));
        set.insert("owner_surface".into(), json!(display));
        set.insert("owner_entity_id".into(), json!(owner.entity_id));
        set.insert(
            "flags".into(),
            set_flag(&flags_of(s(r, "flags")), &[], &["owner_unverified", "owner_tbd"]),
        );
        out.push((
            s(r, "rec_id").unwrap_or("").to_string(),
            Change {
                set,
                evidence: format!(
                    "{author}'s proposal hands the act to the reader ({}): {}",
                    why.name(),
                    cut(quote, 120)
                ),
                ..Change::default()
            },
        ));
    }
    out
}

fn cut(t: &str, n: usize) -> String {
    t.chars().take(n).collect()
}

fn newest_written_date(text: &str) -> Option<chrono::NaiveDate> {
    tks_dates::full_dates(text, None)
        .unwrap_or_default()
        .iter()
        .map(|x| x.date)
        .max()
}

/// FR-5: the row's due was read from a machine timestamp: an ISO day followed by a time with `T`, with seconds, or with a zone
/// (`2029-03-04T05:06Z`, `2029-03-04 05:06:07`, `2029-03-04 05:06 UTC`, `20290304T050607Z`), or a 10- or 13-digit epoch. A day
/// alone (`2029-03-04`) or a day with a written clock time (`2029-03-04 10:00`) is a date a person wrote.
#[must_use]
pub fn due_from_timestamp(r: &Row) -> bool {
    let basis_raw = st(r, "due_basis")
        .and_then(|b| tks_core::json::parse_str(b).ok())
        .and_then(|v| v.get("raw").and_then(Value::as_str).map(str::to_string));
    [st(r, "due_raw").map(str::to_string), basis_raw]
        .into_iter()
        .flatten()
        .any(|x| is_machine_timestamp(&x))
}

/// FR-5: `raw` is a machine timestamp (see [`due_from_timestamp`]).
#[must_use]
pub fn is_machine_timestamp(raw: &str) -> bool {
    static RX: std::sync::OnceLock<[Regex; 3]> = std::sync::OnceLock::new();
    let rx = RX.get_or_init(|| {
        let mk = |p: &str| Regex::new_py(p, true).unwrap_or_else(|_| Regex::never());
        [
            // extended: groups 1 separator, 2 seconds, 3 zone
            mk(r"^\s*`?[0-9]{4}-[0-9]{2}-[0-9]{2}(T|\s+)[0-9]{2}:[0-9]{2}(:[0-9]{2}(?:\.[0-9]+)?)?\s*(Z|UTC|GMT|[+-][0-9]{2}:?[0-9]{2})?`?\s*$"),
            // basic: 20290304T050607Z
            mk(r"^\s*`?[0-9]{8}T[0-9]{4,6}(?:\.[0-9]+)?(?:Z|[+-][0-9]{4})?`?\s*$"),
            // epoch seconds or milliseconds
            mk(r"^\s*`?(?:[0-9]{10}|[0-9]{13})`?\s*$"),
        ]
    });
    let t: Vec<char> = raw.chars().collect();
    if rx[1].search(&t).is_some() || rx[2].search(&t).is_some() {
        return true;
    }
    let Some(m) = rx[0].search(&t) else {
        return false;
    };
    // `2029-03-04 10:00` alone (no T, no seconds, no zone) is a time a person wrote
    m.text(&t, 1).is_some_and(|x| x.eq_ignore_ascii_case("t")) || m.span(2).is_some() || m.span(3).is_some()
}

/// `rule_stale(ctx, rows, today)`.
#[must_use]
pub fn rule_stale(ctx: &DocCtx<'_>, rows: &[Row], today: chrono::NaiveDate) -> Changes {
    let cut = today - chrono::Duration::days(crate::STALE_AFTER_DAYS);
    let mut doc_day = ctx.meta.get("date").and_then(tks_dates::parse_date_value);
    if tks_dates::modified_date_only(&ctx.meta, &ctx.text) {
        doc_day = newest_written_date(&ctx.text);
    }
    let mut out = Vec::new();
    for r in rows {
        if !OPEN.contains(&s(r, "status").unwrap_or("")) || hidden_reason(s(r, "flags")).is_some() {
            continue;
        }
        let last_s: String = st(r, "due_end")
            .or_else(|| st(r, "due"))
            .unwrap_or("")
            .chars()
            .take(10)
            .collect();
        // FR-5: a due read from a machine timestamp the document quotes (a record's `last updated 2029-03-04T05:06:07Z`) is when the
        // data was written, not when the work is due: the row is judged by the document's own date instead
        let last = tks_dates::parse_date_value(&json!(last_s)).filter(|_| !due_from_timestamp(r));
        let why = match (last, doc_day) {
            (Some(l), _) if l < cut => Some(format!(
                "due {l} is more than {} days before {today}",
                crate::STALE_AFTER_DAYS
            )),
            (None, Some(d)) if d < cut => Some(format!(
                "the document's newest date {d} is more than {} days before {today}",
                crate::STALE_AFTER_DAYS
            )),
            _ => None,
        };
        if let Some(why) = why {
            let mut set = Map::new();
            set.insert(
                "flags".into(),
                set_flag(&flags_of(s(r, "flags")), &["stale"], &[]),
            );
            out.push((
                s(r, "rec_id").unwrap_or("").to_string(),
                Change {
                    set,
                    evidence: why,
                    hide: Some("stale"),
                    canonical: None,
                },
            ));
        }
    }
    out
}

fn canon_rank(r: &Row) -> (u8, u8, u8, usize, String) {
    (
        u8::from(st(r, "owner_surface").is_none()),
        u8::from(st(r, "due").is_none()),
        u8::from(s(r, "kind") != Some("action")),
        s(r, "quote").unwrap_or("").chars().count(),
        s(r, "rec_id").unwrap_or("").to_string(),
    )
}

struct Uf(HashMap<String, String>);

impl Uf {
    fn find(&mut self, x: &str) -> String {
        let mut x = x.to_string();
        loop {
            let p = self.0.get(&x).cloned().unwrap_or_else(|| x.clone());
            if p == x {
                return x;
            }
            let gp = self.0.get(&p).cloned().unwrap_or_else(|| p.clone());
            self.0.insert(x.clone(), gp.clone());
            x = gp;
        }
    }
    fn union_into(&mut self, a: &str, b: &str) {
        let (ra, rb) = (self.find(a), self.find(b));
        self.0.insert(ra, rb);
    }
}

fn groups_in_order(live: &[&Row], uf: &mut Uf) -> Vec<Vec<Row>> {
    let mut idx: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<Vec<Row>> = Vec::new();
    for r in live {
        let root = uf.find(s(r, "rec_id").unwrap_or(""));
        let i = *idx.entry(root).or_insert_with(|| {
            out.push(Vec::new());
            out.len() - 1
        });
        out[i].push((*r).clone());
    }
    out
}

/// DP-1: a group joined through rows that name no object (an ask told without its person) can hold two rows that `apart` tells
/// apart (the same ask for two people): the group splits into the fewest parts, in order, none holding two such rows.
fn part_apart(g: Vec<Row>, apart: &dyn Fn(&Row, &Row) -> bool) -> Vec<Vec<Row>> {
    let mut parts: Vec<Vec<Row>> = Vec::new();
    for r in g {
        if let Some(p) = parts
            .iter_mut()
            .find(|p| p.iter().all(|x| !apart(x, &r) && !apart(&r, x)))
        {
            p.push(r);
        } else {
            parts.push(vec![r]);
        }
    }
    parts
}

/// `rule_duplicate_doc(rows, same_owner)`: restatements of one item inside one document.
#[must_use]
pub fn rule_duplicate_doc(rows: &[Row], same_owner: Option<SameOwner<'_>>) -> Changes {
    let live: Vec<&Row> = rows
        .iter()
        .filter(|r| hidden_reason(s(r, "flags")).is_none())
        .collect();
    let words: HashMap<String, BTreeSet<String>> = live
        .iter()
        .map(|r| {
            (
                s(r, "rec_id").unwrap_or("").to_string(),
                content_words(s(r, "text")),
            )
        })
        .collect();
    let qkey: HashMap<String, String> = live
        .iter()
        .map(|r| {
            (
                s(r, "rec_id").unwrap_or("").to_string(),
                loose_key(s(r, "quote").unwrap_or(""), false),
            )
        })
        .collect();
    let mut uf = Uf(HashMap::new());
    for (i, a) in live.iter().enumerate() {
        for b in &live[i + 1..] {
            let (sa, sb) = (s(a, "status").unwrap_or(""), s(b, "status").unwrap_or(""));
            if sa != sb && (sa == "done" || sb == "done") {
                continue;
            }
            let (oa, ob) = (
                tks_owner_rule::tokens(s(a, "owner_surface").unwrap_or("")),
                tks_owner_rule::tokens(s(b, "owner_surface").unwrap_or("")),
            );
            if !oa.is_empty()
                && !ob.is_empty()
                && !oa.iter().any(|x| ob.contains(x))
                && !same_owner.is_some_and(|f| {
                    f(
                        s(a, "owner_surface").unwrap_or(""),
                        s(b, "owner_surface").unwrap_or(""),
                    )
                })
            {
                continue;
            }
            if let (Some(da), Some(db)) = (st(a, "due"), st(b, "due"))
                && da != db
            {
                continue;
            }
            if siblings(a, b, false) {
                continue;
            }
            let (ida, idb) = (s(a, "rec_id").unwrap_or(""), s(b, "rec_id").unwrap_or(""));
            let (ka, kb) = (&qkey[ida], &qkey[idb]);
            let same = (!ka.is_empty() && ka == kb)
                || jaccard(&words[ida], &words[idb]) >= DUP_SAME_DOC
                || (ka.chars().count() > 40
                    && kb.chars().count() > 40
                    && (kb.contains(ka.as_str()) || ka.contains(kb.as_str())));
            if same {
                uf.union_into(ida, idb);
            }
        }
    }
    let mut out = Vec::new();
    for mut g in groups_in_order(&live, &mut uf) {
        if g.len() < 2 {
            continue;
        }
        g.sort_by_key_dyn(canon_rank);
        let canon = s(&g[0], "rec_id").unwrap_or("").to_string();
        for r in &g[1..] {
            let mut set = Map::new();
            set.insert(
                "flags".into(),
                set_flag(&flags_of(s(r, "flags")), &["duplicate"], &[]),
            );
            out.push((
                s(r, "rec_id").unwrap_or("").to_string(),
                Change {
                    set,
                    evidence: format!("restates {canon} in the same document"),
                    hide: Some("duplicate"),
                    canonical: Some(canon.clone()),
                },
            ));
        }
    }
    out
}

/// `rule_duplicate_cross(all_rows, addressee)`: the same item repeated in a later document; the newest copy is canonical.
#[must_use]
pub fn rule_duplicate_cross(all_rows: &[Row], addressee: Option<AddresseeOf<'_>>) -> Changes {
    rule_duplicate_cross_with(all_rows, addressee, None)
}

/// A9F-4: are two rows of two documents two events, one of each document, although they read the same? (Events reported by a
/// broadcast line of each document, a status or notice line repeated verbatim in many documents of different threads:
/// [`crate::template::template_lines`].)
pub type Apart<'a> = &'a dyn Fn(&Row, &Row) -> bool;

/// [`rule_duplicate_cross`] with A9F-4 (a9-fix): two rows that `apart` separates (events reported by a broadcast line, such as a
/// bot's status line or an SLA notice, on two documents of different threads) are two events, one of each document, and are
/// never merged: each document is its own subject (`[bot] Pausing after 3 failed attempts` on ticket A and on ticket B).
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn rule_duplicate_cross_with(
    all_rows: &[Row],
    addressee: Option<AddresseeOf<'_>>,
    apart: Option<Apart<'_>>,
) -> Changes {
    let adr = |r: &Row| addressee.and_then(|f| f(r));
    let apart = |a: &Row, b: &Row| apart.is_some_and(|f| f(a, b));
    let live: Vec<&Row> = all_rows
        .iter()
        .filter(|r| hidden_reason(s(r, "flags")).is_none())
        .collect();
    let id = |r: &Row| s(r, "rec_id").unwrap_or("").to_string();
    let mut by_q: Vec<(String, Vec<&Row>)> = Vec::new();
    let mut qi: HashMap<String, usize> = HashMap::new();
    for r in &live {
        let k = loose_key(s(r, "quote").unwrap_or(""), false);
        if k.chars().count() >= 30 {
            let i = *qi.entry(k.clone()).or_insert_with(|| {
                by_q.push((k, Vec::new()));
                by_q.len() - 1
            });
            by_q[i].1.push(r);
        }
    }
    let words: HashMap<String, BTreeSet<String>> = live
        .iter()
        .map(|r| (id(r), content_words(s(r, "text"))))
        .collect();
    let mut index: HashMap<&str, BTreeSet<String>> = HashMap::new();
    for r in &live {
        for w in &words[&id(r)] {
            index.entry(w.as_str()).or_default().insert(id(r));
        }
    }
    let by_id: HashMap<String, &Row> = live.iter().map(|r| (id(r), *r)).collect();
    let mut uf = Uf(HashMap::new());
    for (_, g) in &by_q {
        let docs: BTreeSet<&str> = g.iter().map(|x| s(x, "source_doc").unwrap_or("")).collect();
        if docs.len() > 1 {
            for x in &g[1..] {
                if !siblings(x, g[0], true) && adr(x) == adr(g[0]) && !apart(x, g[0]) {
                    uf.union_into(&id(x), &id(g[0]));
                }
            }
        }
    }
    for r in &live {
        let w = &words[&id(r)];
        if w.len() < 5 {
            continue;
        }
        let mut cands: BTreeMap<&String, usize> = BTreeMap::new();
        for t in w {
            if let Some(post) = index.get(t.as_str())
                && post.len() <= 50
            {
                for c in post {
                    *cands.entry(c).or_default() += 1;
                }
            }
        }
        for (cid, n) in cands {
            #[allow(clippy::cast_precision_loss)]
            if *cid == id(r) || (n as f64) < w.len() as f64 * DUP_CROSS_DOC {
                continue;
            }
            let o = by_id[cid];
            if s(o, "source_doc") == s(r, "source_doc") {
                continue;
            }
            if let (Some(a), Some(b)) = (st(r, "due"), st(o, "due"))
                && a != b
            {
                continue;
            }
            if siblings(r, o, true) {
                continue;
            }
            if *w == words[cid] && adr(r) == adr(o) && !apart(r, o) {
                uf.union_into(&id(r), cid);
            }
        }
    }
    let mut out = Vec::new();
    for mut g in groups_in_order(&live, &mut uf)
        .into_iter()
        .flat_map(|g| part_apart(g, &apart))
    {
        let docs: BTreeSet<String> = g
            .iter()
            .map(|x| s(x, "source_doc").unwrap_or("").to_string())
            .collect();
        if docs.len() < 2 {
            continue;
        }
        g.sort_by_dyn(|a, b| {
            (s(b, "observed_at").unwrap_or(""), s(b, "rec_id").unwrap_or(""))
                .cmp(&(s(a, "observed_at").unwrap_or(""), s(a, "rec_id").unwrap_or("")))
        });
        let canon = g[0].clone();
        let cid = id(&canon);
        for r in &g[1..] {
            let mut set = Map::new();
            set.insert(
                "flags".into(),
                set_flag(&flags_of(s(r, "flags")), &["duplicate"], &[]),
            );
            let ev = format!(
                "the same item again in {} ({})",
                doc_key(s(&canon, "source_doc").unwrap_or("")),
                s(&canon, "observed_at")
                    .unwrap_or("")
                    .chars()
                    .take(10)
                    .collect::<String>()
            );
            out.push((
                id(r),
                Change {
                    set,
                    evidence: ev,
                    hide: Some("duplicate"),
                    canonical: Some(cid.clone()),
                },
            ));
        }
    }
    out
}
