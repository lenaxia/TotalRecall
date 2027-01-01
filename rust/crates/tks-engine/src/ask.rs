//! `tks/ask.py`: fold one slot and answer (`RESOLVED` | `CONTESTED` | `ONLY_EVIDENCE` | `DECOMPOSED` | `SET` | `NO_EVIDENCE`), then list
//! the unconfirmed (staged) rows next to the answer and, for a recency-first predicate, every known value (`values`, docs/api.md).
//!
//! The entry point is [`answer_with_unconfirmed`]; [`answer`], [`answer_set`], [`answer_set_forward`] and [`answer_via_object`] are the
//! four folds it chooses from. A [`Scope`] is the reference's `DocScopedStore`: a read-only view of the store in which only the facts
//! stated in the given documents exist.
//!
//! Every result is an ordered `serde_json::Value`: the key order is the reference's insertion order, so `json.dumps` of the Python
//! result and [`tks_core::pyjson::dumps`] of this one are the same bytes.

use crate::quotes::compact_tree;
use crate::read::{Retriever, json_list, opt, val};
use crate::retrieve::{
    self, OrderKey, SlotQuery, parse_include, related_rows, resolve_subject, slot_values_any, slot_view,
    value_entry, value_order_key,
};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tks_core::SortDyn;
use tks_core::{Error, ErrorCode};
use tks_ontology::fold::{
    CONTESTED, DECOMPOSED, Fact as FoldFact, NO_EVIDENCE, ONLY_EVIDENCE, RESOLVED, Resolution,
};
use tks_ontology::{Cardinality, is_recency_first, predicate};
use tks_search::doccat;
use tks_store::{Result, Row, Store, row_str};

/// A read-only view of a store restricted to the facts stated in `docs` (`ask.DocScopedStore`); `docs = None` is the whole store.
#[derive(Clone, Copy)]
pub struct Scope<'a> {
    pub store: &'a dyn Store,
    pub docs: Option<&'a BTreeSet<String>>,
    /// the row ids one document revision states (`DocScopedStore.ids`, `tks.history.rows_at_revision`)
    pub ids: Option<&'a BTreeSet<String>>,
}

impl std::fmt::Debug for Scope<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scope")
            .field("docs", &self.docs)
            .finish_non_exhaustive()
    }
}

impl Scope<'_> {
    fn keep(&self, rows: Vec<Row>) -> Result<Vec<Row>> {
        let mut rows: Vec<Row> = match self.docs {
            None => rows,
            Some(d) => rows
                .into_iter()
                .filter(|r| {
                    d.contains(&doccat::row_doc(row_str(r, "doc_id"), row_str(r, "source_doc")))
                        && self
                            .ids
                            .is_none_or(|i| i.contains(row_str(r, "fact_id").unwrap_or("")))
                })
                .collect(),
        };
        crate::readproj::facts(self.store, &mut rows)?;
        Ok(rows)
    }

    /// `readproj.slot_facts` over the scope.
    pub fn load_slot_facts(&self, subject: &str, pred: &str) -> Result<Vec<Row>> {
        self.keep(self.store.load_slot_facts(subject, pred, &[])?)
    }

    /// `readproj.facts_by_object` over the scope.
    pub fn load_facts_by_object(&self, pred: &str, entity_id: &str) -> Result<Vec<Row>> {
        self.keep(self.store.load_facts_by_object(pred, entity_id)?)
    }

    /// `readproj.subject_facts` over the scope.
    pub fn load_subject_facts(&self, subject: &str, pred: &str) -> Result<Vec<Row>> {
        self.keep(self.store.load_subject_facts(subject, pred)?)
    }
}

fn s_of(r: &Row, k: &str) -> String {
    row_str(r, k).unwrap_or_default().to_string()
}

fn quals_list(r: &Row) -> Vec<String> {
    json_list(row_str(r, "qualifiers_json"))
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect()
}

/// `ask.to_fact`: the resolution-relevant projection of a stored fact row.
#[must_use]
pub fn to_fact(r: &Row) -> FoldFact {
    FoldFact {
        fact_id: s_of(r, "fact_id"),
        subject: s_of(r, "subject"),
        predicate: s_of(r, "predicate"),
        qualifiers: quals_list(r),
        object: s_of(r, "object"),
        valid_from: s_of(r, "valid_from"),
        assertion_mode: s_of(r, "assertion_mode"),
        source_fidelity: s_of(r, "source_fidelity"),
        supersedes: opt(r, "supersedes"),
        slot_key: s_of(r, "slot_key"),
        dismissed: r.get("dismissed").and_then(Value::as_bool).unwrap_or(false),
        observed_at: s_of(r, "observed_at"),
    }
}

/// The `source_doc` of the row of `fact_id` (`null` when there is none).
fn source_of(rows: &[Row], fact_id: &str) -> Value {
    rows.iter()
        .find(|r| row_str(r, "fact_id") == Some(fact_id))
        .map_or(Value::Null, |r| val(r, "source_doc"))
}

pub(crate) fn edges_of(store: &dyn Store) -> Result<Vec<(String, String)>> {
    Ok(store
        .close_edges()?
        .into_iter()
        .map(|(t, vf)| (t, vf.unwrap_or_default()))
        .collect())
}

fn quals_of_fact(f: &FoldFact) -> Map<String, Value> {
    f.qualifiers
        .iter()
        .filter_map(|q| q.split_once('=').map(|(a, b)| (a.to_string(), json!(b))))
        .collect()
}

fn loose_match(store: &dyn Store, fact_id: &str) -> Result<Option<Value>> {
    let soft = store.soft_links_for(fact_id)?;
    if soft.is_empty() {
        return Ok(None);
    }
    Ok(Some(Value::Array(
        soft.iter()
            .map(|s| json!({"surface": val(s, "surface"), "confidence": val(s, "confidence")}))
            .collect(),
    )))
}

pub(crate) fn fold_one(
    facts: &[FoldFact],
    as_of: Option<&str>,
    edges: &[(String, String)],
) -> Result<Resolution> {
    let r = match as_of.filter(|a| !a.is_empty()) {
        Some(a) => tks_ontology::fold::resolve_slot_as_of(facts, a, edges),
        None => tks_ontology::fold::resolve_slot(facts, edges),
    };
    Ok(r?)
}

/// Every claim of the slot was JUNK-dismissed: rejected claims are not evidence (as in the single fold).
fn only_dismissed(res: &Resolution) -> bool {
    !res.dismissed.is_empty()
        && res.winner.is_none()
        && res.shadowed.is_empty()
        && res.removed.is_empty()
        && res.evidence.is_empty()
}

fn is_multi(pred: &str) -> bool {
    predicate(pred).is_some_and(|p| p.cardinality == Cardinality::Multi)
}

/// The SET answer shape (spec `AskResult` SET). `who` is the open end of the slot: the SUBJECT of a member for an object-directed
/// set, the OBJECT for a subject-directed one. A member of a qualified slot also carries its `qualifiers`. Newest first.
fn set_answer(slot: &str, rows: &[Row], res: &Resolution, who: impl Fn(&FoldFact) -> String) -> Value {
    let q = |f: &FoldFact, base: &mut Map<String, Value>| {
        if !f.qualifiers.is_empty() {
            base.insert("qualifiers".into(), Value::Object(quals_of_fact(f)));
        }
    };
    let mut live: Vec<&FoldFact> = res.shadowed.iter().collect();
    if let Some(w) = &res.winner {
        live.push(w);
    }
    live.reverse();
    let members: Vec<Value> = live
        .iter()
        .map(|f| {
            let mut m = Map::new();
            m.insert("who".into(), json!(who(f)));
            m.insert("since".into(), json!(f.valid_from));
            m.insert("source".into(), source_of(rows, &f.fact_id));
            q(f, &mut m);
            Value::Object(m)
        })
        .collect();
    let removed: Vec<Value> = res
        .removed
        .iter()
        .rev()
        .map(|f| {
            let mut m = Map::new();
            m.insert("who".into(), json!(who(f)));
            m.insert("removed_at".into(), json!(f.valid_from));
            q(f, &mut m);
            Value::Object(m)
        })
        .collect();
    let corroborated: Vec<Value> = res
        .evidence
        .iter()
        .map(|f| {
            let mut m = Map::new();
            m.insert("who".into(), json!(who(f)));
            m.insert("mode".into(), json!(f.assertion_mode));
            q(f, &mut m);
            Value::Object(m)
        })
        .collect();
    json!({"slot": slot, "status": "SET", "members": members, "removed": removed, "corroborated_only": corroborated})
}

fn keep_as_of(facts: &mut Vec<FoldFact>, as_of: Option<&str>) {
    if let Some(a) = as_of.filter(|a| !a.is_empty()) {
        facts.retain(|f| tks_ontology::fold::known_as_of(f, a));
    }
}

fn set_fold(rows: &[Row], slot: &str, as_of: Option<&str>, who: impl Fn(&FoldFact) -> String) -> Value {
    let mut facts: Vec<FoldFact> = rows.iter().map(to_fact).collect();
    keep_as_of(&mut facts, as_of);
    if facts.is_empty() {
        return json!({"slot": slot, "status": NO_EVIDENCE});
    }
    let res = tks_ontology::fold::resolve_set_slot(&facts);
    if only_dismissed(&res) {
        return json!({"slot": slot, "status": NO_EVIDENCE});
    }
    set_answer(slot, rows, &res, who)
}

/// Set-cardinality, OBJECT-directed ("who is a member of / owns / uses X").
pub fn answer_set(sc: Scope<'_>, entity_id: &str, pred: &str, as_of: Option<&str>) -> Result<Value> {
    let rows = sc.load_facts_by_object(pred, entity_id)?;
    Ok(set_fold(
        &rows,
        &format!("?|{pred}|object={entity_id}"),
        as_of,
        |f| f.subject.clone(),
    ))
}

/// Set-cardinality, SUBJECT-directed ("what does S use / own").
pub fn answer_set_forward(sc: Scope<'_>, subject: &str, pred: &str, as_of: Option<&str>) -> Result<Value> {
    let rows = sc.load_subject_facts(subject, pred)?;
    Ok(set_fold(&rows, &format!("{subject}|{pred}"), as_of, |f| {
        f.object.clone()
    }))
}

/// `ask.answer`: the fold of the slot `subject|predicate` (a set predicate answers a subject-directed SET).
pub fn answer(sc: Scope<'_>, subject: &str, pred: &str, as_of: Option<&str>) -> Result<Value> {
    if is_multi(pred) {
        return answer_set_forward(sc, subject, pred, as_of);
    }
    let rows = sc.load_slot_facts(subject, pred)?;
    let facts: Vec<FoldFact> = rows.iter().map(to_fact).collect();
    let slot = format!("{subject}|{pred}");
    if facts.is_empty() {
        return Ok(json!({"status": NO_EVIDENCE, "slot": slot}));
    }
    let edges = edges_of(sc.store)?;
    let res = fold_one(&facts, as_of, &edges)?;
    let mut out = Map::new();
    out.insert("slot".into(), json!(slot));
    out.insert("status".into(), json!(res.status));
    match res.status {
        RESOLVED => {
            let w = res
                .winner
                .clone()
                .ok_or_else(|| Error::new(ErrorCode::Internal, "RESOLVED without a winner"))?;
            out.insert("answer".into(), json!(w.object));
            out.insert("as_of".into(), json!(w.valid_from));
            let shadowed: Vec<Value> = res
                .shadowed
                .iter()
                .map(|s| json!({"object": s.object, "until": s.valid_from, "source": source_of(&rows, &s.fact_id)}))
                .collect();
            out.insert(
                "why".into(),
                json!({"mode": w.assertion_mode, "fidelity": w.source_fidelity,
                       "edge": w.supersedes.as_deref().is_some_and(|s| !s.is_empty()),
                       "source": if w.fact_id.is_empty() { Value::Null } else { source_of(&rows, &w.fact_id) },
                       "shadowed": shadowed}),
            );
            if !res.conflicts.is_empty() {
                let ce: Vec<Value> = res
                    .conflicts
                    .iter()
                    .map(|c| {
                        json!({"object": c.object, "mode": c.assertion_mode, "valid_from": c.valid_from,
                               "source": source_of(&rows, &c.fact_id)})
                    })
                    .collect();
                out.insert(
                    "warning".into(),
                    json!({"soft_contested": true, "reason": "ineligible evidence conflicts with the current winner",
                           "conflicting_evidence": ce}),
                );
            }
            if let Some(lm) = loose_match(sc.store, &w.fact_id)? {
                out.insert("loose_match".into(), lm);
            }
            out.insert("corroboration".into(), json!(1));
            let sources: BTreeSet<String> = facts
                .iter()
                .filter(|f| f.object == w.object)
                .map(|f| source_of(&rows, &f.fact_id).to_string())
                .collect();
            out.insert("single_source".into(), json!(sources.len() < 2));
        }
        CONTESTED => {
            let sides: Vec<Value> = res
                .sides
                .iter()
                .map(|s| {
                    json!({"object": s.object, "valid_from": s.valid_from, "source": source_of(&rows, &s.fact_id),
                           "fidelity": s.source_fidelity, "mode": s.assertion_mode})
                })
                .collect();
            out.insert("sides".into(), Value::Array(sides));
        }
        DECOMPOSED => {
            // D29 (MCP-33): the decomposition shape of tks_ask.output (`members` + `decomposed_into`), as `answer_via_object` answers it
            let (members, into) = decomposition(sc, (subject, pred), &rows, as_of, &edges)?;
            out.insert("members".into(), Value::Array(members));
            out.insert("decomposed_into".into(), json!(into));
        }
        _ => {
            let ev: Vec<Value> = res
                .evidence
                .iter()
                .map(|e| json!({"object": e.object, "mode": e.assertion_mode}))
                .collect();
            out.insert("evidence".into(), Value::Array(ev));
        }
    }
    Ok(Value::Object(out))
}

/// D29 (MCP-33): a subject-directed slot whose facts a cross-slot edge closed (`fold_one` answered `DECOMPOSED`). `decomposed_into`
/// is the closed slot, as `answer_via_object` names it; `members` are the slots whose facts carry the edge `SLOT:<closed slot>`
/// (the subject's own qualified slots, or another subject's slot that took over the same object entity), each folded as of `as_of`
/// and listed when it resolves, oldest first: `who` is the open end (the value for a slot of this subject, the subject for another's),
/// with its qualifiers, `as_of` and `source`.
fn decomposition(
    sc: Scope<'_>,
    (subject, pred): (&str, &str),
    rows: &[Row],
    as_of: Option<&str>,
    edges: &[(String, String)],
) -> Result<(Vec<Value>, Vec<String>)> {
    let Some(first) = rows.first() else {
        return Ok((Vec::new(), Vec::new()));
    };
    let closed = s_of(first, "slot_key");
    let into: Vec<String> = edges
        .iter()
        .filter(|(t, vf)| *t == closed && as_of.is_none_or(|a| a.is_empty() || vf.as_str() <= a))
        .map(|(t, _)| t.clone())
        .take(1)
        .collect();
    let edge = format!("SLOT:{closed}");
    let mut cand: Vec<Row> = sc.load_subject_facts(subject, pred)?;
    let objects: BTreeSet<String> = rows
        .iter()
        .filter_map(|r| row_str(r, "object_entity_id").map(str::to_string))
        .collect();
    for oe in &objects {
        cand.extend(sc.load_facts_by_object(pred, oe)?);
    }
    let mut order: Vec<String> = Vec::new();
    for r in &cand {
        let sk = s_of(r, "slot_key");
        if row_str(r, "supersedes") == Some(edge.as_str()) && sk != closed && !order.contains(&sk) {
            order.push(sk);
        }
    }
    let mut found: Vec<(String, Value)> = Vec::new();
    for sk in &order {
        let mut seen = BTreeSet::new();
        let slot_rows: Vec<Row> = cand
            .iter()
            .filter(|r| s_of(r, "slot_key") == *sk && seen.insert(s_of(r, "fact_id")))
            .cloned()
            .collect();
        let facts: Vec<FoldFact> = slot_rows.iter().map(to_fact).collect();
        let r = fold_one(&facts, as_of, &[])?;
        if r.status != RESOLVED {
            continue;
        }
        let Some(w) = r.winner.as_ref() else { continue };
        let who = if w.subject == subject {
            &w.object
        } else {
            &w.subject
        };
        found.push((
            w.valid_from.clone(),
            json!({"who": who, "qualifiers": quals_of_fact(w), "as_of": w.valid_from, "source": source_of(&slot_rows, &w.fact_id)}),
        ));
    }
    found.sort_by_dyn(|a, b| a.0.cmp(&b.0));
    Ok((found.into_iter().map(|(_, m)| m).collect(), into))
}

/// `"who owns X?"`: the slots where X is the OBJECT. A set predicate answers a SET; a decomposition beats single winners.
#[allow(clippy::too_many_lines)] // one function in the reference; kept whole
pub fn answer_via_object(sc: Scope<'_>, entity_id: &str, pred: &str, as_of: Option<&str>) -> Result<Value> {
    if is_multi(pred) {
        return answer_set(sc, entity_id, pred, as_of);
    }
    let slot_name = format!("?|{pred}|object={entity_id}");
    let rows = sc.load_facts_by_object(pred, entity_id)?;
    if rows.is_empty() {
        return Ok(json!({"slot": slot_name, "status": NO_EVIDENCE}));
    }
    let as_of = as_of.filter(|a| !a.is_empty());
    let mut order: Vec<String> = Vec::new();
    let mut slots: BTreeMap<String, Vec<&Row>> = BTreeMap::new();
    for r in &rows {
        let sk = s_of(r, "slot_key");
        if !slots.contains_key(&sk) {
            order.push(sk.clone());
        }
        slots.entry(sk).or_default().push(r);
    }
    let mut resolutions: Vec<(String, Resolution)> = Vec::new();
    for sk in &order {
        let facts: Vec<FoldFact> = slots[sk].iter().map(|r| to_fact(r)).collect();
        resolutions.push((sk.clone(), fold_one(&facts, as_of, &[])?));
    }
    let targets: BTreeSet<String> = edges_of(sc.store)?
        .into_iter()
        .filter(|(_, vf)| as_of.is_none_or(|a| vf.as_str() <= a))
        .map(|(t, _)| t)
        .collect();
    let first_quals = |sk: &str| -> Vec<String> {
        rows.iter()
            .find(|x| s_of(x, "slot_key") == sk)
            .map(quals_list)
            .unwrap_or_default()
    };
    if order.iter().any(|sk| targets.contains(sk)) {
        let mut qual: Vec<(&String, &Resolution)> = resolutions
            .iter()
            .filter(|(sk, r)| r.status == RESOLVED && !first_quals(sk).is_empty())
            .map(|(a, b)| (a, b))
            .collect();
        qual.sort_by_dyn(|a, b| {
            let (wa, wb) = (a.1.winner.as_ref(), b.1.winner.as_ref());
            wa.map(|w| &w.valid_from).cmp(&wb.map(|w| &w.valid_from))
        });
        let members: Vec<Value> = qual
            .iter()
            .filter_map(|(sk, r)| {
                let w = r.winner.as_ref()?;
                let q: Map<String, Value> = first_quals(sk)
                    .iter()
                    .filter_map(|q| q.split_once('=').map(|(a, b)| (a.to_string(), json!(b))))
                    .collect();
                Some(json!({"who": w.subject, "qualifiers": q, "as_of": w.valid_from, "source": source_of(&rows, &w.fact_id)}))
            })
            .collect();
        let into: Vec<&String> = targets.iter().filter(|t| slots.contains_key(*t)).collect();
        return Ok(
            json!({"slot": slot_name, "status": DECOMPOSED, "members": members, "decomposed_into": into}),
        );
    }
    let resolved: Vec<&(String, Resolution)> =
        resolutions.iter().filter(|(_, r)| r.status == RESOLVED).collect();
    if !resolved.is_empty() {
        let mut best = resolved[0];
        for c in &resolved[1..] {
            if c.1.winner.as_ref().map(|w| &w.valid_from) > best.1.winner.as_ref().map(|w| &w.valid_from) {
                best = c;
            }
        }
        let (sk, r) = best;
        let w = r
            .winner
            .clone()
            .ok_or_else(|| Error::new(ErrorCode::Internal, "RESOLVED without a winner"))?;
        let mut out = Map::new();
        out.insert("slot".into(), json!(sk));
        out.insert("status".into(), json!(RESOLVED));
        out.insert("answer".into(), json!(w.subject));
        out.insert("as_of".into(), json!(w.valid_from));
        out.insert(
            "why".into(),
            json!({"mode": w.assertion_mode, "fidelity": w.source_fidelity,
                   "edge": w.supersedes.as_deref().is_some_and(|s| !s.is_empty()),
                   "source": source_of(&rows, &w.fact_id),
                   "shadowed": r.shadowed.iter().map(|s| json!({"object": s.subject, "until": s.valid_from})).collect::<Vec<_>>()}),
        );
        if !r.conflicts.is_empty() {
            out.insert(
                "warning".into(),
                json!({"soft_contested": true,
                       "conflicting_evidence": r.conflicts.iter().map(|c| json!({"object": c.object, "mode": c.assertion_mode})).collect::<Vec<_>>()}),
            );
        }
        if let Some(lm) = loose_match(sc.store, &w.fact_id)? {
            out.insert("loose_match".into(), lm);
        }
        return Ok(Value::Object(out));
    }
    let decomposed: Vec<&(String, Resolution)> = resolutions
        .iter()
        .filter(|(_, r)| r.status == DECOMPOSED)
        .collect();
    if !decomposed.is_empty() {
        let pointer: BTreeSet<String> = decomposed
            .iter()
            .flat_map(|(_, r)| r.decomposed_into.iter().cloned())
            .collect();
        let mut members = Vec::new();
        for ps in &pointer {
            let subj = ps.split('|').next().unwrap_or_default();
            for row in sc.load_slot_facts(subj, pred)? {
                if row_str(&row, "object_entity_id") == Some(entity_id)
                    && !row.get("dismissed").and_then(Value::as_bool).unwrap_or(false)
                {
                    members.push(json!({"who": subj, "qualifiers": val(&row, "qualifiers_json"),
                                        "since": val(&row, "valid_from"), "source": val(&row, "source_doc")}));
                }
            }
        }
        return Ok(
            json!({"slot": slot_name, "status": DECOMPOSED, "decomposed_into": pointer, "members": members}),
        );
    }
    let contested: Vec<&Resolution> = resolutions
        .iter()
        .filter(|(_, r)| r.status == CONTESTED)
        .map(|(_, r)| r)
        .collect();
    if !contested.is_empty() {
        let sides: Vec<Value> = contested
            .iter()
            .flat_map(|c| c.sides.iter())
            .map(|s| json!({"object": s.object, "valid_from": s.valid_from, "source": source_of(&rows, &s.fact_id)}))
            .collect();
        return Ok(json!({"slot": slot_name, "status": CONTESTED, "sides": sides}));
    }
    Ok(json!({"slot": slot_name, "status": ONLY_EVIDENCE,
        "evidence": resolutions.iter().flat_map(|(_, r)| r.evidence.iter())
            .map(|e| json!({"object": e.object, "mode": e.assertion_mode})).collect::<Vec<_>>()}))
}

/// The arguments of [`answer_with_unconfirmed`] (`TKS.ask`).
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // the keyword arguments of `TKS.ask`
pub struct AskArgs {
    pub subject: String,
    pub predicate: String,
    pub as_of: Option<String>,
    pub via_object: bool,
    pub include_unconfirmed: bool,
    pub include_weak: bool,
    /// `doc=`: a document id, title words, or a LIST of those (the union); `null`, `""` and `[]` = every document.
    pub doc: Value,
    /// `include=` (`"doc"`, a list of names, or `Null`): the default decoration of an unconfirmed row is `"doc"`.
    pub include: Value,
    /// `compact=True`: drop every quote (`tks.quotes`).
    pub compact: bool,
    /// `include_history=True`: rows a newer document revision withdrew stay in `values` / `unconfirmed` (`docs/DOCUMENT_REVISIONS.md`).
    pub include_history: bool,
    /// `revision=` (with a `doc` naming one document): fold only what that revision stated (`tks.history.rows_at_revision`).
    pub revision: Value,
    /// the caller passed its own retriever (`retriever=rt`): `as_of` / a revision scope do not turn on `include_history` then
    pub retriever_given: bool,
}

impl AskArgs {
    #[must_use]
    pub fn new(subject: &str, predicate: &str) -> Self {
        Self {
            subject: subject.to_string(),
            predicate: predicate.to_string(),
            as_of: None,
            via_object: false,
            include_unconfirmed: true,
            include_weak: false,
            doc: Value::Null,
            include: Value::Null,
            compact: false,
            include_history: false,
            revision: Value::Null,
            retriever_given: false,
        }
    }
}

fn finish(mut v: Value, compact: bool) -> Value {
    if compact {
        compact_tree(&mut v);
    }
    v
}

/// Python's `repr` of a string (for the `note` of an ambiguous subject).
fn repr(s: &str) -> String {
    tks_core::pyval::py_repr_str(s)
}

/// `ask.answer_with_unconfirmed`: the single read entry point. Resolve the SUBJECT through the registry (`subject_resolution`; several
/// candidates give status `AMBIGUOUS_SUBJECT`), fold the CONFIRMED facts, list the unconfirmed staged facts alongside and every known
/// value of the slot (`values`, any predicate, either direction); when nothing is confirmed and nothing staged, up to 5 `related_rows`.
#[allow(clippy::too_many_lines)]
pub fn answer_with_unconfirmed(rt: &Retriever<'_>, a: &AskArgs) -> Result<Value> {
    parse_include(&a.include)?;
    let as_of = a.as_of.as_deref().filter(|s| !s.is_empty());
    // `revision`, or `doc` + `as_of`: the revision of one document (`tks.history.revision_scope`)
    let rev_scope = if !a.revision.is_null() || (tks_core::pyval::truthy(&a.doc) && as_of.is_some()) {
        crate::revscope::revision_scope(rt, &a.doc, &a.revision, as_of, !a.revision.is_null())?
    } else {
        None
    };
    if a.include_history || (!a.retriever_given && (as_of.is_some() || rev_scope.is_some())) {
        rt.include_history.set(true);
    }
    let res = resolve_subject(rt, &a.subject)?;
    let how = res.how.clone().unwrap_or_else(|| "as_given".to_string());
    let sres =
        |how: &str| json!({"surface": a.subject, "entity_id": res.entity_id, "name": res.name, "how": how});
    if res.status == "ambiguous" {
        let slot = if a.via_object {
            format!("?|{}|object=", a.predicate)
        } else {
            format!("{}|{}", a.subject, a.predicate)
        };
        let out = json!({"status": "AMBIGUOUS_SUBJECT", "slot": slot, "confirmed": false, "unconfirmed": [],
            "subject_resolution": sres("ambiguous"), "candidates": res.candidates,
            "note": format!("{} names {} entities; ask again with one entity_id", repr(&a.subject), res.candidates.len())});
        return Ok(finish(out, a.compact));
    }
    let key = res.entity_id.clone().unwrap_or_else(|| a.subject.clone());
    let docs: Option<BTreeSet<String>> = if !tks_core::pyval::truthy(&a.doc) {
        None
    } else if let Some(rs) = &rev_scope {
        Some(std::iter::once(rs.meta["doc_id"].as_str().unwrap_or("").to_string()).collect())
    } else {
        rt.catalog.resolve_spec(&a.doc)?
    };
    let sc = Scope {
        store: rt.store,
        docs: docs.as_ref(),
        ids: rev_scope.as_ref().filter(|_| docs.is_some()).map(|r| &r.ids),
    };
    let mut got = if a.via_object {
        answer_via_object(sc, &key, &a.predicate, as_of)?
    } else {
        answer(sc, &key, &a.predicate, as_of)?
    };
    let status = got["status"].as_str().unwrap_or_default().to_string();
    got["confirmed"] = json!(status != NO_EVIDENCE);
    got["subject_resolution"] = sres(&how);
    let recency = is_recency_first(&a.predicate) && !a.via_object;
    let mut rows: Vec<Map<String, Value>> = Vec::new();
    if a.include_unconfirmed {
        rows = retrieve::unconfirmed_for_slot(
            rt,
            &key,
            &a.predicate,
            a.via_object,
            as_of,
            a.include_weak,
            docs.as_ref(),
        )?;
        if let Some(rs) = &rev_scope {
            rows.retain(|r| rs.contains(r.get("fact_id").and_then(Value::as_str).unwrap_or("")));
        }
        let inc = if a.include.is_null() {
            json!("doc")
        } else {
            a.include.clone()
        };
        retrieve::decorate(rt, &mut rows, &inc)?;
        if recency {
            let mut keyed: Vec<(OrderKey, Map<String, Value>)> = rows
                .into_iter()
                .map(|r| (value_order_key(&value_entry(rt, &r, "unconfirmed")), r))
                .collect();
            keyed.sort_by_dyn(|x, y| y.0.cmp(&x.0));
            rows = keyed.into_iter().map(|(_, r)| r).collect();
        }
        got["unconfirmed"] = Value::Array(rows.iter().cloned().map(Value::Object).collect());
        if !rows.is_empty() && status == NO_EVIDENCE {
            got["note"] = json!("no confirmed evidence; unconfirmed (staged) facts exist, see `unconfirmed`");
        }
    }
    let unconf: Vec<Map<String, Value>> = got
        .get("unconfirmed")
        .and_then(Value::as_array)
        .map(|v| v.iter().filter_map(|x| x.as_object().cloned()).collect())
        .unwrap_or_default();
    if recency {
        let view = slot_view(rt, sc, &key, &a.predicate, as_of, &unconf)?;
        got["values"] = view.get("values").cloned().unwrap_or(Value::Null);
        if let Some(Value::Object(w)) = view.get("warning")
            && status == RESOLVED
        {
            let mut merged = match got.get("warning") {
                Some(Value::Object(m)) => m.clone(),
                _ => Map::new(),
            };
            for (k, v) in w {
                merged.insert(k.clone(), v.clone());
            }
            got["warning"] = Value::Object(merged);
        }
    } else {
        let vals = slot_values_any(
            rt,
            sc,
            &SlotQuery {
                subject: &key,
                pred: &a.predicate,
                via_object: a.via_object,
                as_of,
                limit: 200,
            },
            &unconf,
        )?;
        got["values"] = Value::Array(vals.into_iter().map(Value::Object).collect());
    }
    if rt.rev.active && rev_scope.is_none() {
        // the answer rests on a statement that a newer revision of its document no longer makes
        let wd: Option<i64> = got.get("values").and_then(Value::as_array).and_then(|vs| {
            vs.iter()
                .filter(|e| {
                    matches!(
                        e.get("role").and_then(Value::as_str),
                        Some("current" | "contested")
                    )
                })
                .filter(|e| {
                    e.get("withdrawn_in_revision")
                        .and_then(Value::as_i64)
                        .is_some_and(|w| w != 0)
                })
                .filter(|e| as_of.is_none_or(|ao| withdrawn_by(rt.store, e, ao)))
                .filter_map(|e| e.get("withdrawn_in_revision").and_then(Value::as_i64))
                .max()
        });
        if let Some(w) = wd {
            let mut warn = match got.get("warning") {
                Some(Value::Object(m)) => m.clone(),
                _ => Map::new(),
            };
            warn.insert("withdrawn_in_revision".into(), json!(w));
            warn.insert(
                "withdrawn_reason".into(),
                json!("the current revision of the source document no longer states it; it stays the last known value until something supersedes it"),
            );
            got["warning"] = Value::Object(warn);
        }
    }
    if (status == NO_EVIDENCE || status == ONLY_EVIDENCE)
        && got
            .get("values")
            .and_then(Value::as_array)
            .is_some_and(|v| !v.is_empty())
    {
        // EV-4: the fold decided nothing, but the slot holds values: say how many and the newest
        let vals: Vec<Map<String, Value>> = got["values"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_object().cloned())
            .collect();
        got["headline"] = retrieve::values_headline(&vals, &a.predicate).map_or(Value::Null, Value::String);
    }
    if a.include_unconfirmed && status == NO_EVIDENCE && rows.is_empty() {
        let surface = res
            .name
            .clone()
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| a.subject.clone());
        let rel = related_rows(rt, &surface, &a.predicate, 5, docs.as_ref())?;
        if !rel.is_empty() {
            got["related_rows"] = Value::Array(rel);
            got["related_rows_note"] = json!(
                "search hits that mention the subject and the predicate word; they are NOT an answer to this slot"
            );
        }
    }
    if let Some(d) = &docs {
        got["doc_scope"] = json!({"doc": a.doc, "documents": d.iter().collect::<Vec<_>>()});
    }
    if let Some(rs) = rev_scope {
        got["revision_scope"] = Value::Object(rs.meta);
    }
    Ok(finish(got, a.compact))
}

/// `_withdrawn_by(store, entry, as_of)`: was the revision that withdrew this value already there on `as_of`?
fn withdrawn_by(store: &dyn Store, entry: &Value, as_of: &str) -> bool {
    let src = entry.get("source_doc").and_then(Value::as_str);
    let mut did = doccat::doc_key(src);
    if crate::revisions::doc_row(store, &did).ok().flatten().is_none() {
        did = store
            .query(
                "SELECT doc_id FROM documents WHERE file=? ORDER BY doc_id",
                &[json!(src)],
            )
            .ok()
            .and_then(|r| r.first().and_then(|x| row_str(x, "doc_id").map(str::to_string)))
            .unwrap_or_default();
    }
    if did.is_empty() {
        return false;
    }
    let w = entry
        .get("withdrawn_in_revision")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    crate::revisions::anchor_of(store, &did, w, None)
        .ok()
        .flatten()
        .is_some_and(|d| !d.is_empty() && d.chars().take(10).collect::<String>().as_str() <= as_of)
}
