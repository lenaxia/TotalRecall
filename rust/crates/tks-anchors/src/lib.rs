//! Provisional entities from identity anchors (DECISIONS EA-1..EA-6).
//!
//! Automatic entity creation was turned off by GQ-13 because the creating backlog rules minted entities from task phrases and the
//! staged facts promoted onto them were mostly wrong (`owns` onto one-document automatic entities 86% bad). This crate turns creation
//! back on in the one shape the measurements support:
//!
//! * **what is created** ([`scan`]): only structured identifiers whose identity is certain, typed by the identifier's kind;
//! * **what it may do**: a provisional entity lives in a workspace sidecar (`<corpus>/anchors/`), never in the registry tables, so
//!   no resolver, validator, promotion gate or backlog rule can see it: it is never a fact subject or object, nothing is promoted onto
//!   it, and the review queue is unchanged. The read side shows it: `entities.search` lists it under `provisional`, `entities.get`
//!   gives its page (the surface page of its name, marked provisional), so retrieval, grouping and graph expansion can use it;
//! * **how it is undone**: every apply is ONE event file (`anchors/events/<event_id>.json`); `undo EVENT` moves it to
//!   `anchors/undone/` and the provisional set is what it was before. The database is never written.
//!
//! Policy `policies.poc.entities` of `workspace.json`: `anchors` = `provisional` (the default) or `off` (no apply, and the read side
//! ignores every event); `anchor_kinds` = the kinds to create (default every kind of [`scan::KINDS`]). The service-name list is data of
//! the workspace (`entity_anchors.json` in the configuration directory, `<root>/config` else `<corpus>/config` (D33),
//! `{"service_names": [...]}`), never of the code (GQ-9).

pub mod read;
pub mod scan;

#[cfg(test)]
mod class_tests;
#[cfg(test)]
mod class_torn_tail;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use tks_core::SortDyn;
use tks_core::{Error, ErrorCode};
use tks_store::Store;
use tks_store::row_str;
use tks_workspace::Workspace;

pub use scan::{AliasAnchor, Anchor, Config, Conflict, Doc, Known, Scan, Term, ckey, nkey};

/// The rule version recorded in every event (a change of [`scan`] that changes what it finds bumps it).
pub const RULE_VERSION: i64 = 1;

type R<T> = Result<T, Error>;

fn err(code: ErrorCode, m: impl Into<String>) -> Error {
    Error::new(code, m.into())
}

fn io(e: &std::io::Error, p: &Path) -> Error {
    err(ErrorCode::Internal, format!("{}: {e}", p.display()))
}

// ------------------------------------------------------------------------------------------------------------------------- policy

/// `policies.poc.entities` (+ the workspace's service-name list).
#[derive(Debug, Clone)]
pub struct Policy {
    /// `anchors` = `provisional` (default); `off` turns creation and the read side off
    pub on: bool,
    pub cfg: Config,
    /// D32: the refusal of a present `entity_anchors.json` that does not parse or holds a wrong type; `plan` and `apply` refuse it
    pub problem: Option<String>,
}

/// The file name of the service-name list in messages and in the configuration directory.
pub const CONFIG_FILE: &str = "entity_anchors.json";

/// Check a parsed `entity_anchors.json` (D32) and return its service names, each trimmed once: an object; `service_names` a list of
/// strings of at least 2 characters after trimming. Unknown keys are ignored. A refusal names the key, never the value.
///
/// # Errors
/// The first value of the wrong type.
pub fn service_names(v: &Value) -> Result<Vec<String>, String> {
    let Value::Object(m) = v else {
        return Err(format!("{CONFIG_FILE} must hold an object"));
    };
    let names = tks_core::config_dir::strings(m, CONFIG_FILE, "service_names")?.unwrap_or_default();
    names
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let t = n.trim();
            if t.chars().count() < 2 {
                Err(format!(
                    "{CONFIG_FILE} service_names[{i}] must have at least 2 characters"
                ))
            } else {
                Ok(t.to_string())
            }
        })
        .collect()
}

/// Parse and check the text of an `entity_anchors.json` ([`service_names`]).
///
/// # Errors
/// Not JSON, or a value of the wrong type.
pub fn parse_service_names(text: &str) -> Result<Vec<String>, String> {
    let v = tks_core::json::parse_str(text).map_err(|_| format!("{CONFIG_FILE} is not valid JSON"))?;
    service_names(&v)
}

/// The policy of a workspace: `workspace.json` under `root`, the service names under `corpus_dir`.
#[must_use]
pub fn policy(root: Option<&Path>, corpus_dir: &Path) -> Policy {
    let mut on = true;
    let mut cfg = Config::default();
    let raw: Value = root
        .and_then(|r| std::fs::read_to_string(r.join("workspace.json")).ok())
        .and_then(|t| tks_core::json::parse_str(&t).ok())
        .unwrap_or(Value::Null);
    // D31: `policies.poc.entities` through the one policy reader; a policy it refuses turns the anchors off (nothing is created)
    let p = match tks_workspace::WorkspacePolicies::from_value(raw.get("policies")) {
        Ok(w) => Value::Object(w.entities),
        Err(_) => json!({"anchors": "off"}),
    };
    if let Some(a) = p.get("anchors").and_then(Value::as_str) {
        on = a != "off";
    }
    if let Some(k) = p.get("anchor_kinds").and_then(Value::as_array) {
        cfg.kinds = k.iter().filter_map(Value::as_str).map(str::to_string).collect();
    }
    // D33: `<root>/config` first, then `<corpus>/config`; D32: a present file that is unusable is refused by plan / apply
    let mut problem = None;
    if let Some(at) = tks_core::config_dir::locate(root, Some(corpus_dir), CONFIG_FILE) {
        if let Some(w) = &at.warning {
            tks_core::config_dir::warn_once(w);
        }
        match tks_core::config_dir::read_text(&at.path, CONFIG_FILE).and_then(|t| parse_service_names(&t)) {
            Ok(n) => cfg.service_names = n,
            Err(e) => problem = Some(format!("config/{e}")),
        }
    }
    Policy { on, cfg, problem }
}

fn refuse_problem(pol: &Policy) -> R<()> {
    match &pol.problem {
        Some(p) => Err(err(ErrorCode::InvalidRequest, p.clone())),
        None => Ok(()),
    }
}

// ------------------------------------------------------------------------------------------------------------------------- inputs

/// The corpus documents of a workspace (current revision text of every manifest entry).
///
/// # Errors
/// An unreadable manifest.
pub fn load_docs(corpus_dir: &Path) -> R<Vec<Doc>> {
    let mp = corpus_dir.join("manifest.json");
    let man: Value = match std::fs::read_to_string(&mp) {
        Ok(t) => tks_core::json::parse_str(&t)
            .map_err(|e| err(ErrorCode::Internal, format!("{}: {e}", mp.display())))?,
        Err(_) => return Ok(Vec::new()),
    };
    let mut out = Vec::new();
    for (id, e) in man.as_object().into_iter().flatten() {
        let file = e
            .get("file")
            .and_then(Value::as_str)
            .map_or_else(|| format!("{id}.md"), str::to_string);
        let Ok(text) = std::fs::read_to_string(corpus_dir.join("docs").join(&file)) else {
            continue;
        };
        // HR-0 / WP2-2: a manifest entry's old `possible_hr` flag is not read; every document gives evidence
        out.push(Doc { id: id.clone(), text });
    }
    out.sort_by_dyn(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// The explicit definitions of `term_evidence`.
///
/// # Errors
/// Storage errors.
pub fn load_terms(store: &dyn Store) -> R<Vec<Term>> {
    if !store.has_table("term_evidence").map_err(store_err)? {
        return Ok(Vec::new());
    }
    let rows = store
        .query(
            "SELECT term_surface, expansion, kind_guess, doc, quote FROM term_evidence WHERE definition_form = 'explicit' \
             AND expansion IS NOT NULL AND expansion != '' ORDER BY doc, term_surface, expansion",
            &[],
        )
        .map_err(store_err)?;
    Ok(rows
        .iter()
        .map(|r| Term {
            surface: row_str(r, "term_surface").unwrap_or("").to_string(),
            expansion: row_str(r, "expansion").unwrap_or("").to_string(),
            kind_guess: row_str(r, "kind_guess").unwrap_or("").to_string(),
            doc: row_str(r, "doc").unwrap_or("").to_string(),
            quote: row_str(r, "quote").unwrap_or("").to_string(),
        })
        .collect())
}

fn store_err(e: Error) -> Error {
    e
}

/// The registry entities with their forms.
///
/// # Errors
/// Storage errors.
pub fn load_known(store: &dyn Store) -> R<Vec<Known>> {
    let mut by: BTreeMap<String, Known> = BTreeMap::new();
    for r in store
        .query(
            "SELECT entity_id, type_id, name FROM entities ORDER BY entity_id",
            &[],
        )
        .map_err(store_err)?
    {
        let id = row_str(&r, "entity_id").unwrap_or("").to_string();
        by.insert(
            id.clone(),
            Known {
                entity_id: id,
                type_id: row_str(&r, "type_id").unwrap_or("").to_string(),
                name: row_str(&r, "name").unwrap_or("").to_string(),
                forms: Vec::new(),
            },
        );
    }
    for r in store
        .query(
            "SELECT entity_id, alias FROM entity_aliases ORDER BY entity_id, alias",
            &[],
        )
        .map_err(store_err)?
    {
        if let Some(k) = by.get_mut(row_str(&r, "entity_id").unwrap_or("")) {
            k.forms.push(row_str(&r, "alias").unwrap_or("").to_string());
        }
    }
    Ok(by.into_values().collect())
}

// ------------------------------------------------------------------------------------------------------------------------- events

/// The sidecar directory of a workspace corpus.
#[must_use]
pub fn dir(corpus_dir: &Path) -> PathBuf {
    corpus_dir.join("anchors")
}

fn anchor_json(a: &Anchor) -> Value {
    json!({"entity_id": a.entity_id, "type": a.type_id, "name": a.name, "kinds": a.kinds, "aliases": a.aliases,
           "docs": a.docs, "evidence": a.evidence.iter().map(|(d, q)| json!({"doc": d, "quote": q})).collect::<Vec<_>>()})
}

fn alias_json(a: &AliasAnchor) -> Value {
    json!({"entity_id": a.entity_id, "alias": a.alias, "kind": a.kind, "docs": a.docs})
}

/// The provisional set: every entity and alias of the live (not undone) events.
#[derive(Debug, Default, Clone)]
pub struct Provisional {
    pub entities: Vec<Value>,
    pub aliases: Vec<Value>,
    /// `{compact key: index into entities}`
    by_form: BTreeMap<String, usize>,
    /// `{compact key: index into aliases}`
    alias_form: BTreeMap<String, usize>,
    /// `{entity_id: [doc ids]}` (the refreshed document lists, newest apply)
    docs: BTreeMap<String, Vec<String>>,
    pub events: Vec<String>,
}

impl Provisional {
    fn build(events: Vec<Value>, docs: BTreeMap<String, Vec<String>>) -> Self {
        let mut p = Self {
            docs,
            ..Self::default()
        };
        let mut evidence_events = Vec::new();
        for e in events {
            p.events.push(e["event_id"].as_str().unwrap_or("").to_string());
            if e.get("evidence").is_some() {
                evidence_events.push(e.clone());
            }
            for a in e["entities"].as_array().into_iter().flatten() {
                let i = p.entities.len();
                for f in a["aliases"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    p.by_form.entry(ckey(f)).or_insert(i);
                }
                p.by_form
                    .entry(ckey(a["entity_id"].as_str().unwrap_or("")))
                    .or_insert(i);
                let mut a = a.clone();
                // R5-3: an event written before tickets and work items were typed Concept reads as Concept
                if scan::ITEM_KINDS.contains(&a["kinds"][0].as_str().unwrap_or("")) && a["type"] == "Project"
                {
                    a["type"] = json!(scan::ITEM_TYPE);
                }
                p.entities.push(a);
            }
            for a in e["aliases"].as_array().into_iter().flatten() {
                let i = p.aliases.len();
                p.alias_form
                    .entry(ckey(a["alias"].as_str().unwrap_or("")))
                    .or_insert(i);
                p.aliases.push(a.clone());
            }
        }
        // WP3-6: `anchors.evidence` events fill the evidence of entities any event holds with none (nothing else), after every
        // entity is known: an evidence event and the event it fills may share a timestamp (a fixed clock), so order cannot decide
        for e in &evidence_events {
            for x in e["evidence"].as_array().into_iter().flatten() {
                let id = x["entity_id"].as_str().unwrap_or("");
                if let Some(a) = p.entities.iter_mut().find(|a| a["entity_id"] == id)
                    && a["evidence"].as_array().is_none_or(Vec::is_empty)
                {
                    a["evidence"] = x["evidence"].clone();
                }
            }
        }
        p
    }

    /// No provisional entity and no alias.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entities.is_empty() && self.aliases.is_empty()
    }

    /// The provisional entity with this id.
    #[must_use]
    pub fn get(&self, entity_id: &str) -> Option<&Value> {
        self.entities.iter().find(|e| e["entity_id"] == entity_id)
    }

    fn docs_of(&self, e: &Value) -> Vec<String> {
        let id = e["entity_id"].as_str().unwrap_or("");
        self.docs.get(id).cloned().unwrap_or_else(|| {
            e["docs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
    }

    /// The provisional matches of a text, best first: a form of a provisional entity (1.0), a provisional alias of a registry entity
    /// (1.0), a first name that exactly one person has, among the registry's persons and the provisional ones, when that person is
    /// provisional (0.9).
    #[must_use]
    pub fn matches(&self, text: &str, known: &[Known]) -> Vec<Value> {
        let k = ckey(text);
        let mut out = Vec::new();
        if k.chars().count() < 2 {
            return out;
        }
        if let Some(&i) = self.by_form.get(&k) {
            let e = &self.entities[i];
            let how = if ckey(e["name"].as_str().unwrap_or("")) == k {
                "provisional_name"
            } else {
                "provisional_alias"
            };
            out.push(self.entry(e, how, 1.0));
        }
        if let Some(&i) = self.alias_form.get(&k) {
            let a = &self.aliases[i];
            let eid = a["entity_id"].as_str().unwrap_or("");
            if let Some(kn) = known.iter().find(|x| x.entity_id == eid) {
                out.push(json!({"entity": {"entity_id": eid, "type": kn.type_id, "name": kn.name, "definition": null},
                                "how": "provisional_alias", "score": 1.0, "provisional": true, "kind": a["kind"],
                                "alias": a["alias"], "docs": a["docs"].as_array().map_or(0, Vec::len)}));
            }
        }
        let t = text.trim();
        let single =
            !t.contains(' ') && t.chars().count() >= 3 && t.chars().next().is_some_and(char::is_uppercase);
        if out.is_empty() && single {
            let first = |n: &str| n.split(' ').next().unwrap_or("").to_string();
            let reg = known
                .iter()
                .filter(|x| x.type_id == "Person" && first(&x.name) == t)
                .count();
            let prov: Vec<&Value> = self
                .entities
                .iter()
                .filter(|e| e["type"] == "Person" && first(e["name"].as_str().unwrap_or("")) == t)
                .collect();
            if reg == 0 && prov.len() == 1 {
                out.push(self.entry(prov[0], "provisional_first_name", 0.9));
            }
        }
        out
    }

    fn entry(&self, e: &Value, how: &str, score: f64) -> Value {
        let docs = self.docs_of(e);
        json!({"entity": {"entity_id": e["entity_id"], "type": e["type"], "name": e["name"], "definition": null},
               "how": how, "score": score, "provisional": true, "kind": e["kinds"][0], "docs": docs.len(),
               "doc_ids": docs.iter().rev().take(20).collect::<Vec<_>>()})
    }

    /// The `provisional` block of an entity page.
    #[must_use]
    pub fn block(&self, e: &Value) -> Value {
        let docs = self.docs_of(e);
        json!({"entity_id": e["entity_id"], "type": e["type"], "name": e["name"], "kinds": e["kinds"], "aliases": e["aliases"],
               "docs": docs.len(), "doc_ids": docs, "evidence": e["evidence"],
               "note": "provisional entity from an identity anchor: used for retrieval and grouping only, never a fact subject"})
    }
}

fn read_json(p: &Path) -> R<Value> {
    let t = std::fs::read_to_string(p).map_err(|e| io(&e, p))?;
    tks_core::json::parse_str(&t).map_err(|e| err(ErrorCode::Internal, format!("{}: {e}", p.display())))
}

fn event_files(d: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(d.join("events"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    v.sort_dyn();
    v
}

fn signature(d: &Path) -> String {
    use std::fmt::Write as _;
    let mut s = String::new();
    for p in event_files(d).into_iter().chain([d.join("docs.json")]) {
        if let Ok(m) = std::fs::metadata(&p) {
            let t = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            let _ = write!(s, "{}:{}:{t};", p.display(), m.len());
        }
    }
    s
}

/// The live events, oldest first (by `created_at`, then id).
///
/// # Errors
/// An unreadable event file.
pub fn live_events(corpus_dir: &Path) -> R<Vec<Value>> {
    let mut ev: Vec<Value> = event_files(&dir(corpus_dir))
        .iter()
        .map(|p| read_json(p))
        .collect::<R<Vec<_>>>()?;
    ev.sort_by_dyn(|a, b| {
        (a["created_at"].as_str(), a["event_id"].as_str())
            .cmp(&(b["created_at"].as_str(), b["event_id"].as_str()))
    });
    Ok(ev)
}

/// `{sidecar dir: (file signature, provisional set)}`
type Cache = BTreeMap<PathBuf, (String, Arc<Provisional>)>;

/// The provisional set of a corpus (cached per process while the sidecar files are unchanged). Empty when there is no sidecar.
#[must_use]
pub fn load(corpus_dir: &Path) -> Arc<Provisional> {
    static C: OnceLock<Mutex<Cache>> = OnceLock::new();
    let d = dir(corpus_dir);
    if !d.is_dir() {
        return Arc::new(Provisional::default());
    }
    let sig = signature(&d);
    let c = C.get_or_init(|| Mutex::new(BTreeMap::new()));
    if let Ok(g) = c.lock()
        && let Some((s, p)) = g.get(&d)
        && *s == sig
    {
        return p.clone();
    }
    let events = live_events(corpus_dir).unwrap_or_default();
    let docs: BTreeMap<String, Vec<String>> = read_json(&d.join("docs.json"))
        .ok()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let p = Arc::new(Provisional::build(events, docs));
    if let Ok(mut g) = c.lock() {
        g.insert(d, (sig, p.clone()));
    }
    p
}

// ------------------------------------------------------------------------------------------------------------------------- plan / apply / undo

/// The new anchors of a workspace: the scan minus what the registry or a live event already holds; plus the staged `owns` / `uses`
/// rows that touch a new anchor (they stay staged: no edge is created) and the counts.
///
/// # Errors
/// Storage and file errors.
pub fn plan(ws: &Workspace, store: &dyn Store) -> R<Value> {
    let pol = policy(ws.root.as_deref(), &ws.corpus_dir);
    refuse_problem(&pol)?;
    let docs = load_docs(&ws.corpus_dir)?;
    let terms = load_terms(store)?;
    let known = load_known(store)?;
    let sc = scan::scan(&docs, &terms, &known, &pol.cfg);
    let live = Provisional::build(live_events(&ws.corpus_dir)?, BTreeMap::new());
    let new: Vec<&Anchor> = sc
        .anchors
        .iter()
        .filter(|a| {
            live.get(&a.entity_id).is_none() && !a.aliases.iter().any(|f| live.by_form.contains_key(&ckey(f)))
        })
        .collect();
    let new_alias: Vec<&AliasAnchor> = sc
        .aliases
        .iter()
        .filter(|a| !live.alias_form.contains_key(&ckey(&a.alias)))
        .collect();
    let forms: BTreeSet<String> = new
        .iter()
        .flat_map(|a| a.aliases.iter().map(|f| ckey(f)))
        .collect();
    let mut edges: BTreeMap<String, i64> = BTreeMap::new();
    if store.has_table("staged_facts")? {
        for r in store.query(
            "SELECT predicate, coalesce(subject_surface, subject) AS s, coalesce(object_surface, object) AS o FROM staged_facts \
             WHERE status = 'open' AND predicate IN ('owns', 'uses') ORDER BY fact_id",
            &[],
        )? {
            let hit = [row_str(&r, "s"), row_str(&r, "o")]
                .iter()
                .any(|x| forms.contains(&ckey(x.unwrap_or(""))));
            if hit {
                *edges.entry(row_str(&r, "predicate").unwrap_or("").to_string()).or_insert(0) += 1;
            }
        }
    }
    let mut by_kind: BTreeMap<String, i64> = BTreeMap::new();
    let mut by_type: BTreeMap<String, i64> = BTreeMap::new();
    for a in &new {
        *by_kind.entry(a.kinds[0].clone()).or_insert(0) += 1;
        *by_type.entry(a.type_id.clone()).or_insert(0) += 1;
    }
    let mut alias_kind: BTreeMap<String, i64> = BTreeMap::new();
    for a in &new_alias {
        *alias_kind.entry(a.kind.clone()).or_insert(0) += 1;
    }
    let total_edges: i64 = edges.values().sum();
    Ok(json!({
        "policy": {"anchors": if pol.on {"provisional"} else {"off"}, "kinds": pol.cfg.kinds, "service_names": pol.cfg.service_names.len()},
        "rule_version": RULE_VERSION,
        "counts": {"documents": docs.len(), "registry_entities": known.len(), "live_provisional": live.entities.len(),
                   "new_entities": new.len(), "by_kind": by_kind, "by_type": by_type,
                   "new_aliases": new_alias.len(), "aliases_by_kind": alias_kind, "conflicts": sc.conflicts.len(),
                   "edges_withheld": {"owns": edges.get("owns").copied().unwrap_or(0), "uses": edges.get("uses").copied().unwrap_or(0), "total": total_edges},
                   "facts_promoted": 0, "review_groups_changed": 0},
        "entities": new.iter().map(|a| anchor_json(a)).collect::<Vec<_>>(),
        "aliases": new_alias.iter().map(|a| alias_json(a)).collect::<Vec<_>>(),
        "conflicts": sc.conflicts.iter().map(|c| json!({"entity_id": c.entity_id, "entity_name": c.entity_name, "anchor": c.anchor, "kind": c.kind})).collect::<Vec<_>>(),
    }))
}

fn write_atomic(p: &Path, text: &str) -> R<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| io(&e, d))?;
    }
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, text).map_err(|e| io(&e, &tmp))?;
    std::fs::rename(&tmp, p).map_err(|e| io(&e, p))
}

/// Append one line to `anchors/log.jsonl` through the shared append (D04: a torn last line is moved aside first; synced).
fn log(d: &Path, line: &Value) -> R<()> {
    std::fs::create_dir_all(d).map_err(|e| io(&e, d))?;
    let p = d.join("log.jsonl");
    let text = format!("{}\n", tks_core::pyjson::dumps_compact(line, false));
    tks_core::jsonl::append(
        &p,
        text.as_bytes(),
        tks_core::jsonl::Opts {
            private: false,
            sync: true,
        },
    )
    .map(|_| ())
    .map_err(|e| io(&e, &p))
}

/// Rewrite `docs.json`: the documents of every live provisional entity, from the current corpus.
fn refresh_docs(ws: &Workspace, live: &Provisional) -> R<()> {
    let d = dir(&ws.corpus_dir);
    if live.entities.is_empty() {
        let p = d.join("docs.json");
        if p.exists() {
            std::fs::remove_file(&p).map_err(|e| io(&e, &p))?;
        }
        return Ok(());
    }
    let docs = load_docs(&ws.corpus_dir)?;
    let mut out = Map::new();
    let anchors: Vec<Anchor> = live
        .entities
        .iter()
        .map(|e| Anchor {
            entity_id: e["entity_id"].as_str().unwrap_or("").to_string(),
            kinds: e["kinds"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            type_id: String::new(),
            name: String::new(),
            aliases: e["aliases"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            docs: Vec::new(),
            evidence: Vec::new(),
        })
        .collect();
    for (id, ds) in scan::documents_of(&docs, &anchors) {
        out.insert(id, json!(ds));
    }
    write_atomic(
        &d.join("docs.json"),
        &tks_core::pyjson::dumps_indent(&Value::Object(out), 0),
    )
}

/// Apply a plan (or the current one): ONE event holding every new entity and alias. Nothing new: no event.
///
/// # Errors
/// `CONFLICT` when the policy is off; file errors.
pub fn apply(ws: &Workspace, store: &dyn Store, plan_v: Option<&Value>) -> R<Value> {
    let pol = policy(ws.root.as_deref(), &ws.corpus_dir);
    if !pol.on {
        return Err(err(
            ErrorCode::InvalidPolicy,
            "policies.poc.entities.anchors is off: no provisional entity is created",
        ));
    }
    refuse_problem(&pol)?;
    let owned;
    let p = if let Some(p) = plan_v {
        p
    } else {
        owned = plan(ws, store)?;
        &owned
    };
    let live = Provisional::build(live_events(&ws.corpus_dir)?, BTreeMap::new());
    let ents: Vec<Value> = p["entities"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| live.get(a["entity_id"].as_str().unwrap_or("")).is_none())
        .cloned()
        .collect();
    let als: Vec<Value> = p["aliases"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| {
            !live
                .alias_form
                .contains_key(&ckey(a["alias"].as_str().unwrap_or("")))
        })
        .cloned()
        .collect();
    if ents.is_empty() && als.is_empty() {
        return Ok(json!({"event_id": null, "entities": 0, "aliases": 0, "note": "nothing new"}));
    }
    let at = ws.now_iso();
    let body = json!({"entities": ents, "aliases": als});
    let mut h = Sha256::new();
    h.update(at.as_bytes());
    h.update(tks_core::pyjson::dumps_compact(&body, false).as_bytes());
    let digest = h.finalize();
    let event_id = digest.iter().take(12).fold(String::from("anc-"), |mut acc, b| {
        use std::fmt::Write as _;
        let _ = write!(acc, "{b:02x}");
        acc
    });
    let ev = json!({"event_id": event_id, "op": "anchors.apply", "created_at": at, "rule_version": RULE_VERSION,
                    "policy": p["policy"], "counts": {"entities": ents.len(), "aliases": als.len()},
                    "entities": body["entities"], "aliases": body["aliases"]});
    let d = dir(&ws.corpus_dir);
    write_atomic(
        &d.join("events").join(format!("{event_id}.json")),
        &tks_core::pyjson::dumps_indent(&ev, 1),
    )?;
    log(
        &d,
        &json!({"event_id": event_id, "op": "anchors.apply", "at": at, "entities": ents.len(), "aliases": als.len()}),
    )?;
    let now = Provisional::build(live_events(&ws.corpus_dir)?, BTreeMap::new());
    refresh_docs(ws, &now)?;
    Ok(
        json!({"event_id": event_id, "entities": ents.len(), "aliases": als.len(), "live_provisional": now.entities.len()}),
    )
}

/// WP3-6: the live provisional entities whose stored evidence is empty (an event written while the scan took no quote from a
/// `possible_hr` document, before HR-0 / WP2-2) and the evidence the current scan finds for the same id. Only the evidence: no new
/// entity, alias, type, name or document list. An anchor the scan no longer finds, or finds with no evidence, is counted apart.
///
/// # Errors
/// Storage and file errors.
pub fn evidence_plan(ws: &Workspace, store: &dyn Store) -> R<Value> {
    let pol = policy(ws.root.as_deref(), &ws.corpus_dir);
    let live = Provisional::build(live_events(&ws.corpus_dir)?, BTreeMap::new());
    let empty: Vec<&Value> = live
        .entities
        .iter()
        .filter(|a| a["evidence"].as_array().is_none_or(Vec::is_empty))
        .collect();
    let (mut fill, mut gone, mut still) = (Vec::new(), 0usize, 0usize);
    if !empty.is_empty() {
        let docs = load_docs(&ws.corpus_dir)?;
        let terms = load_terms(store)?;
        let known = load_known(store)?;
        let sc = scan::scan(&docs, &terms, &known, &pol.cfg);
        for a in &empty {
            let id = a["entity_id"].as_str().unwrap_or("");
            match sc.anchors.iter().find(|x| x.entity_id == id) {
                Some(x) if !x.evidence.is_empty() => fill.push(json!({"entity_id": id,
                    "evidence": x.evidence.iter().map(|(d, q)| json!({"doc": d, "quote": q})).collect::<Vec<_>>()})),
                Some(_) => still += 1,
                None => gone += 1,
            }
        }
    }
    Ok(
        json!({"policy": {"anchors": if pol.on {"provisional"} else {"off"}}, "rule_version": RULE_VERSION,
              "counts": {"live_provisional": live.entities.len(), "empty_evidence": empty.len(), "fill": fill.len(),
                         "scan_finds_no_evidence": still, "scan_finds_no_anchor": gone},
              "evidence": fill}),
    )
}

/// WP3-6: write [`evidence_plan`]'s evidence as ONE event (`op: anchors.evidence`, undone like any event with [`undo`]). Nothing to
/// fill: no event.
///
/// # Errors
/// `INVALID_POLICY` when the policy is off; storage and file errors.
pub fn evidence_apply(ws: &Workspace, store: &dyn Store) -> R<Value> {
    let p = evidence_plan(ws, store)?;
    if p["policy"]["anchors"] == "off" {
        return Err(err(
            ErrorCode::InvalidPolicy,
            "policies.poc.entities.anchors is off: no provisional entity is changed",
        ));
    }
    let fill = p["evidence"].as_array().cloned().unwrap_or_default();
    if fill.is_empty() {
        return Ok(json!({"event_id": null, "evidence": 0, "note": "nothing to fill"}));
    }
    let at = ws.now_iso();
    let mut h = Sha256::new();
    h.update(at.as_bytes());
    h.update(b"anchors.evidence");
    h.update(tks_core::pyjson::dumps_compact(&Value::Array(fill.clone()), false).as_bytes());
    let event_id = h
        .finalize()
        .iter()
        .take(12)
        .fold(String::from("anc-"), |mut acc, b| {
            use std::fmt::Write as _;
            let _ = write!(acc, "{b:02x}");
            acc
        });
    let ev = json!({"event_id": event_id, "op": "anchors.evidence", "created_at": at, "rule_version": RULE_VERSION,
                    "counts": {"entities": 0, "aliases": 0, "evidence": fill.len()}, "evidence": fill});
    let d = dir(&ws.corpus_dir);
    write_atomic(
        &d.join("events").join(format!("{event_id}.json")),
        &tks_core::pyjson::dumps_indent(&ev, 1),
    )?;
    log(
        &d,
        &json!({"event_id": event_id, "op": "anchors.evidence", "at": at, "evidence": fill.len()}),
    )?;
    Ok(json!({"event_id": event_id, "evidence": fill.len()}))
}

/// Undo one apply event: its file moves to `anchors/undone/`; the provisional set is the others' union again.
///
/// # Errors
/// `NOT_FOUND` for an event that is not live.
pub fn undo(ws: &Workspace, event_id: &str) -> R<Value> {
    let d = dir(&ws.corpus_dir);
    let src = d.join("events").join(format!("{event_id}.json"));
    if event_id.contains('/') || !src.is_file() {
        return Err(err(
            ErrorCode::NotFound,
            format!("no live anchors event {event_id}"),
        ));
    }
    let ev = read_json(&src)?;
    let dst = d.join("undone").join(format!("{event_id}.json"));
    if let Some(p) = dst.parent() {
        std::fs::create_dir_all(p).map_err(|e| io(&e, p))?;
    }
    std::fs::rename(&src, &dst).map_err(|e| io(&e, &dst))?;
    let at = ws.now_iso();
    log(&d, &json!({"event_id": event_id, "op": "anchors.undo", "at": at}))?;
    let now = Provisional::build(live_events(&ws.corpus_dir)?, BTreeMap::new());
    refresh_docs(ws, &now)?;
    Ok(
        json!({"event_id": event_id, "entities": ev["counts"]["entities"], "aliases": ev["counts"]["aliases"],
              "live_provisional": now.entities.len()}),
    )
}

/// The events of a workspace: live and undone, with their counts.
///
/// # Errors
/// File errors.
pub fn list(ws: &Workspace) -> R<Value> {
    let d = dir(&ws.corpus_dir);
    let mut out = Vec::new();
    for e in live_events(&ws.corpus_dir)? {
        out.push(json!({"event_id": e["event_id"], "created_at": e["created_at"], "state": "live", "counts": e["counts"]}));
    }
    let mut undone: Vec<PathBuf> = std::fs::read_dir(d.join("undone"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    undone.sort_dyn();
    for p in undone {
        let e = read_json(&p)?;
        out.push(json!({"event_id": e["event_id"], "created_at": e["created_at"], "state": "undone", "counts": e["counts"]}));
    }
    Ok(json!({"events": out}))
}

// ------------------------------------------------------------------------------------------------------------------------- read side

/// `entities.search` with the provisional matches of its text under `provisional` (only when the policy is on and there is a match:
/// otherwise the result is unchanged). `matches` is never changed, so every caller that reads it (recall's subjects) is unchanged.
pub fn augment_search(
    root: Option<&Path>,
    corpus_dir: &Path,
    args: &Map<String, Value>,
    known: &[Known],
    res: &mut Value,
) {
    if !dir(corpus_dir).is_dir() || !policy(root, corpus_dir).on {
        return;
    }
    let Some(text) = args.get("text").and_then(Value::as_str) else {
        return;
    };
    let p = load(corpus_dir);
    if p.is_empty() {
        return;
    }
    let ms = p.matches(text, known);
    if !ms.is_empty()
        && let Some(o) = res.as_object_mut()
    {
        o.insert("provisional".into(), Value::Array(ms));
    }
}

/// The provisional entity an `entities.get` names: its id (`anchor:...`) or a surface that is one of its forms.
#[must_use]
pub fn lookup_get(
    root: Option<&Path>,
    corpus_dir: &Path,
    args: &Map<String, Value>,
    known: &[Known],
) -> Option<Value> {
    if !dir(corpus_dir).is_dir() || !policy(root, corpus_dir).on {
        return None;
    }
    let p = load(corpus_dir);
    if p.is_empty() {
        return None;
    }
    if let Some(id) = args.get("entity_id").and_then(Value::as_str) {
        return p.get(id).map(|e| p.block(e));
    }
    let s = args.get("surface").and_then(Value::as_str)?;
    let m = p.matches(s, known);
    let first = m.iter().find(|x| {
        x["how"] != "provisional_alias" || p.get(x["entity"]["entity_id"].as_str().unwrap_or("")).is_some()
    })?;
    p.get(first["entity"]["entity_id"].as_str().unwrap_or(""))
        .map(|e| p.block(e))
}
