//! The entity page (`entities.get`) and entity search (`entities.search`): `tks/entity_view.py` (EV-2..EV-12).

use crate::mention::{MentionForms, Mentions, build as mentions_build, co_mentions, type_of};
use crate::util::{Obj, js, s, t, truthy};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use tks_candidates::make_form;
use tks_core::CollectBTree;
use tks_core::SortDyn;
use tks_core::{Error, ErrorCode};
use tks_engine::ask::Scope;
use tks_engine::ctable::{Col, Commitments};
use tks_engine::quotes::{compact_tree, quote_truncated};
use tks_engine::read::{Retriever, fact_row};
use tks_engine::retrieve::{
    SlotQuery, entity_docs, resolve_subject, slot_values_any, slot_view, staged_slot_rows,
};
use tks_owner_rule::surface::{composite_parts, same_surface, tokens as sm_tokens};
use tks_search::doccat::{doc_key, row_doc};
use tks_search::tokens::stems;
use tks_store::Row;
use tks_textnorm::casefold;

type R<T> = Result<T, Error>;

pub const LIMITS: [(&str, i64); 8] = [
    ("relations", 10),
    ("actions", 10),
    ("stale", 2),
    ("decisions", 4),
    ("risks", 4),
    ("timeline", 6),
    ("documents", 8),
    ("related", 8),
];
/// rows-a4: the availability rows a person's page shows (newest first).
pub const AVAILABILITY_ROWS: usize = 4;
pub const RECORD_MARKS: [&str; 3] = ["stale", "duplicate", "superseded_duplicate"];
pub const GIST_PER_DOC: usize = 2;
pub const DEFAULT_GIST: usize = 1;
pub const PAGE_BYTES: usize = 18_000;
pub const FRESH_OVERDUE_DAYS: i64 = 14;
pub const FRESH_UNDATED_DAYS: i64 = 30;
pub const FRESH_NEW_DAYS: i64 = 7;
pub const AUTO_ONE_DOC_WEIGHT: f64 = 0.3;
pub const BOILERPLATE_SHARE: f64 = 1.0 / 3.0;
pub const BOILERPLATE_MIN_DOCS: usize = 20;
pub const OPEN: [&str; 4] = ["open", "planned", "blocked", "hedged"];
pub const ROLE_ORDER: [&str; 7] = [
    "owner",
    "addressee",
    "subject",
    "project",
    "stated_by",
    "fact",
    "mention",
];
pub const RELATED_POOL: usize = 40;
pub const VARIANT_MIN_DOCS: usize = 3;
pub const VARIANT_DOMINANCE: f64 = 2.0;
pub const RELATIONS: [(&str, bool, &str); 16] = [
    ("owns", false, "owns"),
    ("owns", true, "owned_by"),
    ("uses", false, "uses"),
    ("uses", true, "used_by"),
    ("member_of", false, "member_of"),
    ("member_of", true, "members"),
    ("reports_to", false, "reports_to"),
    ("reports_to", true, "reports"),
    ("replaces", false, "replaces"),
    ("replaces", true, "replaced_by"),
    ("part_of", false, "part_of"),
    ("part_of", true, "has_part"),
    ("depends_on", false, "depends_on"),
    ("depends_on", true, "needed_by"),
    ("related_to", false, "related_to"),
    ("related_to", true, "related_to"),
];
pub const GIST_KEYS: [&str; 15] = [
    "rec_id",
    "kind",
    "status",
    "text",
    "due",
    "owner",
    "roles",
    "quote",
    "fact_id",
    "relation",
    "predicate",
    "value",
    "other",
    "role",
    "confirmed",
];

fn role_weight(r: &str) -> f64 {
    match r {
        "owner" | "addressee" | "fact" => 3.0,
        "subject" | "stated_by" => 2.0,
        "project" => 1.5,
        "mention" => 1.0,
        _ => 0.0,
    }
}

/// `KIND_RANK`.
#[must_use]
pub fn kind_rank(k: &str) -> i64 {
    match k {
        "decision" => 6,
        "milestone" => 5,
        "action" => 4,
        "blocker" | "risk" => 3,
        "event" => 2,
        _ => 0,
    }
}

fn type_weight_of(t: Option<&str>) -> f64 {
    match t {
        Some("Person" | "Team" | "Service") => 1.0,
        Some("Project") => 0.8,
        _ => 0.6,
    }
}

/// `round(x, n)` of Python (the decimal of the exact binary value, ties to even).
#[must_use]
pub fn round_n(x: f64, n: usize) -> f64 {
    format!("{x:.n$}").parse().unwrap_or(x)
}

/// `_neg(s)`: a key that sorts the strings in reverse code point order position by position (a prefix still sorts first).
#[must_use]
pub fn neg(x: &str) -> Vec<u32> {
    x.chars().map(|c| 0x0010_FFFF - c as u32).collect()
}

fn gs<'a>(m: &'a Obj, k: &str) -> Option<&'a str> {
    m.get(k).and_then(Value::as_str)
}

fn gt<'a>(m: &'a Obj, k: &str) -> Option<&'a str> {
    gs(m, k).filter(|x| !x.is_empty())
}

/// Not found: the reference's `NotFound` with its details.
#[must_use]
pub fn not_found(text: &str, details: Value) -> Error {
    let mut e = Error::new(
        ErrorCode::NotFound,
        format!("no single entity for {}", tks_core::pyval::py_repr_str(text)),
    );
    e.details = Some(details);
    e
}

// ---------------------------------------------------------------------------------------------------------------------------
// rows
// ---------------------------------------------------------------------------------------------------------------------------

/// `_crow(rt, r, roles)`: a compact commitment row of the page (`infos`: the catalogue fields of the page's documents, read once
/// per document).
fn crow(rt: &Retriever<'_>, r: &Row, roles: &[&'static str], infos: &mut HashMap<String, Obj>) -> Obj {
    let key = row_doc(s(r, "doc_id"), s(r, "source_doc"));
    let info = infos
        .entry(key.clone())
        .or_insert_with(|| rt.catalog.info(Some(&key)));
    let g = |k: &str| r.get(k).cloned().unwrap_or(Value::Null);
    let mut out = Obj::new();
    out.insert("rec_id".into(), g("rec_id"));
    out.insert("kind".into(), g("kind"));
    out.insert("status".into(), g("status"));
    out.insert("text".into(), g("text"));
    out.insert("due".into(), g("due"));
    out.insert("due_raw".into(), g("due_raw"));
    if t(r, "due_end").is_some() {
        out.insert("due_end".into(), g("due_end"));
    }
    out.insert(
        "owner".into(),
        js(t(r, "owner_entity_id").or_else(|| s(r, "owner_surface"))),
    );
    out.insert(
        "owner_confirmed".into(),
        if t(r, "owner_surface").is_none() {
            Value::Null
        } else {
            json!(t(r, "owner_entity_id").is_some())
        },
    );
    out.insert("doc_id".into(), json!(key));
    out.insert(
        "doc_date".into(),
        info.get("doc_date").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "doc_title".into(),
        info.get("doc_title").cloned().unwrap_or(Value::Null),
    );
    out.insert("observed_at".into(), g("observed_at"));
    out.insert("roles".into(), json!(roles));
    out.insert("quote".into(), g("quote"));
    out.insert("quote_truncated".into(), json!(quote_truncated(s(r, "quote"))));
    if t(r, "stated_by").is_some() {
        out.insert("stated_by".into(), g("stated_by"));
    }
    let marks: BTreeSet<&str> = s(r, "flags")
        .unwrap_or("")
        .split(',')
        .filter(|m| RECORD_MARKS.contains(m))
        .collect();
    if !marks.is_empty() {
        out.insert("marks".into(), json!(marks));
    }
    if rt.addressees().active()
        && let Some(a) = rt.addressees().of(r)
    {
        out.insert("addressee".into(), json!(a));
    }
    out
}

/// `_vrow(v, label)`: a value entry reduced to what the page shows.
fn vrow(v: &Obj, label: Option<&str>) -> Obj {
    let g = |k: &str| v.get(k).cloned().unwrap_or(Value::Null);
    let mut out = Obj::new();
    out.insert("value".into(), g("value"));
    out.insert("role".into(), g("role"));
    out.insert("confirmed".into(), json!(v.get("confirmed").is_some_and(truthy)));
    out.insert("valid_from".into(), g("valid_from"));
    out.insert("doc_id".into(), json!(doc_key(gs(v, "source_doc"))));
    out.insert("doc_date".into(), g("doc_date"));
    out.insert("doc_title".into(), g("doc_title"));
    out.insert("fact_id".into(), g("fact_id"));
    out.insert("mode".into(), g("mode"));
    out.insert("quote".into(), g("quote"));
    out.insert(
        "quote_truncated".into(),
        json!(v.get("quote_truncated").is_some_and(truthy)),
    );
    if let Some(l) = label.filter(|l| !l.is_empty()) {
        out.insert("relation".into(), json!(l));
    }
    if v.get("qualifiers").is_some_and(truthy) {
        out.insert("qualifiers".into(), g("qualifiers"));
    }
    if v.get("flags").is_some_and(truthy) {
        out.insert("flags".into(), g("flags"));
    }
    out
}

fn shift(day: &str, days: i64) -> String {
    crate::util::iso_day(day).map_or_else(String::new, |d| {
        (d + chrono::Duration::days(days)).format("%Y-%m-%d").to_string()
    })
}

fn first10(x: Option<&str>) -> String {
    x.unwrap_or("").chars().take(10).collect()
}

/// `action_tier(x, ref)` (EV-9): 0 overdue, 1 due soon / recent, 2 later, 3 possibly stale.
#[must_use]
pub fn action_tier(x: &Obj, reference: Option<&str>) -> i64 {
    let marks: BTreeSet<&str> = x
        .get("marks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if marks.contains("stale") {
        return 3;
    }
    let Some(rf) = reference.filter(|r| !r.is_empty()) else {
        return 1;
    };
    let seen = first10(gt(x, "observed_at").or_else(|| gt(x, "doc_date")));
    let seen_recently = seen >= shift(rf, -FRESH_NEW_DAYS);
    if let Some(due) = gt(x, "due_end").or_else(|| gt(x, "due")) {
        if due < shift(rf, -FRESH_OVERDUE_DAYS).as_str() {
            return 3;
        }
        if due < rf {
            return 0;
        }
        if due <= shift(rf, 14).as_str() || seen_recently {
            return 1;
        }
        return 2;
    }
    if seen.is_empty() || seen < shift(rf, -FRESH_UNDATED_DAYS) {
        return 3;
    }
    if seen >= shift(rf, -14) { 1 } else { 2 }
}

type DueKey = (bool, String, Vec<u32>, String);

fn due_key(x: &Obj) -> DueKey {
    let due = x.get("due").filter(|v| !v.is_null());
    (
        due.is_none(),
        due.and_then(Value::as_str).unwrap_or("").to_string(),
        neg(gt(x, "observed_at").unwrap_or("")),
        gs(x, "rec_id").unwrap_or("").to_string(),
    )
}

fn newest_key(x: &Obj) -> (Vec<u32>, String) {
    (
        neg(gt(x, "doc_date").or_else(|| gt(x, "observed_at")).unwrap_or("")),
        gs(x, "rec_id").unwrap_or("").to_string(),
    )
}

/// `reference_date(rt, as_of, mentions)`: the day an entity page counts overdue and stale from.
fn reference_date(rt: &Retriever<'_>, as_of: Option<&str>, midx: Option<&Mentions>) -> Option<String> {
    if let Some(a) = as_of.filter(|a| !a.is_empty()) {
        return Some(first10(Some(a)));
    }
    if let Some(n) = midx.and_then(|m| m.newest.as_deref()).filter(|n| !n.is_empty()) {
        return Some(first10(Some(n)));
    }
    let got = rt.memo("_ev_newest", || -> Option<String> {
        if rt.store.has_table("commitments").ok()? {
            let r = rt
                .store
                .query("SELECT MAX(observed_at) AS d FROM commitments ORDER BY 1", &[])
                .ok()?;
            Some(first10(r.first().and_then(|x| s(x, "d"))))
        } else {
            Some(String::new())
        }
    });
    got.as_ref().clone().filter(|x| !x.is_empty())
}

// ---------------------------------------------------------------------------------------------------------------------------
// weights
// ---------------------------------------------------------------------------------------------------------------------------

fn auto_created(rt: &Retriever<'_>) -> Rc<BTreeSet<String>> {
    rt.memo("_ev_auto_created", || {
        let mut got = BTreeSet::new();
        if rt.store.has_table("auto_decisions").unwrap_or(false) {
            for r in rt
                .store
                .query(
                    "SELECT entity_id FROM auto_decisions WHERE action='new_entity' AND state IN ('auto','auto_contradicted') ORDER BY decision_id",
                    &[],
                )
                .unwrap_or_default()
            {
                if let Some(e) = t(&r, "entity_id") {
                    got.insert(e.to_string());
                }
            }
        }
        got
    })
}

fn row_docs_by_entity(rt: &Retriever<'_>) -> Rc<HashMap<String, BTreeSet<String>>> {
    // a whole-store scan: kept on disk for the next process while the database is unchanged (`read::persisted`)
    rt.memo("_ev_row_docs", || {
        tks_engine::read::persisted(
            rt.store,
            "entity_row_docs",
            || Ok(row_docs_scan(rt)),
            |m, w| {
                let mut keys: Vec<&String> = m.keys().collect();
                keys.sort_dyn();
                w.usize(keys.len());
                for k in keys {
                    w.str(k);
                    w.strs(&m[k].iter().collect::<Vec<_>>());
                }
            },
            |r| {
                let n = r.usize()?;
                let mut m = HashMap::with_capacity(n.min(1 << 20));
                for _ in 0..n {
                    let k = r.str()?;
                    m.insert(k, r.strs()?.into_iter().collect());
                }
                Some(m)
            },
        )
        .unwrap_or_else(|_| row_docs_scan(rt))
    })
}

fn row_docs_scan(rt: &Retriever<'_>) -> HashMap<String, BTreeSet<String>> {
    {
        let st = rt.store;
        let mut got: HashMap<String, BTreeSet<String>> = HashMap::new();
        let mut sqls = vec![
            "SELECT subject AS a, object_entity_id AS b, doc_id, source_doc FROM facts ORDER BY fact_id",
        ];
        if st.has_table("staged_facts").unwrap_or(false) {
            sqls.push("SELECT subject_entity_id AS a, object_entity_id AS b, doc_id, source_doc FROM staged_facts ORDER BY fact_id");
        }
        for sql in sqls {
            for r in st.query(sql, &[]).unwrap_or_default() {
                let d = row_doc(s(&r, "doc_id"), s(&r, "source_doc"));
                for e in [t(&r, "a"), t(&r, "b")].into_iter().flatten() {
                    got.entry(e.to_string()).or_default().insert(d.clone());
                }
            }
        }
        // the commitments from the rows the retriever already read (`doc_id` is NULL there)
        if let Ok(ct) = rt.commitments() {
            for i in 0..ct.len() {
                let d = row_doc(None, ct.s(i, Col::SourceDoc));
                for e in [ct.t(i, Col::OwnerEntityId), ct.t(i, Col::SubjectEntityId)]
                    .into_iter()
                    .flatten()
                {
                    got.entry(e.to_string()).or_default().insert(d.clone());
                }
            }
        }
        got
    }
}

/// `_entity_doc_count`: documents that name the entity or hold a row touching it, the larger.
#[must_use]
pub fn entity_doc_count(rt: &Retriever<'_>, eid: &str, midx: Option<&Mentions>) -> usize {
    let named = midx.map_or(0, |m| m.doc_count(eid));
    named.max(row_docs_by_entity(rt).get(eid).map_or(0, BTreeSet::len))
}

/// `type_weight(rt, eid, docs)` (EV-9).
#[must_use]
pub fn type_weight(rt: &Retriever<'_>, eid: &str, docs: usize) -> f64 {
    let mut w = type_weight_of(type_of(rt, eid).as_deref());
    if docs <= 1 && auto_created(rt).contains(eid) {
        w *= AUTO_ONE_DOC_WEIGHT;
    }
    w
}

fn weight(rt: &Retriever<'_>, eid: &str, midx: Option<&Mentions>) -> f64 {
    let n = entity_doc_count(rt, eid, midx);
    #[allow(clippy::cast_precision_loss)]
    let ln = (n.max(1) as f64).ln();
    (1.0 + ln) * type_weight(rt, eid, n)
}

// ---------------------------------------------------------------------------------------------------------------------------
// sections
// ---------------------------------------------------------------------------------------------------------------------------

fn staged_rows(rt: &Retriever<'_>, eid: &str, mf: &MentionForms, predicate: &str, side: &str) -> R<Vec<Obj>> {
    let mut out = Vec::new();
    if !rt.store.has_table("staged_facts")? {
        return Ok(out);
    }
    // the open rows of the predicate, read once per database state (both sides of a relation read them)
    let rows = rt.memo(&format!("_ev_staged_open:{predicate}"), || {
        rt.store
            .query(
                "SELECT * FROM staged_facts WHERE status='open' AND predicate=? ORDER BY fact_id",
                &[json!(predicate)],
            )
            .map(Rc::new)
    });
    for r in (*rows).clone()?.iter() {
        let fid = s(r, "fact_id").unwrap_or("").to_string();
        if rt.dismissed.contains(s(r, "claim_key").unwrap_or("")) || rt.hidden_row("staged", r, &fid) {
            continue;
        }
        let (e, surf) = if side == "subject" {
            let e = t(r, "subject_entity_id");
            (
                e,
                t(r, "subject_surface").or_else(|| if e.is_some() { None } else { s(r, "subject") }),
            )
        } else {
            (t(r, "object_entity_id"), t(r, "object_surface"))
        };
        if e == Some(eid) || (e.is_none() && mf.names(surf)) {
            let mut row = fact_row(rt, r, false)?;
            row.insert("_doc".into(), json!(row_doc(s(r, "doc_id"), s(r, "source_doc"))));
            out.push(row);
        }
    }
    Ok(out)
}

fn scope<'a>(rt: &'a Retriever<'_>) -> Scope<'a> {
    Scope {
        store: rt.store,
        docs: None,
        ids: None,
    }
}

/// One row per edge `(relation, other)` of rows sorted confirmed first, then by role (a confirmed edge's copies by role, as before).
/// ES-2: a staged (`?`) row is dropped when a confirmed row of the same edge that is not superseded or retracted is listed.
pub(crate) fn one_per_edge(rows: Vec<Obj>) -> Vec<Obj> {
    let mut seen: BTreeSet<(String, String, bool)> = BTreeSet::new();
    let mut live: BTreeSet<(String, String)> = BTreeSet::new();
    let mut uniq: Vec<Obj> = Vec::new();
    for r in rows {
        let e = (
            gs(&r, "relation").unwrap_or("").to_string(),
            casefold(gt(&r, "other").unwrap_or("")),
        );
        let conf = r["confirmed"].as_bool().unwrap_or(false);
        if !conf && live.contains(&e) {
            continue;
        }
        if seen.insert((e.0.clone(), e.1.clone(), conf)) {
            if conf && !matches!(gs(&r, "role"), Some("superseded" | "retraction")) {
                live.insert(e);
            }
            uniq.push(r);
        }
    }
    uniq
}

fn relations(
    rt: &Retriever<'_>,
    eid: &str,
    mf: &MentionForms,
    as_of: Option<&str>,
    unconf: bool,
    midx: Option<&Mentions>,
) -> R<Vec<Obj>> {
    let mut out: Vec<Obj> = Vec::new();
    for (pred, via_object, label) in RELATIONS {
        let un = if unconf {
            staged_rows(rt, eid, mf, pred, if via_object { "object" } else { "subject" })?
        } else {
            Vec::new()
        };
        let q = SlotQuery {
            subject: eid,
            pred,
            via_object,
            as_of,
            limit: 200,
        };
        for v in slot_values_any(rt, scope(rt), &q, &un)? {
            let mut row = vrow(&v, Some(label));
            row.insert("predicate".into(), json!(pred));
            let who = v.get("who").cloned().unwrap_or(Value::Null);
            row.insert("other".into(), who.clone());
            row.insert(
                "other_name".into(),
                if truthy(&who) {
                    who.as_str()
                        .and_then(|w| rt.names.get(w))
                        .map_or(Value::Null, |n| json!(n))
                } else {
                    Value::Null
                },
            );
            if row.get("value") == Some(&who) {
                row.shift_remove("value");
            }
            out.push(row);
        }
    }
    let rank = |r: &str| match r {
        "current" => 0,
        "contested" => 1,
        "unconfirmed" => 2,
        "superseded" => 3,
        "evidence" => 4,
        "retraction" => 5,
        _ => 9,
    };
    out.sort_by_cached_key_dyn(|x| {
        (
            !x["confirmed"].as_bool().unwrap_or(false),
            rank(gs(x, "role").unwrap_or("")),
            neg(gt(x, "valid_from").unwrap_or("")),
            gs(x, "fact_id").unwrap_or("").to_string(),
        )
    });
    let mut uniq = one_per_edge(out);
    for r in &mut uniq {
        let other = gs(r, "other").map(str::to_string);
        let mut w = match other.as_deref() {
            Some(o) if rt.idx.position(o).is_some() => weight(rt, o, midx),
            _ => 0.5,
        };
        let conf = r["confirmed"].as_bool().unwrap_or(false);
        w *= (if conf { 1.0 } else { 0.8 })
            * (if matches!(gs(r, "role"), Some("superseded" | "evidence" | "retraction")) {
                0.5
            } else {
                1.0
            });
        r.insert("weight".into(), json!(round_n(w, 3)));
    }
    let mut idx: Vec<(usize, Obj)> = uniq.into_iter().enumerate().collect();
    idx.sort_by_dyn(|a, b| {
        b.1["weight"]
            .as_f64()
            .unwrap_or(0.0)
            .total_cmp(&a.1["weight"].as_f64().unwrap_or(0.0))
            .then(a.0.cmp(&b.0))
    });
    Ok(idx.into_iter().map(|(_, r)| r).collect())
}

/// ES-3 (critic3 C3-15): a slot's current value held by a forward decision while later values of the slot are superseded (they
/// repeat it, or are a plan value's plain mentions after it) says so: `label` `current: decision` on it and `after the decision` on
/// each superseded value dated after it. Nothing else is labelled; `role` is unchanged.
pub(crate) fn decision_labels(rows: &mut [Obj]) {
    let Some(cur) = rows
        .iter()
        .find(|r| gs(r, "role") == Some("current") && gs(r, "mode") == Some("FORWARD_DECISION"))
        .map(|r| gt(r, "valid_from").unwrap_or("").to_string())
    else {
        return;
    };
    let mut any = false;
    for r in rows.iter_mut() {
        if gs(r, "role") == Some("superseded") && gt(r, "valid_from").unwrap_or("") > cur.as_str() {
            r.insert("label".into(), json!("after the decision"));
            any = true;
        }
    }
    if any {
        for r in rows.iter_mut() {
            if gs(r, "role") == Some("current") {
                r.insert("label".into(), json!("current: decision"));
            }
        }
    }
}

fn timeline_values(rt: &Retriever<'_>, eid: &str, as_of: Option<&str>, unconf: bool) -> R<Vec<Obj>> {
    let mut out = Vec::new();
    for pred in ["target_date", "status"] {
        let un = if unconf {
            staged_slot_rows(rt, Some(eid), None, pred, as_of, None)?
        } else {
            Vec::new()
        };
        let view = slot_view(rt, scope(rt), eid, pred, as_of, &un)?;
        let mut rows: Vec<Obj> = Vec::new();
        for v in view.get("values").and_then(Value::as_array).into_iter().flatten() {
            let Some(v) = v.as_object() else { continue };
            let mut row = vrow(v, None);
            row.insert("predicate".into(), json!(pred));
            rows.push(row);
        }
        decision_labels(&mut rows);
        out.extend(rows);
    }
    out.sort_by_cached_key_dyn(|x| {
        (
            neg(gt(x, "valid_from").or_else(|| gt(x, "doc_date")).unwrap_or("")),
            gs(x, "predicate").unwrap_or("").to_string(),
            gs(x, "fact_id").unwrap_or("").to_string(),
        )
    });
    Ok(out)
}

/// `(every commitment row, the positions of the visible ones, the addressee of each visible one)`.
type CommitmentBase = (Rc<Commitments>, Rc<Vec<usize>>, Rc<Vec<Option<String>>>);

/// `_commitment_base`: `[(row, addressee)]` of the visible commitment records, kept per database state.
/// Every commitment row (the typed read model), the positions of the visible ones (in `rec_id` order) and, when asked, each visible
/// one's addressee (`None` otherwise).
fn commitment_base(rt: &Retriever<'_>, with_addressees: bool) -> CommitmentBase {
    let all = rt
        .commitments()
        .unwrap_or_else(|_| Rc::new(Commitments::from_rows(&[])));
    let vis = rt.memo("_ev_commitment_visible", || -> Vec<usize> {
        (0..all.len())
            .filter(|i| !rt.hidden_commitment(&all, *i))
            .collect()
    });
    if !with_addressees || !rt.addressees().active() {
        let none = rt.memo("_ev_commitments_plain", || vec![None; vis.len()]);
        return (all, vis, none);
    }
    let adr = rt.memo("_ev_commitments", || {
        vis.iter().map(|i| rt.addressees().of(all.row(*i))).collect()
    });
    (all, vis, adr)
}

/// The visible commitment records that link the entity, with their roles: `(position in the commitment table, roles)`.
fn link_commitments(
    rt: &Retriever<'_>,
    eid: &str,
    mf: &MentionForms,
    as_of: Option<&str>,
) -> (Rc<Commitments>, Vec<(usize, Vec<&'static str>)>) {
    let owner = if rt.addressees().active() {
        rt.addressees().owner_id().map(str::to_string)
    } else {
        None
    };
    let (ct, vis, adrs) = commitment_base(rt, owner.as_deref() == Some(eid));
    let mut out = Vec::new();
    // `composite_parts(surface) is not None` per distinct owner surface (the rows repeat a few hundred surfaces)
    let mut composite: HashMap<&str, bool> = HashMap::new();
    for (&i, adr) in vis.iter().zip(adrs.iter()) {
        if as_of.is_some_and(|a| first10(ct.s(i, Col::ObservedAt)).as_str() > a) {
            continue;
        }
        let mut roles: Vec<&'static str> = Vec::new();
        let (oe, osurf) = (ct.t(i, Col::OwnerEntityId), ct.t(i, Col::OwnerSurface));
        if oe == Some(eid)
            || (oe.is_none() && osurf.is_some() && mf.names_any(osurf))
            || (oe.is_some()
                && oe != Some(eid)
                && osurf.is_some_and(|o| {
                    *composite
                        .entry(o)
                        .or_insert_with(|| composite_parts(o, None).is_some())
                })
                && mf.names_any(osurf))
        {
            roles.push("owner");
        }
        if adr.is_some() && !roles.contains(&"owner") && adr.as_deref() == Some(eid) {
            roles.push("addressee");
        }
        let (se, ssurf) = (ct.t(i, Col::SubjectEntityId), ct.t(i, Col::SubjectSurface));
        if se == Some(eid) || (se.is_none() && ssurf.is_some() && mf.names(ssurf)) {
            roles.push("subject");
        } else if ct.s(i, Col::ProjectEntityId) == Some(eid) {
            roles.push("project");
        }
        if ct.t(i, Col::StatedBy).is_some() && mf.names(ct.s(i, Col::StatedBy)) {
            roles.push("stated_by");
        }
        let mentioned = || mf.mentioned(&[ct.s(i, Col::Text), ct.s(i, Col::Quote)]);
        if roles.is_empty() {
            if mentioned() {
                roles.push("mention");
            }
        } else if !roles.contains(&"mention") && mentioned() {
            roles.push("mention");
        }
        if !roles.is_empty() {
            out.push((i, roles));
        }
    }
    (ct, out)
}

fn fact_docs(rt: &Retriever<'_>, eid: &str) -> R<Vec<(String, usize)>> {
    let mut got: Vec<(String, usize)> = Vec::new();
    let mut bump = |d: String| match got.iter_mut().find(|(k, _)| *k == d) {
        Some(x) => x.1 += 1,
        None => got.push((d, 1)),
    };
    for r in rt.store.query(
        "SELECT * FROM facts WHERE subject=? OR object_entity_id=? ORDER BY fact_id",
        &[json!(eid), json!(eid)],
    )? {
        if !rt.dismissed.contains(s(&r, "claim_key").unwrap_or("")) {
            bump(row_doc(s(&r, "doc_id"), s(&r, "source_doc")));
        }
    }
    if rt.store.has_table("staged_facts")? {
        for r in rt.store.query(
            "SELECT * FROM staged_facts WHERE status='open' AND (subject_entity_id=? OR object_entity_id=?) ORDER BY fact_id",
            &[json!(eid), json!(eid)],
        )? {
            if !rt.dismissed.contains(s(&r, "claim_key").unwrap_or("")) {
                bump(row_doc(s(&r, "doc_id"), s(&r, "source_doc")));
            }
        }
    }
    Ok(got)
}

fn doc_sizes(rt: &Retriever<'_>) -> Rc<HashMap<String, i64>> {
    rt.memo("_doc_sizes", || {
        rt.catalog
            .keys()
            .into_iter()
            .map(|k| {
                let c = rt.catalog.row_counts(&k);
                (k, c[0] + c[1] + c[2])
            })
            .collect()
    })
}

fn has_digit(x: &str) -> bool {
    x.chars().any(|c| {
        unicode_general_category::get_general_category(c)
            == unicode_general_category::GeneralCategory::DecimalNumber
    })
}

fn salience(row: &Obj, title_stems: &BTreeSet<String>, owner_id: Option<&str>) -> f64 {
    let txt = gs(row, "text").unwrap_or("");
    let st: BTreeSet<String> = stems(txt).into_iter().collect();
    #[allow(clippy::cast_precision_loss)]
    let overlap = if title_stems.is_empty() {
        0.0
    } else {
        st.intersection(title_stems).count() as f64 / title_stems.len().max(1) as f64
    };
    #[allow(clippy::cast_precision_loss)]
    let kr = kind_rank(gs(row, "kind").unwrap_or("")) as f64 / 12.0;
    overlap
        + if has_digit(txt) { 0.3 } else { 0.0 }
        + kr
        + if owner_id.is_some_and(|o| gs(row, "owner") == Some(o) || gs(row, "addressee") == Some(o)) {
            0.4
        } else {
            0.0
        }
}

fn gist(
    rows: &[&Obj],
    title: Option<&str>,
    owner_id: Option<&str>,
    shown: &BTreeSet<String>,
    n: usize,
) -> Vec<Obj> {
    let ts: BTreeSet<String> = stems(title.unwrap_or("")).into_iter().collect();
    let mut keyed: Vec<(bool, f64, f64, i64, String, &Obj)> = rows
        .iter()
        .map(|&x| {
            let best = x["roles"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(role_weight)
                .fold(0.0_f64, f64::max);
            let rid = gs(x, "rec_id").unwrap_or("").to_string();
            #[allow(clippy::cast_possible_wrap)]
            let len = gs(x, "text").map_or(0, |t| t.chars().count()) as i64;
            (
                shown.contains(&rid),
                -best,
                -round_n(salience(x, &ts, owner_id), 6),
                -len,
                rid,
                x,
            )
        })
        .collect();
    keyed.sort_by_dyn(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.total_cmp(&b.1))
            .then(a.2.total_cmp(&b.2))
            .then(a.3.cmp(&b.3))
            .then(a.4.cmp(&b.4))
    });
    let mut out: Vec<Obj> = Vec::new();
    let mut seen: Vec<BTreeSet<String>> = Vec::new();
    for (_, _, _, _, _, x) in keyed {
        let st: BTreeSet<String> = stems(gs(x, "text").unwrap_or("")).into_iter().collect();
        #[allow(clippy::cast_precision_loss)]
        let dup = seen
            .iter()
            .any(|o| st.intersection(o).count() as f64 / st.len().min(o.len()).max(1) as f64 >= 0.6);
        if dup {
            continue;
        }
        out.push(x.clone());
        seen.push(st);
        if out.len() >= n {
            break;
        }
    }
    out
}

fn in_doc(row: &Obj) -> Obj {
    GIST_KEYS
        .iter()
        .filter_map(|k| {
            row.get(*k)
                .filter(|v| !v.is_null())
                .map(|v| ((*k).to_string(), v.clone()))
        })
        .collect()
}

fn decisions_of(rt: &Retriever<'_>, eid: &str) -> R<Vec<Value>> {
    let st = rt.store;
    let mut out: Vec<String> = Vec::new();
    if st.has_table("review_audit")? {
        for r in st.query(
            "SELECT audit_id, answer FROM review_audit WHERE undone_at IS NULL ORDER BY seq",
            &[],
        )? {
            let a = s(&r, "answer").unwrap_or("");
            let first = a
                .split_once(':')
                .map_or(a, |(_, x)| x)
                .split(':')
                .next()
                .unwrap_or("");
            if first == eid || a.ends_with(&format!(":{eid}")) || a.contains(&format!(":{eid}:")) {
                out.push(tks_core::pyval::py_str(&r["audit_id"]));
            }
        }
    }
    if st.has_table("auto_decisions")? {
        for r in st.query(
            "SELECT decision_id FROM auto_decisions WHERE entity_id=? ORDER BY decision_id",
            &[json!(eid)],
        )? {
            out.push(tks_core::pyval::py_str(&r["decision_id"]));
        }
    }
    if st.has_table("entity_audit")? {
        for r in st.query(
            "SELECT audit_id FROM entity_audit WHERE entity_id=? AND action<>'replay_alias_resolved' ORDER BY audit_id",
            &[json!(eid)],
        )? {
            out.push(tks_core::pyval::py_str(&r["audit_id"]));
        }
    }
    let mut seen = BTreeSet::new();
    Ok(out
        .into_iter()
        .filter(|d| seen.insert(d.clone()))
        .take(100)
        .map(Value::String)
        .collect())
}

fn related(rt: &Retriever<'_>, eid: &str, linked: &BTreeSet<String>, midx: Option<&Mentions>) -> Vec<Obj> {
    let Some(idx) = midx else { return Vec::new() };
    let n_docs = idx.n_docs();
    let mut exclude: BTreeSet<String> = linked.clone();
    #[allow(clippy::cast_precision_loss)]
    for (e, n) in idx.entity_counts() {
        if n_docs >= BOILERPLATE_MIN_DOCS && n as f64 > BOILERPLATE_SHARE * n_docs as f64 {
            exclude.insert(e.to_string());
        }
    }
    let mut out: Vec<Obj> = Vec::new();
    for mut r in co_mentions(idx, eid, 0, &exclude, crate::mention::MIN_SHARED_DOCS) {
        let other = gs(&r, "entity_id").unwrap_or("").to_string();
        let Some(pos) = rt.idx.position(&other) else {
            continue;
        };
        let ent = &rt.idx.entities[pos];
        #[allow(clippy::cast_precision_loss)]
        let w = r["docs"].as_f64().unwrap_or(0.0) * type_weight(rt, &other, idx.doc_count(&other));
        let ids: Vec<Value> = r["doc_ids"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .take(2)
            .collect();
        r.insert("doc_ids".into(), Value::Array(ids));
        r.insert("name".into(), json!(ent.name));
        r.insert("type".into(), json!(ent.type_id));
        r.insert("rank".into(), json!(round_n(w, 3)));
        out.push(r);
    }
    out.sort_by_dyn(|a, b| {
        let f = |m: &Obj, k: &str| m[k].as_f64().unwrap_or(0.0);
        f(b, "rank")
            .total_cmp(&f(a, "rank"))
            .then(f(b, "score").total_cmp(&f(a, "score")))
            .then_with(|| gs(a, "entity_id").cmp(&gs(b, "entity_id")))
    });
    out.truncate(RELATED_POOL);
    out
}

/// `_mentions(store, rt)`: the mentions layer, `None` without documents.
fn mentions_of(rt: &Retriever<'_>) -> Option<Rc<Mentions>> {
    rt.catalog.docs_dir()?;
    Some(mentions_build(rt))
}

// ---------------------------------------------------------------------------------------------------------------------------
// transcript variants (EV-11)
// ---------------------------------------------------------------------------------------------------------------------------

fn phon_index(rt: &Retriever<'_>) -> Rc<HashMap<String, Vec<(String, String)>>> {
    rt.memo("_ev_phon", || {
        let mut got: HashMap<String, Vec<(String, String)>> = HashMap::new();
        for eid in rt.registry_forms().keys() {
            for (raw, kind) in rt.registry_forms_of(eid) {
                if kind == "id" {
                    continue;
                }
                let f = make_form(raw);
                if !f.phon.is_empty() && f.compact.chars().count() >= 3 && f.toks.len() <= 3 {
                    got.entry(f.phon.clone())
                        .or_default()
                        .push((eid.clone(), raw.to_string()));
                }
            }
        }
        got
    })
}

/// `transcript_variants(rt, text)`: entities whose name or alias sounds like `text` and are named in enough documents.
#[must_use]
pub fn transcript_variants(rt: &Retriever<'_>, text: &str, midx: Option<&Mentions>) -> Vec<Obj> {
    let f = make_form(text);
    let fc: Vec<char> = f.compact.chars().collect();
    if f.phon.is_empty() || fc.len() < 3 || f.toks.len() > 3 {
        return Vec::new();
    }
    let idx_rc;
    let midx = if let Some(m) = midx {
        Some(m)
    } else {
        idx_rc = mentions_of(rt);
        idx_rc.as_deref()
    };
    let mut best: Vec<Obj> = Vec::new();
    for (eid, raw) in phon_index(rt).get(&f.phon).into_iter().flatten() {
        let g = make_form(raw);
        let gc: Vec<char> = g.compact.chars().collect();
        if gc == fc || gc.first() != fc.first() || gc.len().abs_diff(fc.len()) > 1 {
            continue;
        }
        if tks_candidates::difflib::ratio(&fc, &gc) < 0.5 {
            continue;
        }
        let n = entity_doc_count(rt, eid, midx);
        if n < VARIANT_MIN_DOCS {
            continue;
        }
        if !best.iter().any(|b| gs(b, "entity_id") == Some(eid)) {
            let mut o = Obj::new();
            o.insert("entity_id".into(), json!(eid));
            o.insert("name".into(), rt.names.get(eid).map_or(Value::Null, |n| json!(n)));
            o.insert("form".into(), json!(raw));
            o.insert("docs".into(), json!(n));
            o.insert("how".into(), json!("likely_variant"));
            o.insert(
                "reasons".into(),
                json!([format!(
                    "sounds like '{raw}' (phonetic key '{}'): a transcript variant",
                    f.phon
                )]),
            );
            best.push(o);
        }
    }
    best.sort_by_dyn(|a, b| {
        b["docs"]
            .as_u64()
            .cmp(&a["docs"].as_u64())
            .then_with(|| gs(a, "entity_id").cmp(&gs(b, "entity_id")))
    });
    best
}

/// `resolve_variant(rt, text)` (graph calls, EV-11): the one likely variant the matcher finds, else the one dominant transcript variant.
#[must_use]
pub fn resolve_variant(rt: &Retriever<'_>, text: &str) -> Option<Obj> {
    let lv: Vec<_> = rt
        .resolve(text, true, false)
        .into_iter()
        .filter(|v| v.how == "likely_variant")
        .collect();
    if lv.len() == 1 {
        let v = &lv[0];
        let mut o = Obj::new();
        o.insert("surface".into(), json!(text));
        o.insert("entity_id".into(), json!(v.entity_id));
        o.insert(
            "name".into(),
            rt.names.get(&v.entity_id).map_or(Value::Null, |n| json!(n)),
        );
        o.insert("how".into(), json!("likely_variant"));
        o.insert(
            "reasons".into(),
            json!(v.reasons.iter().take(3).collect::<Vec<_>>()),
        );
        return Some(o);
    }
    let tv = transcript_variants(rt, text, None);
    #[allow(clippy::cast_precision_loss)]
    let dominant = tv.len() == 1
        || (tv.len() > 1
            && tv[0]["docs"].as_f64().unwrap_or(0.0)
                >= VARIANT_DOMINANCE * tv[1]["docs"].as_f64().unwrap_or(0.0));
    if !tv.is_empty() && dominant {
        let c = &tv[0];
        let mut o = Obj::new();
        o.insert("surface".into(), json!(text));
        o.insert("entity_id".into(), c["entity_id"].clone());
        o.insert("name".into(), c["name"].clone());
        o.insert("how".into(), json!("likely_variant"));
        o.insert("reasons".into(), c["reasons"].clone());
        return Some(o);
    }
    None
}

// ---------------------------------------------------------------------------------------------------------------------------
// the entity page
// ---------------------------------------------------------------------------------------------------------------------------

/// `resolve(rt, entity_id, surface)`: the resolved subject, else `NotFound` details.
fn resolve_page(
    rt: &Retriever<'_>,
    entity_id: Option<&str>,
    surface: Option<&str>,
) -> R<Result<tks_engine::retrieve::Subject, Value>> {
    let text = entity_id.filter(|x| !x.is_empty()).or(surface);
    let Some(tx) = text.filter(|x| !tks_dates::items::py::strip(x).is_empty()) else {
        return Ok(Err(
            json!({"surface": text, "candidates": [], "reason": "give entity_id or surface"}),
        ));
    };
    let mut res = resolve_subject(rt, tx)?;
    if let Some(e) = entity_id.filter(|x| !x.is_empty())
        && res.status == "resolved"
        && res.entity_id.as_deref() != Some(e)
        && rt.idx.position(e).is_some()
    {
        res.entity_id = Some(e.to_string());
        res.name = rt.names.get(e).cloned();
        res.how = Some("id".into());
    }
    if res.status != "resolved" {
        return Ok(Err(
            json!({"surface": tx, "status": res.status, "candidates": res.candidates}),
        ));
    }
    Ok(Ok(res))
}

fn limit_map(limits: Option<&Obj>) -> BTreeMap<String, i64> {
    let mut lim: BTreeMap<String, i64> = LIMITS.iter().map(|(k, v)| ((*k).to_string(), *v)).collect_btree();
    for (k, v) in limits.into_iter().flatten() {
        if truthy(v)
            && let Some(n) = v.as_i64()
        {
            lim.insert(k.clone(), n);
        }
    }
    lim
}

fn budget_of(limits: Option<&Obj>) -> Option<usize> {
    match limits.and_then(|l| l.get("bytes")) {
        Some(Value::Number(n)) if !n.is_f64() => n
            .as_u64()
            .filter(|b| *b > 0)
            .and_then(|b| usize::try_from(b).ok()),
        _ => None,
    }
}

/// `_size(obj)`: `len(json.dumps(obj, default=str))`.
fn size(v: &Obj) -> usize {
    tks_core::pyval::py_json_dumps(&Value::Object(v.clone())).len()
}

fn slim(row: &mut Obj) {
    row.retain(|k, v| !(v.is_null() || (k == "quote_truncated" && *v == json!(false))));
}

fn pop_titles(sections: &mut [&mut Vec<Obj>]) -> BTreeMap<String, Value> {
    let mut got: BTreeMap<String, Value> = BTreeMap::new();
    for rows in sections.iter_mut() {
        for r in rows.iter_mut() {
            let tt = r.shift_remove("doc_title");
            if let (Some(tv), Some(d)) = (tt, gt(r, "doc_id").map(str::to_string))
                && truthy(&tv)
            {
                got.entry(d).or_insert(tv);
            }
        }
    }
    got
}

const SECTIONS: [(&str, &str); 7] = [
    ("relations", "relations"),
    ("actions", "actions"),
    ("decision_records", "decisions"),
    ("risks", "risks"),
    ("timeline", "timeline"),
    ("documents", "documents"),
    ("related", "related"),
];
const SHRINK_ORDER: [&str; 7] = [
    "documents",
    "risks",
    "decision_records",
    "timeline",
    "relations",
    "related",
    "actions",
];

fn shrink_floor(k: &str) -> usize {
    match k {
        "documents" | "related" => 5,
        "relations" | "actions" => 6,
        _ => 3,
    }
}

#[allow(clippy::too_many_lines)] // one function in the reference
fn cut_sections(
    out: &mut Obj,
    full: &mut BTreeMap<&'static str, Vec<Obj>>,
    lim: &BTreeMap<String, i64>,
    budget: Option<usize>,
    titles: &BTreeMap<String, Value>,
) {
    let mut caps: BTreeMap<&str, usize> = SECTIONS
        .iter()
        .map(|(k, l)| {
            (
                *k,
                usize::try_from(lim.get(*l).copied().unwrap_or(0)).unwrap_or(0),
            )
        })
        .collect_btree();
    let mut gist_n = if budget == Some(PAGE_BYTES) {
        DEFAULT_GIST
    } else {
        GIST_PER_DOC
    };
    for rows in full.values_mut() {
        for r in rows.iter_mut() {
            slim(r);
        }
    }
    if let Some(Value::Array(rows)) = out
        .get_mut("actions_possibly_stale")
        .and_then(|x| x.get_mut("rows"))
    {
        for r in rows.iter_mut() {
            if let Value::Object(m) = r {
                slim(m);
            }
        }
    }
    let fill = |out: &mut Obj,
                caps: &BTreeMap<&str, usize>,
                gist_n: usize,
                full: &BTreeMap<&'static str, Vec<Obj>>| {
        for (k, _) in SECTIONS {
            let rows = &full[k];
            let seq: Vec<Value> = rows
                .iter()
                .take(caps[k])
                .map(|d| {
                    if k == "documents" {
                        let mut d = d.clone();
                        if let Some(Value::Array(g)) = d.get_mut("gist") {
                            g.truncate(gist_n);
                        }
                        if d.get("gist_facts").is_some_and(truthy)
                            && let Some(Value::Array(g)) = d.get_mut("gist_facts")
                        {
                            g.truncate(gist_n);
                        }
                        Value::Object(d)
                    } else {
                        Value::Object(d.clone())
                    }
                })
                .collect();
            out.insert(k.into(), Value::Array(seq));
        }
        let mut cited: BTreeSet<String> = BTreeSet::new();
        for k in ["relations", "actions", "decision_records", "risks", "timeline"] {
            for r in out[k].as_array().into_iter().flatten() {
                if let Some(d) = r.get("doc_id").and_then(Value::as_str).filter(|d| !d.is_empty()) {
                    cited.insert(d.to_string());
                }
            }
        }
        for r in out["actions_possibly_stale"]["rows"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(d) = r.get("doc_id").and_then(Value::as_str).filter(|d| !d.is_empty()) {
                cited.insert(d.to_string());
            }
        }
        let dt: Obj = cited
            .iter()
            .filter_map(|d| titles.get(d).map(|tv| (d.clone(), tv.clone())))
            .collect();
        out.insert("doc_titles".into(), Value::Object(dt));
    };
    fill(out, &caps, gist_n, full);
    let mut cut_for_size: Vec<String> = Vec::new();
    if let Some(b) = budget {
        let room = b.saturating_sub(400);
        while size(out) > room && gist_n > 1 {
            gist_n -= 1;
            fill(out, &caps, gist_n, full);
            cut_for_size.push(format!("documents.gist={gist_n}"));
        }
        for k in SHRINK_ORDER {
            let floor = shrink_floor(k);
            while size(out) > room && caps[k].min(full[k].len()) > floor {
                let cur = caps[k].min(full[k].len());
                caps.insert(k, floor.max(cur - (cur / 4).max(1)));
                fill(out, &caps, gist_n, full);
                cut_for_size.push(format!("{k}={}", caps[k]));
            }
        }
    }
    let mut truncated: Vec<&str> = SECTIONS
        .iter()
        .filter(|(k, _)| full[*k].len() > caps[*k])
        .map(|(k, _)| if *k == "decision_records" { "decisions" } else { *k })
        .collect();
    truncated.sort_unstable();
    out.insert("truncated".into(), json!(truncated));
    if !cut_for_size.is_empty() {
        out.insert("budget".into(), json!({"bytes": budget, "cut": cut_for_size}));
    }
}

fn obj_arg<'v>(kw: &'v Map<String, Value>, k: &str) -> &'v Value {
    kw.get(k).unwrap_or(&Value::Null)
}

/// One document of the page while it is built.
struct D<'x> {
    roles: Vec<(String, i64)>,
    score: f64,
    rows: Vec<&'x Obj>,
    facts: Vec<&'x Obj>,
}

/// `entities.get` (`TKS.entity` / `entity_page`): `entity_id` or `surface`, and `as_of`, `include_unconfirmed`, `limits`, `compact`,
/// `doc`, `revision`. A surface that names no single entity gets the surface page (EV-10); `doc` (+ `revision` / `as_of`) the revision page.
pub fn entities_get(rt: &Retriever<'_>, kw: &Map<String, Value>) -> R<Value> {
    let str_arg = |k: &str| kw.get(k).and_then(Value::as_str).map(str::to_string);
    let (entity_id, surface) = (str_arg("entity_id"), str_arg("surface"));
    let compact = kw.get("compact").is_some_and(truthy);
    let as_of = crate::util::check_date("as_of", obj_arg(kw, "as_of"))?;
    if !obj_arg(kw, "doc").is_null() || !obj_arg(kw, "revision").is_null() {
        let text = entity_id
            .clone()
            .filter(|x| !x.is_empty())
            .or(surface.clone())
            .unwrap_or_default();
        let mut res = crate::docdiff::revision_page(
            rt,
            &text,
            obj_arg(kw, "doc"),
            obj_arg(kw, "revision"),
            obj_arg(kw, "as_of"),
            8,
        )?;
        if compact {
            compact_tree(&mut res);
        }
        return Ok(res);
    }
    let include_unconfirmed = kw.get("include_unconfirmed").is_none_or(truthy);
    let limits = kw.get("limits").and_then(Value::as_object);
    let res = match resolve_page(rt, entity_id.as_deref(), surface.as_deref())? {
        Ok(r) => r,
        Err(details) => {
            let shown = entity_id
                .clone()
                .filter(|x| !x.is_empty())
                .or(surface.clone())
                .unwrap_or_default();
            if entity_id.as_deref().is_some_and(|x| !x.is_empty())
                || surface
                    .as_deref()
                    .is_none_or(|x| tks_dates::items::py::strip(x).is_empty())
            {
                return Err(not_found(&shown, details));
            }
            let sp = crate::surface::surface_page(
                rt,
                surface.as_deref().unwrap_or(""),
                as_of.as_deref(),
                include_unconfirmed,
                limits,
                compact,
                Some(&details),
            );
            return sp.map_err(|e| {
                if e.code == ErrorCode::NotFound {
                    not_found(&shown, e.details.clone().unwrap_or(Value::Null))
                } else {
                    e
                }
            });
        }
    };
    entity_page(rt, &res, as_of.as_deref(), include_unconfirmed, limits, compact)
}

/// One shown entry of [`documents_section`]: the document's catalog fields, its roles and score, and its gist (or, without one, the
/// first quoted facts).
fn doc_entry(
    rt: &Retriever<'_>,
    k: &str,
    d: &D<'_>,
    score: f64,
    owner_id: Option<&str>,
    shown: &BTreeSet<String>,
) -> Obj {
    let it = rt.catalog.item(k, false);
    let g: Vec<Value> = gist(&d.rows, it["title"].as_str(), owner_id, shown, GIST_PER_DOC)
        .iter()
        .map(|x| Value::Object(in_doc(x)))
        .collect();
    let mut roles = d.roles.clone();
    roles.sort_by_key_dyn(|(r, _)| ROLE_ORDER.iter().position(|x| x == r).unwrap_or(usize::MAX));
    let mut e = Obj::new();
    e.insert("doc_id".into(), json!(k));
    e.insert("date".into(), it["date"].clone());
    e.insert("title".into(), it["title"].clone());
    e.insert("kind".into(), it["kind"].clone());
    e.insert(
        "possible_hr".into(),
        json!(it["possible_hr"].as_bool().unwrap_or(false)),
    );
    e.insert(
        "roles".into(),
        Value::Object(roles.into_iter().map(|(r, n)| (r, json!(n))).collect()),
    );
    e.insert("score".into(), json!(score));
    e.insert("records".into(), json!(d.rows.len()));
    let empty = g.is_empty();
    e.insert("gist".into(), Value::Array(g));
    if empty && !d.facts.is_empty() {
        e.insert(
            "gist_facts".into(),
            Value::Array(
                d.facts
                    .iter()
                    .take(GIST_PER_DOC)
                    .map(|v| Value::Object(in_doc(v)))
                    .collect(),
            ),
        );
    }
    e
}

/// The documents section of the entity page: every document that links the entity (its commitment `rows`, its facts, the quoted
/// `relations` and `timeline` values), ranked by the weight of its links over the square root of the document's size, then newest,
/// then id. Only the first `doc_cap` entries are built; the rest are empty entries that count in `documents`.
fn documents_section(
    rt: &Retriever<'_>,
    eid: &str,
    rows: &[Obj],
    relations: &[Obj],
    timeline: &[Obj],
    shown: &BTreeSet<String>,
    doc_cap: usize,
) -> R<Vec<Obj>> {
    let fdocs = fact_docs(rt, eid)?;
    let mut order: Vec<String> = Vec::new();
    let mut docs: HashMap<String, D> = HashMap::new();
    let mut entry = |k: &str, docs: &mut HashMap<String, D>| {
        if !docs.contains_key(k) {
            order.push(k.to_string());
            docs.insert(
                k.to_string(),
                D {
                    roles: Vec::new(),
                    score: 0.0,
                    rows: Vec::new(),
                    facts: Vec::new(),
                },
            );
        }
    };
    let bump_role = |d: &mut D, role: &str, n: i64| match d.roles.iter_mut().find(|(r, _)| r == role) {
        Some(x) => x.1 += n,
        None => d.roles.push((role.to_string(), n)),
    };
    for x in rows {
        let k = gs(x, "doc_id").unwrap_or("").to_string();
        entry(&k, &mut docs);
        let d = docs.get_mut(&k).ok_or_else(|| not_found(&k, json!({})))?;
        let rl: Vec<&str> = x["roles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        for r in &rl {
            bump_role(d, r, 1);
        }
        d.score += rl
            .iter()
            .map(|r| role_weight(r))
            .fold(f64::MIN, f64::max)
            .max(0.0);
        d.rows.push(x);
    }
    for (k, n) in &fdocs {
        entry(k, &mut docs);
        let d = docs.get_mut(k).ok_or_else(|| not_found(k, json!({})))?;
        #[allow(clippy::cast_possible_wrap)]
        bump_role(d, "fact", *n as i64);
        #[allow(clippy::cast_precision_loss)]
        let add = 3.0 * *n as f64;
        d.score += add;
    }
    for v in relations.iter().chain(timeline.iter()) {
        if let Some(k) = gs(v, "doc_id")
            && v.get("quote").is_some_and(truthy)
            && let Some(d) = docs.get_mut(k)
        {
            d.facts.push(v);
        }
    }
    let owner_id = if rt.addressees().active() {
        rt.addressees().owner_id().map(str::to_string)
    } else {
        None
    };
    // the documents in page order (score over the square root of the document's size, newest, id); the gist of a document is
    // built only for the documents the section can show (its cap: the budget only ever lowers it)
    let sizes = doc_sizes(rt);
    let mut ranked: Vec<(f64, Value, &String)> = order
        .iter()
        .map(|k| {
            let sz = sizes.get(k.as_str()).copied().unwrap_or(1);
            #[allow(clippy::cast_precision_loss)]
            let v = round_n(docs[k].score, 3) / (sz as f64).max(1.0).sqrt();
            (round_n(v, 3), rt.catalog.item(k, false)["date"].clone(), k)
        })
        .collect();
    ranked.sort_by_dyn(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| {
                neg(a.1.as_str().filter(|x| !x.is_empty()).unwrap_or("")).cmp(&neg(b
                    .1
                    .as_str()
                    .filter(|x| !x.is_empty())
                    .unwrap_or("")))
            })
            .then_with(|| a.2.cmp(b.2))
    });
    let mut doc_list: Vec<Obj> = Vec::new();
    for (pos, (score, _, k)) in ranked.into_iter().enumerate() {
        let d = &docs[k];
        if pos >= doc_cap {
            // never shown: it counts in `documents`
            doc_list.push(Obj::new());
            continue;
        }
        doc_list.push(doc_entry(rt, k, d, score, owner_id.as_deref(), shown));
    }
    Ok(doc_list)
}

#[allow(clippy::too_many_lines)] // one function in the reference
fn entity_page(
    rt: &Retriever<'_>,
    res: &tks_engine::retrieve::Subject,
    as_of: Option<&str>,
    include_unconfirmed: bool,
    limits: Option<&Obj>,
    compact: bool,
) -> R<Value> {
    let lim = limit_map(limits);
    let eid = res.entity_id.clone().unwrap_or_default();
    let pos = rt.idx.position(&eid).ok_or_else(|| not_found(&eid, json!({})))?;
    let ent = &rt.idx.entities[pos];
    let mf = MentionForms::new(rt, &eid);
    let midx = mentions_of(rt);
    let midx_ref = midx.as_deref();
    let reference = reference_date(rt, as_of, midx_ref);
    let mut aliases: Vec<String> = rt
        .registry_forms_of(&eid)
        .into_iter()
        .filter(|(_, k)| *k == "alias")
        .map(|(r, _)| r.to_string())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    aliases.sort_by_cached_key_dyn(|a| (casefold(a), a.clone()));
    let mut refs: Vec<Value> = Vec::new();
    if rt.store.has_table("entity_external_refs")? {
        for r in rt.store.query(
            "SELECT * FROM entity_external_refs WHERE entity_id=? ORDER BY source, ext_id",
            &[json!(eid)],
        )? {
            let g = |k: &str| r.get(k).cloned().unwrap_or(Value::Null);
            refs.push(
                json!({"source": g("source"), "ext_id": g("ext_id"), "url": g("url"), "name": g("name")}),
            );
        }
    }
    let count = |sql: &str| -> R<i64> {
        Ok(rt
            .store
            .query(sql, &[json!(eid)])?
            .first()
            .and_then(|r| r.get("n"))
            .and_then(Value::as_i64)
            .unwrap_or(0))
    };
    let n_subj = count("SELECT COUNT(*) AS n FROM facts WHERE subject=? ORDER BY 1")?;
    let n_obj = count("SELECT COUNT(*) AS n FROM facts WHERE object_entity_id=? ORDER BY 1")?;

    let mut relations = relations(rt, &eid, &mf, as_of, include_unconfirmed, midx_ref)?;
    let mut timeline = timeline_values(rt, &eid, as_of, include_unconfirmed)?;
    let mut infos: HashMap<String, Obj> = HashMap::new();
    let (ct, linked) = link_commitments(rt, &eid, &mf, as_of);
    let rows: Vec<Obj> = linked
        .iter()
        .map(|(i, roles)| crow(rt, ct.row(*i), roles, &mut infos))
        .filter(|x| include_unconfirmed || x.get("owner_confirmed") != Some(&json!(false)))
        .collect();
    let has_role = |x: &Obj, r: &str| {
        x["roles"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(r)))
    };
    let dup_marked = |x: &Obj| {
        x.get("marks").and_then(Value::as_array).is_some_and(|m| {
            m.iter()
                .any(|v| matches!(v.as_str(), Some("duplicate" | "superseded_duplicate")))
        })
    };
    let mut open_actions: Vec<Obj> = rows
        .iter()
        .filter(|x| {
            gs(x, "kind") == Some("action")
                && OPEN.contains(&gs(x, "status").unwrap_or(""))
                && !dup_marked(x)
                && (has_role(x, "owner") || has_role(x, "addressee"))
        })
        .cloned()
        .collect();
    let rf = reference.as_deref();
    open_actions.sort_by_cached_key_dyn(|x| (action_tier(x, rf), due_key(x)));
    let mut actions: Vec<Obj> = open_actions
        .iter()
        .filter(|x| action_tier(x, rf) < 3)
        .cloned()
        .collect();
    let mut stale: Vec<Obj> = open_actions
        .iter()
        .filter(|x| action_tier(x, rf) == 3)
        .cloned()
        .collect();
    stale.sort_by_cached_key_dyn(|x| {
        (
            neg(gt(x, "due_end")
                .or_else(|| gt(x, "due"))
                .or_else(|| gt(x, "observed_at"))
                .unwrap_or("")),
            gs(x, "rec_id").unwrap_or("").to_string(),
        )
    });
    let not_only_mention = |x: &Obj| {
        x["roles"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v.as_str() != Some("mention")))
    };
    let mut decisions: Vec<Obj> = rows
        .iter()
        .filter(|x| gs(x, "kind") == Some("decision") && not_only_mention(x))
        .cloned()
        .collect();
    if decisions.is_empty() {
        decisions = rows
            .iter()
            .filter(|x| gs(x, "kind") == Some("decision"))
            .cloned()
            .collect();
    }
    decisions.sort_by_cached_key_dyn(newest_key);
    let mut risks: Vec<Obj> = rows
        .iter()
        .filter(|x| matches!(gs(x, "kind"), Some("risk" | "blocker")))
        .cloned()
        .collect();
    risks.sort_by_cached_key_dyn(|x| (!OPEN.contains(&gs(x, "status").unwrap_or("")), newest_key(x)));
    // rows-a4 (audit #4 item 5): a person's leave and availability, from the records the person owns (`tks_dates::items::availability`),
    // newest first by the record's day (WP3-1); the page shows it only when there is one
    let mut availability: Vec<Obj> = if ent.type_id == "Person" {
        rows.iter()
            .filter(|x| {
                has_role(x, "owner")
                    && !dup_marked(x)
                    && tks_dates::items::availability::is_availability(gs(x, "text").unwrap_or(""))
            })
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let day = |x: &Obj| tks_dates::record_day(gs(x, "stated_at"), gs(x, "observed_at")).unwrap_or_default();
    availability.sort_by_cached_key_dyn(|x| (neg(&day(x)), gs(x, "rec_id").unwrap_or("").to_string()));
    let cap = |k: &str| usize::try_from(lim.get(k).copied().unwrap_or(0)).unwrap_or(0);
    let shown: BTreeSet<String> = actions
        .iter()
        .take(cap("actions"))
        .chain(decisions.iter().take(cap("decisions")))
        .chain(risks.iter().take(cap("risks")))
        .filter_map(|x| gs(x, "rec_id").map(str::to_string))
        .collect();

    // documents: every document that links the entity, ranked by the weight of its links
    let doc_cap = usize::try_from(lim.get("documents").copied().unwrap_or(0)).unwrap_or(0);
    let doc_list = documents_section(rt, &eid, &rows, &relations, &timeline, &shown, doc_cap)?;

    let linked_set: BTreeSet<String> = relations
        .iter()
        .filter_map(|r| gt(r, "other").map(str::to_string))
        .collect();
    let related = related(rt, &eid, &linked_set, midx_ref);
    let mut counts = Obj::new();
    counts.insert("relations".into(), json!(relations.len()));
    counts.insert(
        "relations_confirmed".into(),
        json!(
            relations
                .iter()
                .filter(|r| r["confirmed"].as_bool().unwrap_or(false))
                .count()
        ),
    );
    counts.insert("actions".into(), json!(actions.len()));
    counts.insert("actions_possibly_stale".into(), json!(stale.len()));
    counts.insert("decisions".into(), json!(decisions.len()));
    counts.insert("risks".into(), json!(risks.len()));
    counts.insert("timeline".into(), json!(timeline.len()));
    counts.insert("documents".into(), json!(doc_list.len()));
    counts.insert("records".into(), json!(rows.len()));
    counts.insert("related".into(), json!(related.len()));
    let titles = pop_titles(&mut [
        &mut relations,
        &mut actions,
        &mut decisions,
        &mut risks,
        &mut timeline,
        &mut stale,
    ]);
    let mut out = Obj::new();
    out.insert(
        "entity".into(),
        json!({"entity_id": eid, "type": ent.type_id, "name": ent.name, "aliases": aliases, "definition": rt.definitions.get(&eid), "external_refs": refs}),
    );
    out.insert(
        "resolution".into(),
        json!({"surface": res.surface, "how": res.how}),
    );
    out.insert(
        "fact_counts".into(),
        json!({"as_subject": n_subj, "as_object": n_obj}),
    );
    out.insert("decisions".into(), Value::Array(decisions_of(rt, &eid)?));
    out.insert("relations".into(), Value::Null);
    out.insert("actions".into(), Value::Null);
    out.insert(
        "actions_possibly_stale".into(),
        json!({"count": stale.len(), "rows": stale.iter().take(cap("stale")).cloned().map(Value::Object).collect::<Vec<_>>()}),
    );
    out.insert("actions_as_of".into(), js(reference.as_deref()));
    out.insert("decision_records".into(), Value::Null);
    out.insert("risks".into(), Value::Null);
    out.insert("timeline".into(), Value::Null);
    out.insert("documents".into(), Value::Null);
    out.insert("related".into(), Value::Null);
    out.insert("counts".into(), Value::Object(counts));
    let mut full: BTreeMap<&'static str, Vec<Obj>> = BTreeMap::new();
    full.insert("relations", relations);
    full.insert("actions", actions);
    full.insert("decision_records", decisions);
    full.insert("risks", risks);
    full.insert("timeline", timeline);
    full.insert("documents", doc_list);
    full.insert("related", related);
    let budget = if limits.is_none_or(Map::is_empty) {
        Some(PAGE_BYTES)
    } else {
        budget_of(limits)
    };
    cut_sections(&mut out, &mut full, &lim, budget, &titles);
    // RAS-4: a row of a flagged document says so on this surface too (the action, relation, decision, risk and timeline rows came
    // without it; DECISIONS CT-6). After the cut, so the flag never costs the page a row.
    for k in ["relations", "actions", "decision_records", "risks", "timeline"] {
        if let Some(v) = out.get_mut(k) {
            tks_engine::read::mark_doc_flags(rt, v);
        }
    }
    if let Some(v) = out
        .get_mut("actions_possibly_stale")
        .and_then(|x| x.get_mut("rows"))
    {
        tks_engine::read::mark_doc_flags(rt, v);
    }
    if !availability.is_empty() {
        let n = availability.len();
        let mut rows: Vec<Value> = availability
            .into_iter()
            .take(AVAILABILITY_ROWS)
            .map(Value::Object)
            .collect();
        for r in &mut rows {
            if let Some(o) = r.as_object_mut() {
                slim(o);
            }
        }
        let mut v = Value::Array(rows);
        tks_engine::read::mark_doc_flags(rt, &mut v);
        out.insert("availability".into(), json!({"count": n, "rows": v}));
    }
    if let Some(a) = as_of {
        out.insert("as_of".into(), json!(a));
    }
    let mut v = Value::Object(out);
    if compact {
        compact_tree(&mut v);
    }
    Ok(v)
}

// ---------------------------------------------------------------------------------------------------------------------------
// entity search
// ---------------------------------------------------------------------------------------------------------------------------

/// `entities.search` (`entity_search`): entities a text refers to, best first.
#[allow(clippy::too_many_lines)] // one function in the reference
pub fn entities_search(rt: &Retriever<'_>, kw: &Map<String, Value>) -> R<Value> {
    let text = kw.get("text").cloned().unwrap_or(Value::Null);
    let lim = usize::try_from(crate::util::check_limit(obj_arg(kw, "limit"), 10)?.min(50)).unwrap_or(10);
    let weak = kw.get("include_weak").is_some_and(truthy);
    let want: BTreeSet<String> = crate::util::strs(obj_arg(kw, "types")).into_iter().collect();
    let mut found: Vec<(String, Obj)> = Vec::new();
    let put = |e: &str, v: Obj, found: &mut Vec<(String, Obj)>| {
        if !found.iter().any(|(x, _)| x == e) {
            found.push((e.to_string(), v));
        }
    };
    if let Some(t0) = text
        .as_str()
        .map(tks_dates::items::py::strip)
        .filter(|x| !x.is_empty())
    {
        if rt.idx.position(t0).is_some() {
            put(
                t0,
                obj(json!({"how": "id", "score": 1.0, "reasons": ["the text is the entity id"]})),
                &mut found,
            );
        }
        for v in rt.resolve(t0, true, weak) {
            put(
                &v.entity_id,
                obj(json!({"how": v.how, "score": v.score, "reasons": v.reasons})),
                &mut found,
            );
        }
        for (eid, forms) in rt.registry_forms() {
            if found.iter().any(|(x, _)| x == eid) {
                continue;
            }
            if forms
                .iter()
                .skip(1)
                .any(|raw| sm_tokens(raw).len() >= 2 && same_surface(t0, raw))
            {
                put(
                    eid,
                    obj(
                        json!({"how": "alias", "score": 0.97, "reasons": ["same name after name normalisation (tks.surface_match)"]}),
                    ),
                    &mut found,
                );
            }
        }
        if found.is_empty() {
            for c in transcript_variants(rt, t0, None) {
                let e = gs(&c, "entity_id").unwrap_or("").to_string();
                put(
                    &e,
                    obj(json!({"how": "likely_variant", "score": 0.85, "reasons": c["reasons"]})),
                    &mut found,
                );
            }
        }
    }
    let mut out: Vec<Obj> = Vec::new();
    for (eid, v) in found {
        let Some(pos) = rt.idx.position(&eid) else {
            continue;
        };
        let e = &rt.idx.entities[pos];
        if !want.is_empty() && !want.contains(&e.type_id) {
            continue;
        }
        let how = gs(&v, "how").unwrap_or("");
        let how = if [
            "id",
            "name",
            "alias",
            "first_name",
            "likely_variant",
            "possible_variant",
        ]
        .contains(&how)
        {
            how
        } else {
            "alias"
        };
        let prov = rt.prov.entities.get(&eid);
        let reasons: Vec<Value> = v["reasons"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .take(10)
            .collect();
        let mut m = Obj::new();
        m.insert("entity".into(), json!({"entity_id": eid, "type": e.type_id, "name": e.name, "definition": rt.definitions.get(&eid)}));
        m.insert("how".into(), json!(how));
        m.insert("score".into(), json!(v["score"].as_f64().unwrap_or(0.0)));
        m.insert("reasons".into(), Value::Array(reasons));
        m.insert("provenance_note".into(), prov.map_or(Value::Null, |p| json!(p)));
        m.insert("docs".into(), json!(entity_docs(rt, &eid)?));
        out.push(m);
    }
    let order = |h: &str| {
        [
            "id",
            "name",
            "alias",
            "first_name",
            "likely_variant",
            "possible_variant",
        ]
        .iter()
        .position(|x| *x == h)
        .unwrap_or(9)
    };
    out.sort_by_dyn(|a, b| {
        order(gs(a, "how").unwrap_or(""))
            .cmp(&order(gs(b, "how").unwrap_or("")))
            .then(
                b["score"]
                    .as_f64()
                    .unwrap_or(0.0)
                    .total_cmp(&a["score"].as_f64().unwrap_or(0.0)),
            )
            .then(b["docs"].as_u64().cmp(&a["docs"].as_u64()))
            .then_with(|| {
                a["entity"]["entity_id"]
                    .as_str()
                    .cmp(&b["entity"]["entity_id"].as_str())
            })
    });
    out.truncate(lim);
    Ok(json!({"query": text, "matches": out}))
}

fn obj(v: Value) -> Obj {
    match v {
        Value::Object(m) => m,
        _ => Obj::new(),
    }
}
