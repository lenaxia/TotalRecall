//! What each open review item BLOCKS (port of `tks/review_bound.py`, docs/DECISIONS.md RB-1..RB-6): the bounded daily review.
//!
//! An open review item is a registry group of the clarification queue (tks-triage) or a commitment correction waiting for a person
//! (the `commitment_fix` review queue). It BLOCKS an answer when some answer the person could give changes what one of the answer
//! surfaces says today: `asks` (the reader's asks), `slot` (a current slot value of a known entity), `owner` (an open record's owner),
//! `page` (the top sections of a known entity's page), `query` (a logged read query). Everything else is DORMANT; a dormant item
//! with no new evidence for `dormant_days` is EXPIRED; a correction whose record already holds every value it proposes is SETTLED.

use crate::Result;
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use tks_core::CollectBTree;
use tks_core::SortDyn;
use tks_engine::read::Retriever;
use tks_ontology::fold::{CONTESTED, Fact as FoldFact, RESOLVED};
use tks_store::{Row, Store, row_str};
use tks_triage::{Group, State};
use tks_workspace::Workspace;

/// The answer surfaces, in their display order.
pub const SURFACES: [&str; 5] = ["asks", "slot", "owner", "page", "query"];
/// The top sections of an entity page an answer can change.
pub const PAGE_SECTIONS: [&str; 6] = [
    "decisions",
    "relations",
    "actions",
    "decision_records",
    "risks",
    "timeline",
];
/// The target "a new entity" of a group answer.
pub const NEW: &str = "~new";
/// Held facts listed on a pack question.
pub const HELD_SHOWN: usize = 10;

/// One thing an item blocks: `(surface, ref)`.
pub type Block = (String, String);

fn s<'a>(r: &'a Row, k: &str) -> Option<&'a str> {
    row_str(r, k).filter(|x| !x.is_empty())
}

fn ref_cutoff(dates: &BTreeMap<String, String>, days: i64) -> String {
    let Some(newest) = dates.values().max().filter(|d| !d.is_empty()) else {
        return String::new();
    };
    let day: String = newest.chars().take(10).collect();
    chrono::NaiveDate::parse_from_str(&day, "%Y-%m-%d")
        .map(|d| (d - chrono::Duration::days(days)).format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

struct Page {
    ids: BTreeSet<String>,
    truncated: BTreeSet<String>,
    oldest: BTreeMap<String, String>,
}

/// A comparable slot answer (`slot_value`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotValue {
    /// a resolved winner
    R(String),
    /// contested: every side
    C(BTreeSet<String>),
    /// the live members of a set slot (or the object-directed winners)
    S(BTreeSet<String>),
}

/// Today's answer surfaces, computed once per assessment (lazily where they are costly: entity pages, slot folds).
pub struct Answers<'a> {
    pub store: &'a dyn Store,
    pub ws: &'a Workspace,
    pub rt: &'a Retriever<'a>,
    pub reader: Option<String>,
    pub entities: BTreeSet<String>,
    pub rows: BTreeMap<String, Row>,
    /// `rec_id` -> (head of its ask, shown by default)
    pub ask_of: HashMap<String, (String, bool)>,
    pub hits: BTreeMap<String, usize>,
    pub gate: Option<tks_triage::promote_gate::Gate<'a>>,
    pages: RefCell<HashMap<String, std::rc::Rc<Page>>>,
    slots: RefCell<HashMap<(String, String, String), Vec<FoldFact>>>,
    types: BTreeMap<String, String>,
}

impl std::fmt::Debug for Answers<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Answers")
            .field("reader", &self.reader)
            .finish_non_exhaustive()
    }
}

fn is_multi(p: &str) -> bool {
    tks_ontology::predicate(p).is_some_and(|x| x.cardinality == tks_ontology::Cardinality::Multi)
}

impl<'a> Answers<'a> {
    /// The answer surfaces of `store` (`rt` over the same store).
    pub fn new(store: &'a dyn Store, ws: &'a Workspace, rt: &'a Retriever<'a>) -> Result<Self> {
        let adr = rt.addressees();
        let reader = if adr.active() {
            adr.owner_id().map(str::to_string)
        } else {
            None
        };
        let mut types = BTreeMap::new();
        let mut entities = BTreeSet::new();
        for r in store.query("SELECT entity_id, type_id FROM entities ORDER BY entity_id", &[])? {
            let e = row_str(&r, "entity_id").unwrap_or("").to_string();
            types.insert(e.clone(), row_str(&r, "type_id").unwrap_or("").to_string());
            entities.insert(e);
        }
        let mut rows = BTreeMap::new();
        if store.has_table("commitments")? {
            let gone = store.withdrawn_ids("commitment")?;
            for r in tks_commitment_fix::ops::rows(store)? {
                let id = row_str(&r, "rec_id").unwrap_or("").to_string();
                if !gone.contains(&id) {
                    rows.insert(id, r);
                }
            }
        }
        let mut ask_of = HashMap::new();
        if reader.is_some() {
            let today = ws.today();
            let mut cursor = Value::Null;
            loop {
                let mut args = Map::new();
                for k in ["include_done", "include_stale", "include_own"] {
                    args.insert(k.into(), json!(true));
                }
                args.insert("limit".into(), json!(200));
                args.insert("cursor".into(), cursor.clone());
                args.insert("max_bytes".into(), json!(tks_asks::my_asks::MAX_BYTES));
                let res = tks_asks::view::commitments_asks(rt, &today, &args)?;
                for a in res.get("asks").and_then(Value::as_array).into_iter().flatten() {
                    let band = a.get("band").and_then(Value::as_str).unwrap_or("");
                    let shown = band != "done"
                        && band != "stale"
                        && a.get("role").and_then(Value::as_str) != Some("own");
                    let head = a.get("rec_id").and_then(Value::as_str).unwrap_or("").to_string();
                    let mut ids = vec![head.clone()];
                    ids.extend(
                        a.get("copies")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .map(str::to_string),
                    );
                    for rid in ids {
                        ask_of.insert(rid, (head.clone(), shown));
                    }
                }
                cursor = res.get("next_cursor").cloned().unwrap_or(Value::Null);
                if !tks_core::pyval::truthy(&cursor) {
                    break;
                }
            }
        }
        let hits = tks_triage::backlog::query_hits(Some(&ws.corpus_out().join("query_log.jsonl")));
        let gate = tks_triage::gate_for(store, Some(&ws.corpus_dir));
        Ok(Self {
            store,
            ws,
            rt,
            reader,
            entities,
            rows,
            ask_of,
            hits,
            gate,
            pages: RefCell::new(HashMap::new()),
            slots: RefCell::new(HashMap::new()),
            types,
        })
    }

    /// An open record the default views show (not hidden as a duplicate, stale or noise).
    #[must_use]
    pub fn visible(&self, r: Option<&Row>, status: Option<&str>, hide: bool) -> bool {
        let Some(r) = r else { return false };
        if hide {
            return false;
        }
        let st = status.or_else(|| row_str(r, "status")).unwrap_or("");
        tks_commitment_fix::OPEN.contains(&st)
            && tks_commitment_fix::hidden_reason(row_str(r, "flags")).is_none()
    }

    fn page(&self, eid: &str) -> std::rc::Rc<Page> {
        if let Some(p) = self.pages.borrow().get(eid) {
            return std::rc::Rc::clone(p);
        }
        let mut kw = Map::new();
        kw.insert("entity_id".into(), json!(eid));
        let p = tks_history::entities_get(self.rt, &kw).unwrap_or(Value::Null);
        let mut ids = BTreeSet::new();
        let mut oldest: BTreeMap<String, String> = BTreeMap::new();
        let truncated: BTreeSet<String> = p
            .get("truncated")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        for sec in PAGE_SECTIONS {
            for x in p.get(sec).and_then(Value::as_array).into_iter().flatten() {
                let Some(o) = x.as_object() else { continue };
                for k in ["rec_id", "fact_id"] {
                    if let Some(v) = o.get(k).and_then(Value::as_str).filter(|v| !v.is_empty()) {
                        ids.insert(v.to_string());
                    }
                }
                let d: String = ["observed_at", "doc_date", "valid_from"]
                    .iter()
                    .find_map(|k| o.get(*k).and_then(Value::as_str).filter(|v| !v.is_empty()))
                    .unwrap_or("")
                    .chars()
                    .take(10)
                    .collect();
                if !d.is_empty() && oldest.get(sec).is_none_or(|cur| d < *cur) {
                    oldest.insert(sec.to_string(), d);
                }
            }
        }
        let page = std::rc::Rc::new(Page {
            ids,
            truncated,
            oldest,
        });
        self.pages
            .borrow_mut()
            .insert(eid.to_string(), std::rc::Rc::clone(&page));
        page
    }

    fn on_page(&self, eid: Option<&str>, rec_id: &str) -> bool {
        eid.is_some_and(|e| !e.is_empty() && self.entities.contains(e) && self.page(e).ids.contains(rec_id))
    }

    /// A record newly bound to `eid` enters its page: its section is not cut, or it is at least as recent as the oldest row the cut
    /// section still shows.
    fn would_enter(&self, eid: &str, r: &Row) -> bool {
        if !self.entities.contains(eid) {
            return false;
        }
        let p = self.page(eid);
        let sec = match row_str(r, "kind") {
            Some("decision") => "decision_records",
            Some("risk" | "blocker") => "risks",
            _ => "actions",
        };
        if !p.truncated.contains(sec) {
            return true;
        }
        let obs: String = row_str(r, "observed_at").unwrap_or("").chars().take(10).collect();
        obs >= p.oldest.get(sec).cloned().unwrap_or_default()
    }

    fn slot_rows(&self, side: &str, eid: &str, predicate: &str) -> Result<Vec<FoldFact>> {
        let k = (side.to_string(), eid.to_string(), predicate.to_string());
        if let Some(v) = self.slots.borrow().get(&k) {
            return Ok(v.clone());
        }
        let mut rows = if side == "s" {
            if is_multi(predicate) {
                self.store.load_subject_facts(eid, predicate)?
            } else {
                self.store.load_slot_facts(eid, predicate, &[])?
            }
        } else {
            self.store.load_facts_by_object(predicate, eid)?
        };
        tks_engine::readproj::facts(self.store, &mut rows)?;
        let facts: Vec<FoldFact> = rows.iter().map(tks_engine::ask::to_fact).collect();
        self.slots.borrow_mut().insert(k, facts.clone());
        Ok(facts)
    }

    fn type_of(&self, eid: &str) -> Option<&str> {
        self.types.get(eid).map(String::as_str)
    }
}

/// The answer of a slot as a comparable value (`slot_value`); `side` `s`: the subject's slot, `o`: the object-directed answer.
#[must_use]
pub fn slot_value(facts: &[FoldFact], side: &str, predicate: &str) -> Option<SlotValue> {
    if facts.is_empty() {
        return None;
    }
    if is_multi(predicate) {
        let res = tks_ontology::fold::resolve_set_slot(facts);
        let vals: BTreeSet<String> = res
            .shadowed
            .iter()
            .chain(res.winner.iter())
            .filter(|f| !f.dismissed)
            .map(|f| {
                if side == "o" {
                    f.subject.clone()
                } else {
                    f.object.clone()
                }
            })
            .collect();
        return (!vals.is_empty()).then_some(SlotValue::S(vals));
    }
    if side == "o" {
        let mut by: BTreeMap<String, Vec<FoldFact>> = BTreeMap::new();
        for f in facts {
            by.entry(format!("{}|{}", f.subject, f.qualifiers.join("|")))
                .or_default()
                .push(f.clone());
        }
        let vals: BTreeSet<String> = by
            .values()
            .filter_map(|fs| tks_ontology::fold::resolve_slot(fs, &[]).ok())
            .filter(|r| r.status == RESOLVED)
            .filter_map(|r| r.winner.map(|w| w.subject))
            .collect();
        return (!vals.is_empty()).then_some(SlotValue::S(vals));
    }
    let res = tks_ontology::fold::resolve_slot(facts, &[]).ok()?;
    if res.status == RESOLVED {
        return res.winner.map(|w| SlotValue::R(w.object));
    }
    if res.status == CONTESTED {
        return Some(SlotValue::C(res.sides.iter().map(|f| f.object.clone()).collect()));
    }
    None
}

/// A staged row `extract promote` moves once its endpoints resolve: not dismissed, not date text, not a dodge, not held by a flag.
fn promotable(r: &Row, dismissed: &BTreeSet<String>) -> bool {
    let fl = row_str(r, "flags").unwrap_or("");
    if row_str(r, "claim_key").is_some_and(|c| dismissed.contains(c))
        || fl.contains(tks_validate::extract::FLAG_DATE_UNRESOLVED)
        || fl.contains(tks_validate::extract::FLAG_DODGE)
    {
        return false;
    }
    !tks_validate::extract::HOLD_FLAGS.iter().any(|h| fl.contains(h))
}

fn as_fact(r: &Row, subj: &str, obj: &str) -> FoldFact {
    let quals: Vec<String> = row_str(r, "qualifiers_json")
        .and_then(|t| serde_json::from_str::<Vec<String>>(t).ok())
        .unwrap_or_default();
    FoldFact {
        fact_id: row_str(r, "fact_id").unwrap_or("").to_string(),
        subject: subj.to_string(),
        predicate: row_str(r, "predicate").unwrap_or("").to_string(),
        qualifiers: quals,
        object: obj.to_string(),
        valid_from: row_str(r, "valid_from").unwrap_or("").to_string(),
        assertion_mode: row_str(r, "assertion_mode").unwrap_or("").to_string(),
        source_fidelity: row_str(r, "source_fidelity").unwrap_or("").to_string(),
        supersedes: row_str(r, "supersedes").map(str::to_string),
        slot_key: String::new(),
        dismissed: false,
        observed_at: row_str(r, "observed_at").unwrap_or("").to_string(),
    }
}

/// The type a candidate binding reads: a known entity's, else the type the answer would give a new entity.
struct TypeReg<'x> {
    a: &'x Answers<'x>,
    new_type: Option<&'x str>,
}

impl tks_ontology::EntityRegistry for TypeReg<'_> {
    fn resolve_entity(&self, surface: &str) -> Option<String> {
        self.entity_type(surface)
    }
    fn entity_type(&self, entity_id: &str) -> Option<String> {
        self.a.type_of(entity_id).or(self.new_type).map(str::to_string)
    }
    fn entity(&self, _entity_id: &str) -> Option<tks_ontology::EntityRecord> {
        None
    }
    fn aliases_of(&self, _entity_id: &str) -> Vec<String> {
        Vec::new()
    }
    fn ignore_surfaces_list(&self) -> Vec<String> {
        Vec::new()
    }
    fn lookup_alias(&self, _surface: &str) -> Option<String> {
        None
    }
}

/// One staged row a promotion would confirm: `(row, subject id, object id)`.
pub type Ready<'r> = (&'r Row, String, Option<String>);

#[allow(clippy::too_many_arguments, clippy::many_single_char_names)] // `promotions` of the reference, its argument names
/// What `extract promote` would do after the group is bound to `t` (an entity id or [`NEW`], of type `new_type`): the rows it
/// confirms and `{fact id: held reason}` of the rows the promotion gate holds. `known_only`: only rows with a known endpoint.
pub fn promotions<'r>(
    a: &Answers<'_>,
    st: &State,
    g: &Group,
    staged: &'r BTreeMap<String, Row>,
    dismissed: &BTreeSet<String>,
    t: &str,
    new_type: Option<&str>,
    known_only: bool,
) -> Result<(Vec<Ready<'r>>, BTreeMap<String, String>)> {
    let keys: BTreeSet<&str> = g.keys.iter().map(String::as_str).collect();
    let tid = if t == NEW {
        format!("{NEW}:{}", g.gid)
    } else {
        t.to_string()
    };
    let key_of = tks_triage::key_of;
    let mut ready: Vec<Ready<'r>> = Vec::new();
    for fid in &g.facts {
        let Some(r) = staged.get(fid) else { continue };
        let u_ok = st
            .fact_u
            .get(fid)
            .is_none_or(|u| u.iter().all(|k| keys.contains(k.as_str())));
        if !u_ok || !promotable(r, dismissed) {
            continue;
        }
        let sid = if let Some(x) = s(r, "subject_entity_id") {
            Some(x.to_string())
        } else {
            let ss = s(r, "subject_surface").or_else(|| s(r, "subject")).unwrap_or("");
            keys.contains(key_of(ss).as_str()).then(|| tid.clone())
        };
        let ent_obj = s(r, "object_surface").is_some();
        let oid = if ent_obj {
            match s(r, "object_entity_id") {
                Some(x) => Some(x.to_string()),
                None => keys
                    .contains(key_of(s(r, "object_surface").unwrap_or("")).as_str())
                    .then(|| tid.clone()),
            }
        } else {
            None
        };
        let Some(sid) = sid else { continue };
        if ent_obj && oid.is_none() {
            continue;
        }
        if known_only
            && ![Some(&sid), oid.as_ref()]
                .iter()
                .flatten()
                .any(|e| a.entities.contains(*e))
        {
            continue;
        }
        let typed = |e: &str| a.entities.contains(e) || (new_type.is_some() && e == tid);
        let reg = TypeReg { a, new_type };
        let conflicts = tks_validate::extract::type_conflicts(
            row_str(r, "predicate").unwrap_or(""),
            typed(&sid).then_some(sid.as_str()),
            oid.as_deref().filter(|o| typed(o)),
            &reg,
        )
        .unwrap_or_default();
        if !conflicts.is_empty() {
            continue;
        }
        ready.push((r, sid, if ent_obj { oid } else { None }));
    }
    let held = match &a.gate {
        Some(g) => {
            let b: Vec<tks_triage::promote_gate::Bound<'_>> = ready
                .iter()
                .map(|(r, s2, o)| (*r, s2.clone(), o.clone()))
                .collect();
            tks_triage::promote_gate::gate_pass(g, &b)?
        }
        None => BTreeMap::new(),
    };
    let ok = ready
        .into_iter()
        .filter(|(r, _, _)| !held.contains_key(row_str(r, "fact_id").unwrap_or("")))
        .collect();
    Ok((ok, held))
}

/// The answers a person could give a group that bind it: a new entity, and an alias of each suggestion of the band
/// `possible_variant` or better.
fn targets(a: &Answers<'_>, st: &State, g: &Group) -> Result<Vec<String>> {
    let mut out = vec![NEW.to_string()];
    for sg in tks_triage::evidence::suggest(a.store, st, g, 3)? {
        if let Some(e) = sg.entity_id.filter(|_| sg.score >= tks_candidates::POSSIBLE)
            && !out.contains(&e)
        {
            out.push(e);
        }
    }
    Ok(out)
}

/// The answers a group blocks, under `target` (and `new_type`), else under any plausible target.
pub fn group_blocks(
    a: &Answers<'_>,
    st: &State,
    g: &Group,
    staged: &BTreeMap<String, Row>,
    dismissed: &BTreeSet<String>,
    target: Option<(&str, Option<&str>)>,
) -> Result<BTreeSet<Block>> {
    let (tlist, new_type) = match target {
        Some((t, nt)) => (vec![t.to_string()], nt),
        None => (targets(a, st, g)?, None),
    };
    let mut out = BTreeSet::new();
    for t in &tlist {
        let mut add: BTreeMap<(String, String, String), Vec<FoldFact>> = BTreeMap::new();
        for (r, sid, oid) in promotions(a, st, g, staged, dismissed, t, new_type, true)?.0 {
            let p = row_str(r, "predicate").unwrap_or("").to_string();
            let obj = oid
                .clone()
                .unwrap_or_else(|| row_str(r, "object").unwrap_or("").to_string());
            let f = as_fact(r, &sid, &obj);
            if a.entities.contains(&sid) {
                add.entry(("s".into(), sid.clone(), p.clone()))
                    .or_default()
                    .push(f.clone());
            }
            if let Some(o) = oid.as_ref().filter(|o| a.entities.contains(*o)) {
                add.entry(("o".into(), o.clone(), p.clone())).or_default().push(f);
            }
        }
        for ((side, eid, p), fs) in add {
            let cur = a.slot_rows(&side, &eid, &p)?;
            let mut all = cur.clone();
            all.extend(fs);
            if slot_value(&all, &side, &p) != slot_value(&cur, &side, &p) {
                out.insert((
                    "slot".into(),
                    if side == "s" {
                        format!("{eid}|{p}")
                    } else {
                        format!("?|{p}|{eid}")
                    },
                ));
            }
        }
        for rid in &g.owners {
            let r = a.rows.get(rid);
            if a.visible(r, None, false) && a.entities.contains(t) {
                out.insert(("owner".into(), rid.clone()));
                if a.reader.as_deref() == Some(t.as_str())
                    && r.and_then(|r| row_str(r, "kind")) == Some("action")
                {
                    let head = a.ask_of.get(rid).map_or_else(|| rid.clone(), |x| x.0.clone());
                    out.insert(("asks".into(), head));
                }
            }
        }
        for rid in &g.subjects {
            let r = a.rows.get(rid);
            if a.visible(r, None, false) && a.entities.contains(t) && r.is_some_and(|r| a.would_enter(t, r)) {
                out.insert(("page".into(), t.clone()));
            }
        }
    }
    if !a.hits.is_empty() && g.payoff_parts.query > 0 {
        out.insert(("query".into(), g.head.clone()));
    }
    Ok(out)
}

#[allow(clippy::many_single_char_names)] // the reference's argument names
/// `{confirms, held, held_by, held_facts}`: what the answer `t` would confirm and what the gate would hold, with why.
pub fn confirm_effect(
    a: &Answers<'_>,
    st: &State,
    g: &Group,
    staged: &BTreeMap<String, Row>,
    dismissed: &BTreeSet<String>,
    t: &str,
    new_type: Option<&str>,
) -> Result<Value> {
    let (ok, held) = promotions(a, st, g, staged, dismissed, t, new_type, false)?;
    let mut shown = Vec::new();
    for (fid, why) in held.iter().take(HELD_SHOWN) {
        let r = &staged[fid];
        let q: String = tks_triage::promote_gate::quote(r).chars().take(300).collect();
        shown.push(
            json!({"fact_id": fid, "subject": s(r, "subject_surface").or_else(|| row_str(r, "subject")),
                          "predicate": row_str(r, "predicate"),
                          "object": s(r, "object_surface").or_else(|| row_str(r, "object")),
                          "reason": why.strip_prefix(tks_triage::promote_gate::HELD).unwrap_or(why),
                          "quote": if q.is_empty() { Value::Null } else { json!(q) }}),
        );
    }
    let by = tks_triage::promote_gate::summary(held.values().map(|x| Some(x.as_str())));
    Ok(json!({"confirms": ok.len(), "held": held.len(), "held_by": by, "held_facts": shown}))
}

fn col(k: &str) -> &str {
    if k == "owner" { "owner_surface" } else { k }
}

fn none_if_empty(v: Option<&Value>) -> Option<Value> {
    v.filter(|x| tks_core::pyval::truthy(x)).cloned()
}

/// The record already holds every value the correction proposes (a rule applied it since the review).
#[must_use]
pub fn held_already(r: &Row, q: &Value) -> bool {
    let prop: Vec<(&String, &Value)> = q
        .get("proposed")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(k, _)| k.as_str() != "addressee")
        .collect();
    !prop.is_empty()
        && prop
            .iter()
            .all(|(k, v)| none_if_empty(r.get(col(k))) == none_if_empty(Some(v)))
}

/// The answers a commitment correction blocks under its proposed fix (`a`); hiding the record when no fix is proposed.
pub fn correction_blocks(a: &Answers<'_>, q: &Value) -> Result<BTreeSet<Block>> {
    let rid = q.get("rec_id").and_then(Value::as_str).unwrap_or("");
    let Some(r) = a.rows.get(rid) else {
        return Ok(BTreeSet::new());
    };
    let proposed = q
        .get("proposed")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let prop: Map<String, Value> = proposed
        .iter()
        .filter(|(k, v)| k.as_str() != "addressee" && none_if_empty(r.get(col(k))) != none_if_empty(Some(v)))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if !proposed.is_empty() && prop.is_empty() {
        return Ok(BTreeSet::new());
    }
    let hide = prop.is_empty();
    let new_owner = match prop
        .get("owner")
        .and_then(Value::as_str)
        .filter(|x| !x.is_empty())
    {
        Some(o) => a.store.resolve_entity(o)?,
        None => None,
    };
    let before = a.visible(Some(r), None, false);
    let after = a.visible(Some(r), prop.get("status").and_then(Value::as_str), hide);
    let mut out = BTreeSet::new();
    let ask = a.ask_of.get(rid);
    let kind = prop
        .get("kind")
        .and_then(Value::as_str)
        .or_else(|| row_str(r, "kind"));
    if let Some((head, shown)) = ask.filter(|(_, sh)| *sh || after) {
        let _ = shown;
        out.insert(("asks".into(), head.clone()));
    } else if a.reader.is_some()
        && after
        && kind == Some("action")
        && new_owner.is_some()
        && new_owner == a.reader
    {
        out.insert(("asks".into(), rid.to_string()));
    }
    if prop.contains_key("owner") && (before || after) {
        out.insert(("owner".into(), rid.to_string()));
    }
    let mut eids: BTreeSet<Option<String>> = BTreeSet::new();
    eids.insert(row_str(r, "owner_entity_id").map(str::to_string));
    eids.insert(row_str(r, "subject_entity_id").map(str::to_string));
    eids.insert(if ask.is_some() { a.reader.clone() } else { None });
    for e in eids.into_iter().flatten() {
        if a.on_page(Some(&e), rid) {
            out.insert(("page".into(), e));
        }
    }
    if let Some(no) = new_owner.as_ref().filter(|no| a.entities.contains(*no))
        && after
        && !a.on_page(Some(no), rid)
        && a.would_enter(no, r)
    {
        out.insert(("page".into(), no.clone()));
    }
    Ok(out)
}

/// `{settles, changes, by}`.
#[must_use]
pub fn effect(blocks: &BTreeSet<Block>, settles: usize) -> Value {
    let mut by = Map::new();
    for sf in SURFACES {
        let n = blocks.iter().filter(|b| b.0 == sf).count();
        if n > 0 {
            by.insert(sf.into(), json!(n));
        }
    }
    json!({"settles": settles, "changes": blocks.len(), "by": by})
}

/// `'settles 3 items, changes 2 answers (my asks 1, owners 1)'`.
#[must_use]
pub fn effect_text(e: &Value) -> String {
    let name = |k: &str| match k {
        "asks" => "my asks",
        "slot" => "slot values",
        "owner" => "owners",
        "page" => "entity pages",
        _ => "logged queries",
    };
    let bits: Vec<String> = e["by"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| format!("{} {v}", name(k)))
        .collect();
    let st = e["settles"].as_u64().unwrap_or(0);
    let ch = e["changes"].as_u64().unwrap_or(0);
    format!(
        "settles {st} item{}, changes {ch} answer{}{}",
        if st == 1 { "" } else { "s" },
        if ch == 1 { "" } else { "s" },
        if bits.is_empty() {
            String::new()
        } else {
            format!(" ({})", bits.join(", "))
        }
    )
}

/// `'Accepting will confirm 5 facts; 2 held: restates 1, item 1 (h shows them).'` (PG-3).
#[must_use]
pub fn confirm_text(c: &Value) -> String {
    let n = c["confirms"].as_u64().unwrap_or(0);
    let m = c["held"].as_u64().unwrap_or(0);
    let mut out = format!("Accepting will confirm {n} fact{}", if n == 1 { "" } else { "s" });
    if m > 0 {
        let mut by: Vec<(String, u64)> = c["held_by"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), v.as_u64().unwrap_or(0)))
            .collect();
        by.sort_by_dyn(|x, y| y.1.cmp(&x.1).then_with(|| x.0.cmp(&y.0)));
        let parts: Vec<String> = by.iter().map(|(k, v)| format!("{k} {v}")).collect();
        let _ = write!(out, "; {m} held: {} (h shows them)", parts.join(", "));
    }
    out + "."
}

/// The open corrections ONE answer settles together: records of one ask (same normalised text or quote, transitively) that propose
/// the same fix. Groups in first-occurrence order.
#[must_use]
pub fn collapse_corrections(a: &Answers<'_>, items: &[Value]) -> Vec<Vec<Value>> {
    fn find(p: &mut HashMap<String, String>, x: &str) -> String {
        p.entry(x.to_string()).or_insert_with(|| x.to_string());
        let mut cur = x.to_string();
        loop {
            let nxt = p[&cur].clone();
            if nxt == cur {
                return cur;
            }
            let gp = p[&nxt].clone();
            p.insert(cur.clone(), gp.clone());
            cur = gp;
        }
    }
    let mut parent: HashMap<String, String> = HashMap::new();
    let mut seen: HashMap<(char, String), String> = HashMap::new();
    for q in items {
        let rid = q["rec_id"].as_str().unwrap_or("").to_string();
        let empty = Row::new();
        let r = a.rows.get(&rid).unwrap_or(&empty);
        find(&mut parent, &rid);
        for (tag, field) in [('t', "text"), ('q', "quote")] {
            let k = tks_textnorm::loose_key(row_str(r, field).unwrap_or(""), false);
            if k.is_empty() {
                continue;
            }
            match seen.get(&(tag, k.clone())) {
                Some(other) => {
                    let (ra, rb) = (find(&mut parent, other), find(&mut parent, &rid));
                    if ra != rb {
                        let (hi, lo) = if ra > rb { (ra, rb) } else { (rb, ra) };
                        parent.insert(hi, lo);
                    }
                }
                None => {
                    seen.insert((tag, k), rid.clone());
                }
            }
        }
    }
    let mut order: Vec<(String, String)> = Vec::new();
    let mut groups: HashMap<(String, String), Vec<Value>> = HashMap::new();
    for q in items {
        let rid = q["rec_id"].as_str().unwrap_or("");
        let key = (
            find(&mut parent, rid),
            // `q.get("proposed") or {}`: every falsy value is `{}` (CJ-7)
            tks_store::pyjson::dumps_sorted(
                &q.get("proposed")
                    .filter(|v| tks_core::pyval::truthy(v))
                    .cloned()
                    .unwrap_or_else(|| json!({})),
            ),
        );
        if !groups.contains_key(&key) {
            order.push(key.clone());
        }
        groups.entry(key).or_default().push(q.clone());
    }
    order.into_iter().filter_map(|k| groups.remove(&k)).collect()
}

/// One assessed review item.
#[derive(Debug, Clone)]
pub struct Item {
    pub key: String,
    /// `entity` | `commitment`
    pub kind: &'static str,
    /// the group index (entity) or the correction (commitment)
    pub group: Option<usize>,
    pub correction: Option<Value>,
    pub members: Vec<String>,
    pub blocks: Vec<Block>,
    pub effect: Value,
    pub payoff: f64,
    pub newest: String,
    pub order: usize,
    pub settled: bool,
    pub dormant: bool,
    /// why a dormant item is dormant (DN-V, debt4-fix D4F-7): [`BLOCKS_NOTHING`] (its answer changes nothing you read) or
    /// [`REFERENCE`] (DN-1: a name only one design document uses); `None` for an item that blocks
    pub dormant_reason: Option<&'static str>,
    pub tier: u8,
    pub expired: bool,
}

/// [`Item::dormant_reason`]: the answer would change nothing a default view shows.
pub const BLOCKS_NOTHING: &str = "blocks_nothing";
/// [`Item::dormant_reason`]: a reference group (DN-1, [`reference_groups`]) that blocks something.
pub const REFERENCE: &str = "reference";
/// [`Item::dormant_reason`] (SG-5): out of a focused review ([`Assessment::focus`]).
pub const FEW_DOCS: &str = "few_documents";

/// SG-5: the keys of the open clarification rows a review focused on `min_docs` offers (named in `min_docs` or more documents, or
/// suggested as a `likely_variant`), and how many rows that is.
#[must_use]
pub fn focus_keys(rows: &[Row], min_docs: usize) -> (BTreeSet<String>, usize) {
    let hit: Vec<&Row> = rows
        .iter()
        .filter(|r| {
            tks_store::row_i64(r, "doc_count").is_some_and(|n| usize::try_from(n).unwrap_or(0) >= min_docs)
                || row_str(r, "suggestion_band") == Some("likely_variant")
        })
        .collect();
    let n = hit.len();
    (
        hit.into_iter()
            .filter_map(|r| row_str(r, "surface"))
            .map(tks_triage::key_of)
            .collect(),
        n,
    )
}

/// SG-5: an open entity item none of whose names is in `keys` stops blocking ([`FEW_DOCS`]); commitment items are kept.
pub fn focus_items(items: &mut [Item], members: &dyn Fn(usize) -> Vec<String>, keys: &BTreeSet<String>) {
    for x in items.iter_mut().filter(|x| !x.dormant) {
        if let Some(gi) = x.group
            && !members(gi).iter().any(|m| keys.contains(&tks_triage::key_of(m)))
        {
            x.dormant = true;
            x.dormant_reason = Some(FEW_DOCS);
        }
    }
}

/// Every open review item with what it blocks, ranked.
#[derive(Debug)]
pub struct Assessment<'a> {
    pub items: Vec<Item>,
    pub st: State,
    pub answers: Answers<'a>,
    pub cutoff: String,
    pub dormant_days: i64,
}

impl Assessment<'_> {
    /// SG-5: focus the review on `min_docs` ([`focus_keys`], [`focus_items`]); returns `(focus rows, open rows)`.
    ///
    /// # Errors
    /// A store failure reading the open clarifications.
    pub fn focus(&mut self, min_docs: usize) -> Result<(usize, usize)> {
        let rows = self.answers.store.pending_clarifications()?;
        let (keys, n) = focus_keys(&rows, min_docs);
        let groups = &self.st.groups;
        focus_items(&mut self.items, &|gi| groups[gi].members.clone(), &keys);
        Ok((n, rows.len()))
    }

    /// The items that block an answer, in rank order.
    #[must_use]
    pub fn blocking(&self) -> Vec<&Item> {
        self.items.iter().filter(|x| !x.dormant).collect()
    }

    /// `{blocking, dormant, expired, settled, entity: {...}, commitment: {...}, dormant_days, expires_before, open, reference}`;
    /// `reference` counts the dormant and expired items that are dormant only as DN-1 reference groups (D4F-7).
    #[must_use]
    pub fn totals(&self) -> Value {
        let mut by: BTreeMap<&str, BTreeMap<&str, usize>> = BTreeMap::new();
        let mut all: BTreeMap<&str, usize> = BTreeMap::new();
        for k in ["blocking", "dormant", "expired", "settled"] {
            all.insert(k, 0);
            by.entry("entity").or_default().insert(k, 0);
            by.entry("commitment").or_default().insert(k, 0);
        }
        for x in &self.items {
            let s2 = if x.settled {
                "settled"
            } else if x.expired {
                "expired"
            } else if x.dormant {
                "dormant"
            } else {
                "blocking"
            };
            *all.entry(s2).or_default() += 1;
            *by.entry(x.kind).or_default().entry(s2).or_default() += 1;
        }
        json!({"blocking": all["blocking"], "dormant": all["dormant"], "expired": all["expired"], "settled": all["settled"],
               "entity": by["entity"], "commitment": by["commitment"], "dormant_days": self.dormant_days,
               "expires_before": self.cutoff, "open": all["blocking"] + all["dormant"],
               "reference": reference_count(&self.items)})
    }
}

/// Why an item is dormant (D4F-7): it blocks nothing, or (blocking something) it is a DN-1 reference group; `None` when it blocks.
#[must_use]
pub fn dormant_reason(blocks_nothing: bool, reference: bool) -> Option<&'static str> {
    if blocks_nothing {
        Some(BLOCKS_NOTHING)
    } else if reference {
        Some(REFERENCE)
    } else {
        None
    }
}

/// The open (dormant or expired, not settled) items that are dormant only as DN-1 reference groups (`totals.reference`).
#[must_use]
pub fn reference_count(items: &[Item]) -> usize {
    items
        .iter()
        .filter(|x| !x.settled && x.dormant_reason == Some(REFERENCE))
        .count()
}

fn rank_key(x: &Item) -> (bool, u8, i64, i64, OrdF, usize) {
    (
        x.dormant,
        x.tier,
        -x.effect["changes"].as_i64().unwrap_or(0),
        -x.effect["settles"].as_i64().unwrap_or(0),
        OrdF(-x.payoff),
        x.order,
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct OrdF(f64);
impl Eq for OrdF {}
impl PartialOrd for OrdF {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for OrdF {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&o.0)
    }
}

/// `_commitment_payoff`: `{rec_id: payoff}` of the open commitment-correction items.
#[must_use]
pub fn commitment_payoff(a: &Answers<'_>, items: &[Value]) -> BTreeMap<String, f64> {
    let pol = &a.ws.policies.backlog;
    let adr = a.rt.addressees();
    let owner = if adr.active() {
        adr.owner_id().map(str::to_string)
    } else {
        None
    };
    let mut out = BTreeMap::new();
    for q in items {
        let rid = q["rec_id"].as_str().unwrap_or("").to_string();
        let empty = Row::new();
        let r = a.rows.get(&rid).unwrap_or(&empty);
        let open = row_str(r, "status").is_some_and(|x| tks_commitment_fix::OPEN.contains(&x))
            && tks_commitment_fix::hidden_reason(row_str(r, "flags")).is_none();
        let mine = owner.is_some()
            && open
            && (row_str(r, "owner_entity_id") == owner.as_deref() || (adr.active() && adr.of(r) == owner));
        let sev = q["codes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(severity)
            .max()
            .unwrap_or(1);
        #[allow(clippy::cast_precision_loss)]
        let v =
            pol.weight("owner", 4.0) * (if open { 1.0 } else { pol.weight("closed", 0.5) }) * f64::from(sev)
                / 5.0
                + if mine { pol.weight("query", 5.0) } else { 0.0 };
        out.insert(rid, tks_triage::backlog::round2(v));
    }
    out
}

/// `commitment_fix._SEVERITY` (out of 5; unknown codes 1).
#[must_use]
pub fn severity(code: &str) -> u32 {
    match code {
        "wrong_status" | "wrong_owner" | "missed_addressee" | "wrong_addressee" => 5,
        "wrong_due" | "wrong_due_year" | "not_in_source" => 4,
        "unfaithful_text" | "merged_items" => 3,
        "wrong_type" => 2,
        _ => 1,
    }
}

/// The analysis of the queue the assessment reads (`T.analyze(store)` with the workspace's backlog policy). No document loader of its
/// own: as in the reference, the evidence falls back to the source documents only where a CLI set the default loader
/// ([`tks_triage::set_default_doc_loader`]).
pub fn analyze(store: &dyn Store, ws: &Workspace) -> Result<State> {
    let opts = tks_triage::AnalyzeOpts {
        score_cache: tks_candidates::score_cache_path(&ws.corpus_out(), "pair_scores.marshal", ws.read_only),
        backlog: Some(tks_triage::backlog::BacklogCtx::of(ws)),
        ..tks_triage::AnalyzeOpts::default()
    };
    tks_triage::analyze(store, &opts)
}

/// DN-1: the groups named only in reference material: every document of the group's evidence is a design document (manifest type
/// `DESIGN_DOC`), and the group has at most [`REFERENCE_DOCS`] documents. A design document defines its own terms and assigns no work
/// to the reader, so such a name is not a question for a person until another kind of document uses it; its item is DORMANT (out of
/// the daily pack and the pre-check, expired after `dormant_days` like any dormant item). Unknown documents count as not reference.
pub fn reference_groups(store: &dyn Store, ws: &Workspace, st: &State) -> Result<BTreeSet<usize>> {
    let cat = tks_engine::read::DocCatalog::new(store, Some(&ws.corpus_dir))?;
    let design = |d: &str| {
        cat.entry(&cat.canonical(d))
            .and_then(|m| m.get("type"))
            .and_then(Value::as_str)
            == Some(tks_ontology::DESIGN_DOC)
    };
    Ok(st
        .groups
        .iter()
        .enumerate()
        .filter(|(_, g)| {
            !g.docs.is_empty() && g.docs.len() <= REFERENCE_DOCS && g.docs.iter().all(|d| design(d))
        })
        .map(|(i, _)| i)
        .collect())
}

/// DN-1: the most documents a reference group has.
pub const REFERENCE_DOCS: usize = 1;

/// `assess(store, ws)`: every open review item with what it blocks, ranked (module doc).
pub fn assess<'a>(store: &'a dyn Store, ws: &'a Workspace, rt: &'a Retriever<'a>) -> Result<Assessment<'a>> {
    // the candidate pair scores of the suggestions persist in `<corpus_out>/cache/review_scores` (derived, safe to delete)
    let g = tks_candidates::PersistentScores::open(tks_candidates::score_cache_path(
        &ws.corpus_out(),
        "review_scores.marshal",
        ws.read_only,
    ));
    let r = assess_unscoped(store, ws, rt);
    if r.is_err() {
        g.abandon();
    }
    r
}

#[allow(clippy::too_many_lines)] // `_assess` of the reference
fn assess_unscoped<'a>(
    store: &'a dyn Store,
    ws: &'a Workspace,
    rt: &'a Retriever<'a>,
) -> Result<Assessment<'a>> {
    let st = analyze(store, ws)?;
    let a = Answers::new(store, ws, rt)?;
    let pol = &ws.policies.backlog;
    let dates = tks_triage::backlog::doc_dates(store)?;
    let cutoff = ref_cutoff(&dates, pol.dormant_days);
    let staged: BTreeMap<String, Row> = store
        .staged_facts(Some("open"))?
        .into_iter()
        .map(|r| (row_str(&r, "fact_id").unwrap_or("").to_string(), r))
        .collect_btree();
    let dismissed = store.dismissed_claims()?;
    let reference = reference_groups(store, ws, &st)?;
    let mut items = Vec::new();
    for (i, g) in st.groups.iter().enumerate() {
        let any = !g.facts.is_empty() || !g.owners.is_empty() || !g.subjects.is_empty() || !a.hits.is_empty();
        let blocks = if any {
            group_blocks(&a, &st, g, &staged, &dismissed, None)?
        } else {
            BTreeSet::new()
        };
        let mut eff_blocks = blocks.clone();
        let mut confirm = None;
        if !blocks.is_empty() {
            let ch = tks_triage::bulk::pack_choices(store, &st, g)?;
            if let Some(prop) = crate::pack::proposal(store, &st, g, &ch, ws)? {
                let ans = ch
                    .iter()
                    .find(|(l, _)| *l == prop)
                    .map(|(_, x)| x.clone())
                    .unwrap_or_default();
                let tgt: Option<(String, Option<String>)> = if let Some(e) = ans.strip_prefix("alias:") {
                    Some((e.to_string(), None))
                } else if ans.starts_with("new:") {
                    Some((NEW.to_string(), ans.split(':').nth(1).map(str::to_string)))
                } else {
                    None
                };
                if let Some((t, nt)) = tgt {
                    eff_blocks = group_blocks(&a, &st, g, &staged, &dismissed, Some((&t, nt.as_deref())))?;
                    confirm = Some(confirm_effect(
                        &a,
                        &st,
                        g,
                        &staged,
                        &dismissed,
                        &t,
                        nt.as_deref(),
                    )?);
                }
            }
        }
        let newest = g
            .docs
            .iter()
            .map(|d| dates.get(d).cloned().unwrap_or_default())
            .max()
            .unwrap_or_default();
        let mut eff = effect(&eff_blocks, g.members.len());
        if let Some(c) = confirm {
            eff["confirm"] = c;
        }
        items.push(Item {
            key: format!("g:{}", g.gid),
            kind: "entity",
            group: Some(i),
            correction: None,
            members: g.members.clone(),
            blocks: blocks.into_iter().collect(),
            effect: eff,
            payoff: g.payoff,
            newest,
            order: i,
            settled: false,
            dormant: false,
            dormant_reason: None,
            tier: 2,
            expired: false,
        });
    }
    let data = std::fs::read_to_string(tks_commitment_fix::ops::review_path(ws))
        .ok()
        .and_then(|t| tks_core::json::parse_str(&t).ok())
        .unwrap_or_else(|| json!({"items": []}));
    let open_c: Vec<Value> = data["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|q| {
            q.get("state").and_then(Value::as_str) == Some("open")
                && a.rows.contains_key(q["rec_id"].as_str().unwrap_or(""))
        })
        .cloned()
        .collect();
    let rank_of: HashMap<String, usize> = open_c
        .iter()
        .enumerate()
        .map(|(n, q)| (q["rec_id"].as_str().unwrap_or("").to_string(), n))
        .collect();
    let cpay = commitment_payoff(&a, &open_c);
    let ngroups = st.groups.len();
    for mut grp in collapse_corrections(&a, &open_c) {
        grp.sort_by_key_dyn(|q| rank_of[q["rec_id"].as_str().unwrap_or("")]);
        let mut blocks = BTreeSet::new();
        for q in &grp {
            blocks.extend(correction_blocks(&a, q)?);
        }
        let ids: Vec<String> = grp
            .iter()
            .map(|q| q["rec_id"].as_str().unwrap_or("").to_string())
            .collect();
        let newest = ids
            .iter()
            .map(|rid| {
                let r = &a.rows[rid];
                let k = row_str(r, "source_doc").unwrap_or("");
                let k = k.strip_suffix(".md").unwrap_or(k);
                dates
                    .get(k)
                    .filter(|d| !d.is_empty())
                    .cloned()
                    .unwrap_or_else(|| row_str(r, "observed_at").unwrap_or("").chars().take(10).collect())
            })
            .max()
            .unwrap_or_default();
        let settled = grp
            .iter()
            .all(|q| held_already(&a.rows[q["rec_id"].as_str().unwrap_or("")], q));
        items.push(Item {
            key: format!("c:{}", ids[0]),
            kind: "commitment",
            group: None,
            correction: Some(grp[0].clone()),
            effect: effect(&blocks, grp.len()),
            members: ids.clone(),
            blocks: blocks.into_iter().collect(),
            payoff: ids
                .iter()
                .map(|r| cpay.get(r).copied().unwrap_or(0.0))
                .fold(f64::NEG_INFINITY, f64::max),
            newest,
            order: ngroups + rank_of[&ids[0]],
            settled,
            dormant: false,
            dormant_reason: None,
            tier: 2,
            expired: false,
        });
    }
    for x in &mut items {
        x.dormant_reason = dormant_reason(
            x.blocks.is_empty(),
            x.group.is_some_and(|gi| reference.contains(&gi)),
        );
        x.dormant = x.dormant_reason.is_some();
        let kinds: BTreeSet<&str> = x.blocks.iter().map(|b| b.0.as_str()).collect();
        x.tier = if kinds.contains("asks") {
            0
        } else if kinds.contains("slot") {
            1
        } else {
            2
        };
        x.expired = x.dormant && !x.settled && !cutoff.is_empty() && x.newest < cutoff;
    }
    items.sort_by_key_dyn(rank_key);
    Ok(Assessment {
        items,
        st,
        answers: a,
        cutoff,
        dormant_days: pol.dormant_days,
    })
}
