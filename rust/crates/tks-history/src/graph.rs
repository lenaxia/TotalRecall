//! The conceptual graph computed at query time (`tks/graph.py`, G-2): neighbourhood, path and export, and their text views.

use crate::entity::resolve_variant;
use crate::mention::{Mentions, build as mentions_build, co_mentions};
use crate::util::{Obj, truthy};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::rc::Rc;
use tks_core::SortDyn;
use tks_core::{Error, ErrorCode};
use tks_engine::ask::Scope;
use tks_engine::read::{Retriever, fact_row};
use tks_engine::retrieve::{SlotQuery, resolve_subject, slot_values_any, value_entry};
use tks_ontology::{Cardinality, ObjectKind, PREDICATES};

type R<T> = Result<T, Error>;

pub const CO_MENTION: &str = "co_mention";
pub const EVIDENCE_PER_EDGE: usize = 3;
pub const MAX_NODES: usize = 60;
pub const MAX_EDGES: usize = 200;
pub const MENTIONS_PER_NODE: usize = 8;
pub const PATHS_K: usize = 3;
const CYCLE_PREDICATES: [&str; 2] = ["part_of", "replaces"];

fn edge_predicates() -> Vec<&'static str> {
    PREDICATES
        .iter()
        .filter(|p| p.object_kind == ObjectKind::Entity)
        .map(|p| p.id)
        .collect()
}

fn inverse(p: &str) -> &str {
    match p {
        "uses" => "used_by",
        "owns" => "owned_by",
        "member_of" => "members",
        "reports_to" => "reports",
        "replaces" => "replaced_by",
        "part_of" => "has_part",
        "depends_on" => "needed_by",
        "related_to" => "related_to",
        x => x,
    }
}

fn status_rank(s: &str) -> u8 {
    match s {
        "confirmed" => 0,
        "contested" => 1,
        "staged" => 2,
        _ => 3,
    }
}

fn is_multi(p: &str) -> bool {
    tks_ontology::predicate(p).is_some_and(|x| x.cardinality == Cardinality::Multi)
}

fn gs<'a>(m: &'a Obj, k: &str) -> &'a str {
    m.get(k).and_then(Value::as_str).unwrap_or("")
}

fn evidence(rt: &Retriever<'_>, v: &Obj) -> Value {
    let src = v
        .get("source_doc")
        .and_then(Value::as_str)
        .filter(|x| !x.is_empty());
    let doc = src.map(|s| rt.catalog.canonical(s));
    let it = doc
        .as_deref()
        .map(|d| rt.catalog.item(d, false))
        .unwrap_or_default();
    let pick = |k: &str, alt: &str| {
        v.get(k)
            .filter(|x| truthy(x))
            .cloned()
            .unwrap_or_else(|| it.get(alt).cloned().unwrap_or(Value::Null))
    };
    json!({"quote": v.get("quote").cloned().unwrap_or(Value::Null), "doc_id": doc, "doc_date": pick("doc_date", "date"),
           "doc_title": pick("doc_title", "title"), "fact_id": v.get("fact_id").cloned().unwrap_or(Value::Null),
           "mode": v.get("mode").cloned().unwrap_or(Value::Null), "possible_hr": it.get("possible_hr").and_then(Value::as_bool).unwrap_or(false)})
}

/// `mark_two_cycles(edges)` (GQ-8): `A part_of B` with `B part_of A` (also `replaces`): both edges contested.
pub fn mark_two_cycles(edges: &mut [Obj]) -> usize {
    let keys: BTreeSet<(String, String, String)> = edges
        .iter()
        .filter(|e| CYCLE_PREDICATES.contains(&gs(e, "predicate")))
        .map(|e| {
            (
                gs(e, "source").to_string(),
                gs(e, "predicate").to_string(),
                gs(e, "target").to_string(),
            )
        })
        .collect();
    let mut n = 0;
    let mut done: BTreeSet<(String, String, String)> = BTreeSet::new();
    for e in edges.iter_mut() {
        let k = (
            gs(e, "source").to_string(),
            gs(e, "predicate").to_string(),
            gs(e, "target").to_string(),
        );
        if !CYCLE_PREDICATES.contains(&k.1.as_str())
            || !keys.contains(&(k.2.clone(), k.1.clone(), k.0.clone()))
            || !done.insert(k)
        {
            continue;
        }
        e.insert("confirmed".into(), json!(false));
        e.insert("status".into(), json!("contested"));
        let mut fl: BTreeSet<String> = e
            .get("flags")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect();
        fl.insert("two_cycle".into());
        e.insert("flags".into(), json!(fl));
        n += 1;
    }
    n
}

/// Every edge of one store at one moment, searched in memory.
pub struct Graph<'r, 'a> {
    rt: &'r Retriever<'a>,
    pub edges: Vec<Obj>,
    adj: BTreeMap<String, Vec<usize>>,
    mentions: std::cell::OnceCell<Option<Rc<Mentions>>>,
}

impl std::fmt::Debug for Graph<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Graph")
            .field("edges", &self.edges.len())
            .finish_non_exhaustive()
    }
}

impl<'r, 'a> Graph<'r, 'a> {
    pub fn new(rt: &'r Retriever<'a>, include_staged: bool, as_of: Option<&str>) -> R<Self> {
        let mut g = Self {
            rt,
            edges: Vec::new(),
            adj: BTreeMap::new(),
            mentions: std::cell::OnceCell::new(),
        };
        g.fact_edges(as_of)?;
        if include_staged {
            g.staged_edges(as_of)?;
        }
        mark_two_cycles(&mut g.edges);
        for (i, e) in g.edges.iter().enumerate() {
            g.adj.entry(gs(e, "source").to_string()).or_default().push(i);
            g.adj.entry(gs(e, "target").to_string()).or_default().push(i);
        }
        Ok(g)
    }

    /// `node(eid)`: `{entity_id, name, type}`.
    #[must_use]
    pub fn node(&self, eid: &str) -> Obj {
        let (name, ty) = self.rt.idx.position(eid).map_or((json!(eid), Value::Null), |i| {
            let e = &self.rt.idx.entities[i];
            (
                if e.name.is_empty() {
                    json!(eid)
                } else {
                    json!(e.name)
                },
                json!(e.type_id),
            )
        });
        let mut o = Obj::new();
        o.insert("entity_id".into(), json!(eid));
        o.insert("name".into(), name);
        o.insert("type".into(), ty);
        o
    }

    fn known(&self, e: &str) -> bool {
        self.rt.idx.position(e).is_some()
    }

    fn fact_edges(&mut self, as_of: Option<&str>) -> R<()> {
        let rt = self.rt;
        for pred in edge_predicates() {
            let subjects: Vec<String> = rt
                .store
                .query("SELECT DISTINCT subject FROM facts WHERE predicate=? AND object_entity_id IS NOT NULL ORDER BY subject", &[json!(pred)])?
                .iter()
                .filter_map(|r| r.get("subject").and_then(Value::as_str).map(str::to_string))
                .collect();
            for s in subjects {
                if !self.known(&s) {
                    continue;
                }
                let mut order: Vec<String> = Vec::new();
                let mut by_who: HashMap<String, Vec<Obj>> = HashMap::new();
                let q = SlotQuery {
                    subject: &s,
                    pred,
                    via_object: false,
                    as_of,
                    limit: 200,
                };
                for v in slot_values_any(
                    rt,
                    Scope {
                        store: rt.store,
                        docs: None,
                        ids: None,
                    },
                    &q,
                    &[],
                )? {
                    let who = v.get("who").and_then(Value::as_str).unwrap_or("").to_string();
                    if self.known(&who) && who != s {
                        if !by_who.contains_key(&who) {
                            order.push(who.clone());
                        }
                        by_who.entry(who).or_default().push(v);
                    }
                }
                for who in order {
                    let vals = &by_who[&who];
                    let mut live: Vec<&Obj> = vals
                        .iter()
                        .filter(|v| matches!(gs(v, "role"), "current" | "contested"))
                        .collect();
                    if live.is_empty() {
                        continue;
                    }
                    let status = if live.iter().any(|v| gs(v, "role") == "current") {
                        "confirmed"
                    } else {
                        "contested"
                    };
                    if !is_multi(pred) && status == "confirmed" {
                        live.retain(|v| gs(v, "role") == "current");
                    }
                    let ev: Vec<&Obj> = live
                        .into_iter()
                        .chain(vals.iter().filter(|v| gs(v, "role") == "superseded"))
                        .collect();
                    self.edges.push(obj(json!({"source": s, "target": who, "predicate": pred, "confirmed": true, "status": status, "layer": "fact",
                        "evidence": ev.iter().take(EVIDENCE_PER_EDGE).map(|v| evidence(rt, v)).collect::<Vec<_>>(), "evidence_count": ev.len()})));
                }
            }
        }
        Ok(())
    }

    fn staged_edges(&mut self, as_of: Option<&str>) -> R<()> {
        let rt = self.rt;
        let have: BTreeSet<(String, String, String)> = self
            .edges
            .iter()
            .map(|e| {
                (
                    gs(e, "source").to_string(),
                    gs(e, "predicate").to_string(),
                    gs(e, "target").to_string(),
                )
            })
            .collect();
        let preds = edge_predicates();
        let marks = vec!["?"; preds.len()].join(",");
        let params: Vec<Value> = preds.iter().map(|p| json!(p)).collect();
        let mut groups: BTreeMap<(String, String, String), Vec<tks_store::Row>> = BTreeMap::new();
        for r in rt.store.query(
            &format!(
                "SELECT * FROM staged_facts WHERE status='open' AND subject_entity_id IS NOT NULL AND object_entity_id IS NOT NULL AND predicate IN ({marks}) ORDER BY fact_id"
            ),
            &params,
        )? {
            let (s, o, p) = (crate::util::s(&r, "subject_entity_id").unwrap_or(""), crate::util::s(&r, "object_entity_id").unwrap_or(""), crate::util::s(&r, "predicate").unwrap_or(""));
            if s == o || !self.known(s) || !self.known(o) || have.contains(&(s.to_string(), p.to_string(), o.to_string())) {
                continue;
            }
            let fid = crate::util::s(&r, "fact_id").unwrap_or("");
            if rt.dismissed.contains(crate::util::s(&r, "claim_key").unwrap_or("")) || rt.hidden_row("staged", &r, fid) {
                continue;
            }
            if let Some(a) = as_of
                && (crate::util::t(&r, "valid_from").is_some_and(|v| v > a) || crate::util::day(crate::util::s(&r, "observed_at")).as_str() > a)
            {
                continue;
            }
            groups.entry((s.to_string(), p.to_string(), o.to_string())).or_default().push(r);
        }
        for ((s, p, o), rows) in groups {
            let mut vals: Vec<Obj> = Vec::new();
            for r in &rows {
                vals.push(value_entry(rt, &fact_row(rt, r, false)?, "unconfirmed"));
            }
            vals.sort_by_dyn(|a, b| {
                (
                    b.get("doc_date").and_then(Value::as_str).unwrap_or(""),
                    gs(b, "fact_id"),
                )
                    .cmp(&(
                        a.get("doc_date").and_then(Value::as_str).unwrap_or(""),
                        gs(a, "fact_id"),
                    ))
            });
            let mut edge = obj(
                json!({"source": s, "target": o, "predicate": p, "confirmed": false, "status": "staged", "layer": "fact",
                "evidence": vals.iter().take(EVIDENCE_PER_EDGE).map(|v| evidence(rt, v)).collect::<Vec<_>>(), "evidence_count": vals.len()}),
            );
            if rows
                .iter()
                .any(|r| crate::util::t(r, "reject_reason").is_some_and(|x| x.contains("expects")))
            {
                edge.insert("flags".into(), json!(["type_conflict"]));
            }
            self.edges.push(edge);
        }
        Ok(())
    }

    fn mentions(&self) -> Option<Rc<Mentions>> {
        self.mentions
            .get_or_init(|| self.rt.catalog.docs_dir().map(|_| mentions_build(self.rt)))
            .clone()
    }

    /// `co_mention_edges(eid, limit, exclude)`.
    #[must_use]
    pub fn co_mention_edges(&self, eid: &str, limit: usize, exclude: &BTreeSet<String>) -> Vec<Obj> {
        let Some(m) = self.mentions() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for r in co_mentions(&m, eid, limit, exclude, crate::mention::MIN_SHARED_DOCS) {
            let other = gs(&r, "entity_id").to_string();
            if !self.known(&other) {
                continue;
            }
            out.push(obj(json!({"source": eid, "target": other, "predicate": CO_MENTION, "confirmed": false, "status": CO_MENTION,
                "layer": CO_MENTION, "fact": false, "weight": r["weight"], "score": r["score"], "docs": r["docs"], "doc_ids": r["doc_ids"], "evidence": []})));
        }
        out
    }
}

fn obj(v: Value) -> Obj {
    match v {
        Value::Object(m) => m,
        _ => Obj::new(),
    }
}

/// `TksError("INVALID_REQUEST", str(ValueError))` of `TKS._graph_call`: details `{}`.
fn bad(msg: String) -> Error {
    let mut e = Error::new(ErrorCode::InvalidRequest, msg);
    e.details = Some(json!({}));
    e
}

/// `_kinds(kinds)`: predicate names, inverse names or `co_mention`; an unknown one is refused.
fn kinds_of(kinds: &Value) -> R<Option<BTreeSet<String>>> {
    if !truthy(kinds) {
        return Ok(None);
    }
    let items: Vec<String> = match kinds {
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a.iter().map(tks_core::pyval::py_str).collect(),
        v => vec![tks_core::pyval::py_str(v)],
    };
    let preds = edge_predicates();
    let mut names: BTreeSet<String> = preds.iter().map(|p| (*p).to_string()).collect();
    names.extend(preds.iter().map(|p| inverse(p).to_string()));
    names.insert(CO_MENTION.into());
    let mut out = BTreeSet::new();
    for k in items {
        for part in k.split(',') {
            let part = tks_dates::items::py::strip(part);
            if part.is_empty() {
                continue;
            }
            if part == CO_MENTION {
                out.insert(CO_MENTION.to_string());
            } else if let Some(p) = preds.iter().find(|p| **p == part || inverse(p) == part) {
                // KIND_OF_NAME: a predicate name, or the predicate whose inverse it is (`related_to` is both)
                let pick = if preds.contains(&part) { part } else { p };
                out.insert(pick.to_string());
            } else {
                return Err(bad(format!(
                    "unknown edge kind {}; one of {}",
                    tks_core::pyval::py_repr_str(part),
                    names.iter().cloned().collect::<Vec<_>>().join(", ")
                )));
            }
        }
    }
    Ok(Some(out))
}

/// `_resolve(rt, text, notes)`: the entity a graph endpoint names; a likely variant resolves with a `resolution` note.
fn resolve_end(rt: &Retriever<'_>, text: &str, notes: &mut Vec<Value>) -> R<Result<String, Value>> {
    let t0 = tks_dates::items::py::strip(text);
    let info = if t0.is_empty() {
        json!({"surface": text, "candidates": [], "reason": "give entity_id or surface"})
    } else {
        let res = resolve_subject(rt, t0)?;
        if res.status == "resolved" {
            return Ok(Ok(res.entity_id.unwrap_or_default()));
        }
        json!({"surface": text, "status": res.status, "candidates": res.candidates})
    };
    if info.get("status").and_then(Value::as_str) != Some("ambiguous")
        && let Some(v) = resolve_variant(rt, text)
    {
        let e = gs(&v, "entity_id").to_string();
        notes.push(Value::Object(v));
        return Ok(Ok(e));
    }
    Ok(Err(info))
}

fn not_found(args: &[&str], details: Value) -> Error {
    let names: Vec<String> = args.iter().map(|a| tks_core::pyval::py_repr_str(a)).collect();
    let mut e = Error::new(
        ErrorCode::NotFound,
        format!("no single entity for {}", names.join(", ")),
    );
    e.details = Some(details);
    e
}

fn edge_out(g: &Graph<'_, '_>, e: &Obj, frm: Option<&str>) -> Obj {
    let mut out = e.clone();
    out.insert("source_name".into(), g.node(gs(e, "source"))["name"].clone());
    out.insert("target_name".into(), g.node(gs(e, "target"))["name"].clone());
    if let Some(f) = frm
        && gs(e, "predicate") != CO_MENTION
    {
        let fwd = gs(e, "source") == f;
        out.insert("direction".into(), json!(if fwd { "forward" } else { "inverse" }));
        let p = gs(e, "predicate");
        out.insert("relation".into(), json!(if fwd { p } else { inverse(p) }));
    }
    out
}

fn int_of(v: &Value, default: i64) -> i64 {
    if !truthy(v) {
        return default;
    }
    match v {
        Value::Bool(b) => i64::from(*b),
        Value::Number(n) => n.as_i64().unwrap_or(default),
        Value::String(s) => tks_dates::items::py::strip(s).parse().unwrap_or(default),
        _ => default,
    }
}

fn flag(kw: &Map<String, Value>, k: &str, default: bool) -> bool {
    kw.get(k).map_or(default, truthy)
}

fn as_of_of(kw: &Map<String, Value>) -> Option<String> {
    kw.get("as_of")
        .and_then(Value::as_str)
        .filter(|x| !x.is_empty())
        .map(str::to_string)
}

/// `graph.neighbourhood`: `entity`, and `depth`, `kinds`, `include_staged`, `mentions`, `as_of`, `max_nodes`.
#[allow(clippy::too_many_lines)] // one function in the reference
pub fn graph_neighbourhood(rt: &Retriever<'_>, kw: &Map<String, Value>) -> R<Value> {
    let entity = kw.get("entity").map(tks_core::pyval::py_str).unwrap_or_default();
    let depth = int_of(kw.get("depth").unwrap_or(&Value::Null), 1).clamp(1, 4);
    let max_nodes =
        usize::try_from(int_of(kw.get("max_nodes").unwrap_or(&Value::Null), 60)).unwrap_or(MAX_NODES);
    let max_edges = MAX_EDGES;
    let as_of = as_of_of(kw);
    let g = Graph::new(rt, flag(kw, "include_staged", true), as_of.as_deref())?;
    let mut notes: Vec<Value> = Vec::new();
    let center = match resolve_end(rt, &entity, &mut notes)? {
        Ok(c) => c,
        Err(info) => return Err(not_found(&[&entity], info)),
    };
    let want = kinds_of(kw.get("kinds").unwrap_or(&Value::Null))?;
    let mut dist: HashMap<String, i64> = HashMap::new();
    dist.insert(center.clone(), 0);
    let mut order = vec![center.clone()];
    let mut used: Vec<Obj> = Vec::new();
    let mut seen_e: BTreeSet<usize> = BTreeSet::new();
    let mut truncated = false;
    let mut q: VecDeque<String> = VecDeque::from([center.clone()]);
    while let Some(n) = q.pop_front() {
        if dist[&n] >= depth {
            continue;
        }
        let mut idxs: Vec<usize> = g.adj.get(&n).cloned().unwrap_or_default();
        let other_of = |e: &Obj| {
            if gs(e, "source") == n {
                gs(e, "target").to_string()
            } else {
                gs(e, "source").to_string()
            }
        };
        idxs.sort_by_cached_key_dyn(|i| {
            let e = &g.edges[*i];
            (
                status_rank(gs(e, "status")),
                gs(e, "predicate").to_string(),
                other_of(e),
            )
        });
        for i in idxs {
            let e = &g.edges[i];
            if want.as_ref().is_some_and(|w| !w.contains(gs(e, "predicate"))) {
                continue;
            }
            let other = other_of(e);
            if seen_e.contains(&i) {
                continue;
            }
            if !dist.contains_key(&other) {
                if dist.len() >= max_nodes {
                    truncated = true;
                    continue;
                }
                dist.insert(other.clone(), dist[&n] + 1);
                order.push(other.clone());
                q.push_back(other);
            }
            if used.len() >= max_edges {
                truncated = true;
                continue;
            }
            seen_e.insert(i);
            used.push(edge_out(&g, e, Some(&n)));
        }
    }
    if flag(kw, "mentions", false) && want.as_ref().is_none_or(|w| w.contains(CO_MENTION)) {
        let linked: BTreeSet<String> = dist.keys().filter(|x| **x != center).cloned().collect();
        for e in g.co_mention_edges(&center, MENTIONS_PER_NODE, &linked) {
            let t = gs(&e, "target").to_string();
            if !dist.contains_key(&t) {
                if dist.len() >= max_nodes {
                    truncated = true;
                    continue;
                }
                dist.insert(t.clone(), 1);
                order.push(t);
            }
            used.push(edge_out(&g, &e, Some(&center)));
        }
    }
    let nodes: Vec<Value> = order
        .iter()
        .map(|x| {
            let mut n = g.node(x);
            n.insert("distance".into(), json!(dist[x]));
            Value::Object(n)
        })
        .collect();
    let counts = json!({"nodes": nodes.len(), "edges": used.len(), "confirmed": used.iter().filter(|e| e["confirmed"].as_bool() == Some(true)).count(),
        "staged": used.iter().filter(|e| gs(e, "status") == "staged").count(), "co_mentions": used.iter().filter(|e| gs(e, "predicate") == CO_MENTION).count()});
    let mut out = Obj::new();
    out.insert("entity".into(), Value::Object(g.node(&center)));
    out.insert("depth".into(), json!(depth));
    out.insert("nodes".into(), Value::Array(nodes));
    out.insert(
        "edges".into(),
        Value::Array(used.into_iter().map(Value::Object).collect()),
    );
    out.insert("counts".into(), counts);
    out.insert("truncated".into(), json!(truncated));
    if !notes.is_empty() {
        out.insert("resolution".into(), Value::Array(notes));
    }
    if let Some(a) = as_of {
        out.insert("as_of".into(), json!(a));
    }
    Ok(Value::Object(out))
}

type Step = (String, String, Obj);
/// The parents of each node on the shortest-path levels: `(parent, edge)`.
type Parents = HashMap<String, Vec<(String, Obj)>>;

/// The walk of `_shortest`: every path back from `n` to `a`, one edge per step (the best-supported one), at most `k`.
fn walk(n: &str, a: &str, acc: &mut Vec<Step>, parents: &Parents, paths: &mut Vec<Vec<Step>>, k: usize) {
    if paths.len() >= k {
        return;
    }
    if n == a {
        paths.push(acc.iter().rev().cloned().collect());
        return;
    }
    let mut best: BTreeMap<String, Obj> = BTreeMap::new();
    for (p, e) in parents.get(n).into_iter().flatten() {
        let better = best.get(p).is_none_or(|cur| {
            (status_rank(gs(e, "status")), gs(e, "predicate"))
                < (status_rank(gs(cur, "status")), gs(cur, "predicate"))
        });
        if better {
            best.insert(p.clone(), e.clone());
        }
    }
    for (p, e) in best {
        acc.push((p.clone(), n.to_string(), e));
        walk(&p, a, acc, parents, paths, k);
        acc.pop();
    }
}

fn shortest(
    g: &Graph<'_, '_>,
    a: &str,
    b: &str,
    max_hops: i64,
    allowed: &dyn Fn(&Obj) -> bool,
    extra: &HashMap<String, Vec<Obj>>,
    k: usize,
) -> Vec<Vec<Step>> {
    let edges_of = |n: &str| -> Vec<Obj> {
        let mut out: Vec<Obj> = g
            .adj
            .get(n)
            .into_iter()
            .flatten()
            .map(|i| &g.edges[*i])
            .filter(|e| allowed(e))
            .cloned()
            .collect();
        out.extend(extra.get(n).into_iter().flatten().cloned());
        out
    };
    let mut level: HashMap<String, i64> = HashMap::from([(a.to_string(), 0)]);
    let mut parents: HashMap<String, Vec<(String, Obj)>> = HashMap::from([(a.to_string(), Vec::new())]);
    let mut frontier = vec![a.to_string()];
    for d in 1..=max_hops {
        let mut nxt: Vec<String> = Vec::new();
        for n in &frontier {
            for e in edges_of(n) {
                let o = if gs(&e, "source") == n {
                    gs(&e, "target").to_string()
                } else {
                    gs(&e, "source").to_string()
                };
                if !level.contains_key(&o) {
                    level.insert(o.clone(), d);
                    parents.insert(o.clone(), Vec::new());
                    nxt.push(o.clone());
                }
                if level[&o] == d {
                    parents
                        .get_mut(&o)
                        .into_iter()
                        .for_each(|p| p.push((n.clone(), e.clone())));
                }
            }
        }
        if level.contains_key(b) {
            break;
        }
        frontier = nxt.into_iter().collect::<BTreeSet<_>>().into_iter().collect();
        if frontier.is_empty() {
            break;
        }
    }
    if !level.contains_key(b) {
        return Vec::new();
    }
    let mut paths: Vec<Vec<Step>> = Vec::new();
    walk(b, a, &mut Vec::new(), &parents, &mut paths, k);
    paths
}

/// A tier of `path`: its name, the edges it allows, whether it adds co-mention edges.
type Tier<'f> = (&'static str, &'f dyn Fn(&Obj) -> bool, bool);

/// `graph.path`: `source`, `target`, and `max_hops`, `include_staged`, `mentions`, `k`, `as_of`.
#[allow(clippy::too_many_lines)] // one function in the reference
pub fn graph_path(rt: &Retriever<'_>, kw: &Map<String, Value>) -> R<Value> {
    let (a, b) = (
        kw.get("source").map(tks_core::pyval::py_str).unwrap_or_default(),
        kw.get("target").map(tks_core::pyval::py_str).unwrap_or_default(),
    );
    let max_hops = int_of(kw.get("max_hops").unwrap_or(&Value::Null), 3).clamp(1, 6);
    let k = usize::try_from(kw.get("k").and_then(Value::as_i64).unwrap_or(3)).unwrap_or(PATHS_K);
    let include_staged = flag(kw, "include_staged", true);
    let as_of = as_of_of(kw);
    let g = Graph::new(rt, include_staged, as_of.as_deref())?;
    let mut notes: Vec<Value> = Vec::new();
    let ea = match resolve_end(rt, &a, &mut notes)? {
        Ok(x) => x,
        Err(info) => return Err(not_found(&[&a, &b], info)),
    };
    let eb = match resolve_end(rt, &b, &mut notes)? {
        Ok(x) => x,
        Err(info) => return Err(not_found(&[&a, &b], info)),
    };
    let confirmed_only = |e: &Obj| e["confirmed"].as_bool() == Some(true);
    let any = |_: &Obj| true;
    let mut tiers: Vec<Tier<'_>> = vec![("confirmed", &confirmed_only, false)];
    if include_staged {
        tiers.push(("staged", &any, false));
    }
    if flag(kw, "mentions", false) {
        tiers.push((CO_MENTION, &any, true));
    }
    let (mut found, mut tier): (Vec<Vec<Step>>, Option<&str>) = (Vec::new(), None);
    for (name, allowed, with_m) in tiers {
        let mut extra: HashMap<String, Vec<Obj>> = HashMap::new();
        if with_m {
            let nodes: Vec<String> = g.adj.keys().cloned().chain([ea.clone(), eb.clone()]).collect();
            for n in nodes {
                for e in g.co_mention_edges(&n, MENTIONS_PER_NODE, &BTreeSet::new()) {
                    extra
                        .entry(gs(&e, "source").to_string())
                        .or_default()
                        .push(e.clone());
                    extra.entry(gs(&e, "target").to_string()).or_default().push(e);
                }
            }
        }
        found = if ea == eb {
            Vec::new()
        } else {
            shortest(&g, &ea, &eb, max_hops, allowed, &extra, k)
        };
        if !found.is_empty() {
            tier = Some(name);
            break;
        }
    }
    let mut paths: Vec<Obj> = Vec::new();
    for p in found {
        let mut hops: Vec<Obj> = Vec::new();
        for (frm, to, e) in p {
            let mut h = edge_out(&g, &e, Some(&frm));
            h.insert("step_from".into(), json!(frm));
            h.insert("step_to".into(), json!(to));
            let rel = h
                .get("relation")
                .and_then(Value::as_str)
                .unwrap_or(CO_MENTION)
                .to_string();
            h.insert(
                "text".into(),
                json!(format!(
                    "{} {rel} {}",
                    tks_core::pyval::py_str(&g.node(&frm)["name"]),
                    tks_core::pyval::py_str(&g.node(&to)["name"])
                )),
            );
            hops.push(h);
        }
        let all_conf = hops.iter().all(|h| h["confirmed"].as_bool() == Some(true));
        paths.push(obj(
            json!({"length": hops.len(), "confirmed": all_conf, "hops": hops}),
        ));
    }
    // key order of the reference: hops, length, confirmed
    for p in &mut paths {
        let hops = p.shift_remove("hops").unwrap_or(Value::Null);
        p.shift_insert(0, "hops".into(), hops);
    }
    paths.sort_by_cached_key_dyn(|p| {
        let hops = p["hops"].as_array().cloned().unwrap_or_default();
        let n: i64 = hops
            .iter()
            .map(|h| h.get("evidence_count").and_then(Value::as_i64).unwrap_or(0))
            .sum();
        let steps: Vec<String> = hops
            .iter()
            .map(|h| tks_core::pyval::py_str(&h["step_to"]))
            .collect();
        (-n, steps)
    });
    let mut out = Obj::new();
    out.insert("source".into(), Value::Object(g.node(&ea)));
    out.insert("target".into(), Value::Object(g.node(&eb)));
    out.insert("max_hops".into(), json!(max_hops));
    out.insert(
        "status".into(),
        json!(if paths.is_empty() { "NO_PATH" } else { "FOUND" }),
    );
    out.insert("tier".into(), tier.map_or(Value::Null, |t| json!(t)));
    out.insert(
        "paths".into(),
        Value::Array(paths.into_iter().map(Value::Object).collect()),
    );
    if !notes.is_empty() {
        out.insert("resolution".into(), Value::Array(notes));
    }
    if let Some(x) = as_of {
        out.insert("as_of".into(), json!(x));
    }
    Ok(Value::Object(out))
}

/// `graph.export`: `format` (`json` | `graphml`), `include_staged`, `mentions`, `as_of`. The l1 shape: `{format: "json", nodes, edges,
/// counts}` or `{format: "graphml", graphml}`.
pub fn graph_export(rt: &Retriever<'_>, kw: &Map<String, Value>) -> R<Value> {
    let fmt = kw
        .get("format")
        .filter(|v| truthy(v))
        .map_or_else(|| "json".to_string(), tks_core::pyval::py_str);
    let as_of = as_of_of(kw);
    let g = Graph::new(rt, flag(kw, "include_staged", true), as_of.as_deref())?;
    let mut edges: Vec<Value> = Vec::new();
    for e in &g.edges {
        let ev: Vec<Value> = e["evidence"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|x| {
                let mut y = Obj::new();
                for k in ["doc_id", "doc_date", "fact_id", "mode"] {
                    y.insert(k.into(), x.get(k).cloned().unwrap_or(Value::Null));
                }
                y.insert("quote".into(), x.get("quote").cloned().unwrap_or(Value::Null));
                Value::Object(y)
            })
            .collect();
        let mut o = obj(
            json!({"source": e["source"], "target": e["target"], "predicate": e["predicate"], "confirmed": e["confirmed"],
            "status": e["status"], "layer": e["layer"], "evidence": ev}),
        );
        if e.get("flags").is_some_and(truthy) {
            o.insert("flags".into(), e["flags"].clone());
        }
        edges.push(Value::Object(o));
    }
    if flag(kw, "mentions", false) {
        let mut pairs: BTreeSet<(String, String)> = BTreeSet::new();
        for n in g.adj.keys() {
            for e in g.co_mention_edges(n, MENTIONS_PER_NODE, &BTreeSet::new()) {
                let (s, t) = (gs(&e, "source").to_string(), gs(&e, "target").to_string());
                let key = if s <= t { (s, t) } else { (t, s) };
                if !pairs.insert(key.clone()) {
                    continue;
                }
                edges.push(json!({"source": key.0, "target": key.1, "predicate": CO_MENTION, "confirmed": false, "status": CO_MENTION,
                    "layer": CO_MENTION, "fact": false, "weight": e["weight"], "docs": e["docs"], "doc_ids": e["doc_ids"], "evidence": []}));
            }
        }
    }
    let ids: BTreeSet<String> = edges
        .iter()
        .flat_map(|e| {
            [
                tks_core::pyval::py_str(&e["source"]),
                tks_core::pyval::py_str(&e["target"]),
            ]
        })
        .collect();
    let nodes: Vec<Value> = ids.iter().map(|x| Value::Object(g.node(x))).collect();
    // HR-0: no quote is withheld any more; `quotes_withheld` stays in the counts (0)
    let counts = json!({"nodes": nodes.len(), "edges": edges.len(), "confirmed": edges.iter().filter(|e| e["confirmed"].as_bool() == Some(true)).count(),
        "staged": edges.iter().filter(|e| e["status"].as_str() == Some("staged")).count(),
        "co_mentions": edges.iter().filter(|e| e["predicate"].as_str() == Some(CO_MENTION)).count(), "quotes_withheld": 0});
    if fmt == "json" {
        return Ok(json!({"format": "json", "nodes": nodes, "edges": edges, "counts": counts}));
    }
    if fmt != "graphml" {
        return Err(bad("format must be json or graphml".into()));
    }
    Ok(json!({"format": "graphml", "graphml": to_graphml(&nodes, &edges)}))
}

fn esc_text(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn esc_attr(s: &str) -> String {
    esc_text(s)
        .replace('"', "&quot;")
        .replace('\r', "&#13;")
        .replace('\n', "&#10;")
        .replace('\t', "&#09;")
}

fn attrs(a: &[(&str, String)]) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for (k, v) in a {
        let _ = write!(out, " {k}=\"{}\"", esc_attr(v));
    }
    out
}

fn data_el(out: &mut String, ind: &str, k: &str, v: &str) {
    if v.is_empty() {
        out.push_str(&format!("{ind}<data key=\"{}\" />\n", esc_attr(k)));
    } else {
        out.push_str(&format!(
            "{ind}<data key=\"{}\">{}</data>\n",
            esc_attr(k),
            esc_text(v)
        ));
    }
}

/// `to_graphml(data)`: the reference's `ElementTree` serialisation (two-space indent, `" />"` for an empty element).
#[allow(clippy::too_many_lines)]
fn to_graphml(nodes: &[Value], edges: &[Value]) -> String {
    let py = tks_core::pyval::py_str;
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<graphml xmlns=\"http://graphml.graphdrawing.org/xmlns\">\n",
    );
    let keys = [
        ("name", "node", "string"),
        ("type", "node", "string"),
        ("predicate", "edge", "string"),
        ("confirmed", "edge", "boolean"),
        ("status", "edge", "string"),
        ("layer", "edge", "string"),
        ("doc_ids", "edge", "string"),
        ("quote", "edge", "string"),
        ("weight", "edge", "double"),
    ];
    for (k, dom, typ) in keys {
        out.push_str(&format!(
            "  <key{} />\n",
            attrs(&[
                ("id", k.into()),
                ("for", dom.into()),
                ("attr.name", k.into()),
                ("attr.type", typ.into())
            ])
        ));
    }
    let has_children = !nodes.is_empty() || !edges.is_empty();
    if has_children {
        out.push_str("  <graph id=\"tks\" edgedefault=\"directed\">\n");
    } else {
        out.push_str("  <graph id=\"tks\" edgedefault=\"directed\" />\n");
    }
    for n in nodes {
        out.push_str(&format!("    <node{}>\n", attrs(&[("id", py(&n["entity_id"]))])));
        let name = if truthy(&n["name"]) {
            py(&n["name"])
        } else {
            py(&n["entity_id"])
        };
        data_el(&mut out, "      ", "name", &name);
        data_el(
            &mut out,
            "      ",
            "type",
            &if truthy(&n["type"]) {
                py(&n["type"])
            } else {
                String::new()
            },
        );
        out.push_str("    </node>\n");
    }
    for (i, e) in edges.iter().enumerate() {
        out.push_str(&format!(
            "    <edge{}>\n",
            attrs(&[
                ("id", format!("e{i}")),
                ("source", py(&e["source"])),
                ("target", py(&e["target"]))
            ])
        ));
        data_el(&mut out, "      ", "predicate", &py(&e["predicate"]));
        data_el(
            &mut out,
            "      ",
            "confirmed",
            if e["confirmed"].as_bool() == Some(true) {
                "true"
            } else {
                "false"
            },
        );
        data_el(&mut out, "      ", "status", &py(&e["status"]));
        data_el(&mut out, "      ", "layer", &py(&e["layer"]));
        let ev = e["evidence"].as_array().cloned().unwrap_or_default();
        let mut docs: Vec<String> = ev
            .iter()
            .filter(|x| truthy(&x["doc_id"]))
            .map(|x| py(&x["doc_id"]))
            .collect();
        if docs.is_empty() {
            docs = e
                .get("doc_ids")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(py)
                .collect();
        }
        let mut seen = BTreeSet::new();
        let uniq: Vec<String> = docs.into_iter().filter(|d| seen.insert(d.clone())).collect();
        data_el(&mut out, "      ", "doc_ids", &uniq.join(" "));
        if let Some(q) = ev.iter().find(|x| truthy(&x["quote"])) {
            data_el(&mut out, "      ", "quote", &py(&q["quote"]));
        }
        if let Some(w) = e.get("weight").filter(|w| !w.is_null()) {
            data_el(&mut out, "      ", "weight", &tks_core::pyval::py_repr(w));
        }
        out.push_str("    </edge>\n");
    }
    if has_children {
        out.push_str("  </graph>\n");
    }
    out.push_str("</graphml>\n");
    out
}

// ---------------------------------------------------------------------------------------------------------------------------
// text views
// ---------------------------------------------------------------------------------------------------------------------------

fn q_of(ev: &Value, n: usize) -> String {
    for x in ev.as_array().into_iter().flatten() {
        if let Some(q) = x.get("quote").and_then(Value::as_str).filter(|q| !q.is_empty()) {
            let q = tks_dates::items::py::join_ws(q);
            let q = if q.chars().count() <= n {
                q
            } else {
                format!("{}...", q.chars().take(n - 3).collect::<String>())
            };
            let date = if truthy(&x["doc_date"]) {
                tks_core::pyval::py_str(&x["doc_date"])
            } else {
                "undated".into()
            };
            return format!(
                " \"{q}\" ({}, {date})",
                tks_core::pyval::py_str(x.get("doc_id").unwrap_or(&Value::Null))
            );
        }
    }
    String::new()
}

fn more(e: &Value) -> String {
    let n = e.get("evidence_count").and_then(Value::as_i64).unwrap_or(0) - 1;
    if n > 0 {
        format!(" (+{n} more statement{}; --json)", if n > 1 { "s" } else { "" })
    } else {
        String::new()
    }
}

fn mark(e: &Value) -> String {
    let py = tks_core::pyval::py_str;
    if e["predicate"].as_str() == Some(CO_MENTION) {
        return format!(
            "[co-mentioned in {} docs, weight {}; not a fact]",
            py(&e["docs"]),
            tks_core::pyval::py_repr(&e["weight"])
        );
    }
    if e["status"].as_str() == Some("confirmed") {
        String::new()
    } else {
        format!("[{}]", py(&e["status"]))
    }
}

/// `format_neighbourhood(res)`.
#[must_use]
pub fn format_neighbourhood(res: &Value, max_lines: usize) -> String {
    let py = tks_core::pyval::py_str;
    let (ent, c) = (&res["entity"], &res["counts"]);
    let mut lines = vec![format!(
        "{} ({}, {}): {} neighbours within {} hop(s), {} edges ({} confirmed, {} unconfirmed, {} co-mentions){}",
        py(&ent["name"]),
        py(&ent["entity_id"]),
        py(&ent["type"]),
        c["nodes"].as_i64().unwrap_or(0) - 1,
        py(&res["depth"]),
        py(&c["edges"]),
        py(&c["confirmed"]),
        py(&c["staged"]),
        py(&c["co_mentions"]),
        if res["truncated"].as_bool() == Some(true) {
            " [truncated]"
        } else {
            ""
        }
    )];
    let dist: HashMap<String, i64> = res["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|n| (py(&n["entity_id"]), n["distance"].as_i64().unwrap_or(0)))
        .collect();
    let mut edges = res["edges"].as_array().cloned().unwrap_or_default();
    let d9 = |k: &Value| dist.get(&py(k)).copied().unwrap_or(9);
    edges.sort_by_cached_key_dyn(|e| {
        (
            d9(&e["source"]).max(d9(&e["target"])),
            status_rank(e["status"].as_str().unwrap_or("")),
            py(&e["predicate"]),
            py(&e["source"]),
            py(&e["target"]),
        )
    });
    let total = edges.len();
    for e in &edges {
        let d0 = |k: &Value| dist.get(&py(k)).copied().unwrap_or(0);
        let hop = usize::try_from(d0(&e["source"]).max(d0(&e["target"]))).unwrap_or(0);
        let ind = "  ".repeat(hop);
        if e["predicate"].as_str() == Some(CO_MENTION) {
            lines.push(format!(
                "{ind}~ {} ({}) {}",
                py(&e["target_name"]),
                py(&e["target"]),
                mark(e)
            ));
        } else {
            let head = format!(
                "{ind}- {} {} {} {}",
                py(&e["source_name"]),
                py(&e["predicate"]),
                py(&e["target_name"]),
                mark(e)
            );
            lines.push(format!(
                "{}{}{}",
                head.trim_end_matches(tks_textnorm::is_py_space),
                q_of(&e["evidence"], 110),
                more(e)
            ));
        }
        if lines.len() >= max_lines {
            lines.push(format!("... ({total} edges in all; --json for every one)"));
            break;
        }
    }
    lines.join("\n")
}

/// `format_path(res)`.
#[must_use]
pub fn format_path(res: &Value) -> String {
    let py = tks_core::pyval::py_str;
    let (a, b) = (&res["source"], &res["target"]);
    if res["status"].as_str() != Some("FOUND") {
        return format!(
            "NO_PATH: {} and {} are not connected within {} hops (tiers tried: confirmed, unconfirmed{})",
            py(&a["name"]),
            py(&b["name"]),
            py(&res["max_hops"]),
            if res.get("tier").is_none_or(Value::is_null) {
                ", co-mentions"
            } else {
                ""
            }
        );
    }
    let paths = res["paths"].as_array().cloned().unwrap_or_default();
    let mut lines = vec![format!(
        "{} -> {}: {} path(s) of {} hop(s), tier {}",
        py(&a["name"]),
        py(&b["name"]),
        paths.len(),
        py(&paths[0]["length"]),
        py(&res["tier"])
    )];
    for (i, p) in paths.iter().enumerate() {
        lines.push(format!(
            "path {}:{}",
            i + 1,
            if p["confirmed"].as_bool() == Some(true) {
                ""
            } else {
                " (includes unconfirmed edges)"
            }
        ));
        for h in p["hops"].as_array().into_iter().flatten() {
            let head = format!("  - {} {}", py(&h["text"]), mark(h));
            lines.push(format!(
                "{}{}{}",
                head.trim_end_matches(tks_textnorm::is_py_space),
                q_of(h.get("evidence").unwrap_or(&Value::Null), 110),
                more(h)
            ));
        }
    }
    lines.join("\n")
}
