//! Adapters of the rustG worker: everything that needs a database or a workspace. Same pattern as the other `adapters_*` files
//! (decode the language-neutral `input`, call the crates, encode the neutral result), plus a small harness that is the Rust twin of
//! `conformance/runner/kbharness.py`: a temporary workspace and database built from a case's `spec`, and a neutral snapshot of it.
//!
//! Functions: `extract.store_session`, `commitments.apply_doc|eval|staged_with_suggestions|rebind`, `workspace.canon|workspace_id|
//! policies|iso|lock_sequence`, `idempotency.check_key|request_sha256|audit_id|sequence`, `store.migrate|readonly|ensure_columns`.

#![allow(clippy::unnecessary_wraps)]

use crate::adapters_f::{CM_REASONS, EX_REASONS, Reason, reason_class};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use tks_core::{Error, ErrorCode, Fault};
use tks_engine::{commitments, extract};
use tks_store::{OpenMode, SqliteStore, Store, row_str};
use tks_validate::Rejection;
use tks_workspace::idempotency::{self, check_key};
use tks_workspace::{Clock, SettableClock, Workspace, WorkspacePolicies, canon, iso, parse_iso};

pub type Adapter = fn(&Value) -> Result<Value, Fault>;

pub const ADAPTERS: &[(&str, Adapter)] = &[
    ("extract.store_session", x_store_session),
    ("commitments.apply_doc", cm_apply_doc),
    ("commitments.eval", cm_eval),
    ("commitments.staged_with_suggestions", cm_staged_with_suggestions),
    ("commitments.rebind", cm_rebind),
    ("workspace.canon", ws_canon),
    ("workspace.workspace_id", ws_workspace_id),
    ("workspace.policies", ws_policies),
    ("workspace.iso", ws_iso),
    ("workspace.lock_sequence", ws_lock_sequence),
    ("idempotency.check_key", id_check_key),
    ("idempotency.request_sha256", id_request_sha),
    ("idempotency.audit_id", id_audit_id),
    ("idempotency.sequence", id_sequence),
    ("store.migrate", st_migrate),
    ("store.readonly", st_readonly),
    ("store.ensure_columns", st_ensure_columns),
];

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    ADAPTERS.iter().find(|(f, _)| *f == function).map(|(_, a)| *a)
}

/// `reason_class` plus the class pocfix4 added to the reference's tables: a wrong JSON type is `bad_type`.
fn reason_of(msg: &str, table: &[Reason]) -> &'static str {
    if msg.starts_with("bad type:") {
        "bad_type"
    } else {
        reason_class(msg, table)
    }
}

pub(crate) fn other(e: &Error) -> Fault {
    Fault::new(tks_core::FaultKind::Other, format!("{}: {}", e.code, e.message))
}

fn str_of(i: &Value, key: &str) -> Result<String, Fault> {
    i.get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| Fault::missing_key(key.to_string()))
}

pub(crate) fn list<'a>(i: &'a Value, key: &str) -> &'a [Value] {
    i.get(key)
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
}

// ================================================================================================= the knowledge-base harness

/// `kbharness.KB`: a temporary workspace + database from a case `spec`.
pub(crate) struct Kb {
    pub(crate) dir: tempfile::TempDir,
    pub(crate) ws: Workspace,
    pub(crate) store: SqliteStore,
    pub(crate) errors: Vec<Value>,
}

pub(crate) fn meta_of(date: &str, typ: &str, doc: &str) -> Value {
    json!({"date": date, "type": typ, "file": format!("{doc}.md")})
}

pub(crate) fn s_or<'a>(v: &'a Value, k: &str, d: &'a str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or(d)
}

pub(crate) fn add_spec_entity(store: &SqliteStore, e: &Value) -> Result<(), Fault> {
    let name = s_or(e, "name", "");
    let mut aliases: Vec<String> = list(e, "aliases")
        .iter()
        .filter_map(|a| a.as_str().map(str::to_string))
        .collect();
    if !aliases.iter().any(|a| a == name) {
        aliases.insert(0, name.to_string());
    }
    store
        .add_entity(s_or(e, "entity_id", ""), s_or(e, "type", ""), name, &aliases)
        .map_err(|x| other(&x))?;
    if let Some(d) = e
        .get("definition")
        .and_then(Value::as_str)
        .filter(|d| !d.is_empty())
    {
        store
            .set_definition(s_or(e, "entity_id", ""), Some(d))
            .map_err(|x| other(&x))?;
    }
    Ok(())
}

pub(crate) fn stage_candidate(kb: &mut Kb, st: &Value) -> Result<(), Fault> {
    let mut f = st.get("fact").cloned().unwrap_or_else(|| json!({}));
    let date = s_or(st, "date", "2026-03-01").to_string();
    let m = f
        .as_object_mut()
        .ok_or_else(|| Fault::invalid_type("fact is not an object"))?;
    m.entry("predicate").or_insert(json!("owns"));
    m.entry("qualifiers").or_insert(json!({}));
    m.entry("object_kind").or_insert(json!("entity"));
    m.entry("valid_from").or_insert(json!(date));
    m.entry("time_resolution")
        .or_insert(json!("DEFAULTED_TO_OBSERVED"));
    m.entry("assertion_mode").or_insert(json!("OBSERVATION"));
    m.entry("supersedes").or_insert(Value::Null);
    let doc = s_or(st, "doc", "x");
    let meta = meta_of(&date, s_or(st, "type", "STT_SUMMARY"), doc);
    let reg = tks_engine::registry::StoreRegistry::new(&kb.store);
    let res = tks_validate::extract::validate_fact(&f, s_or(st, "text", ""), &meta, &reg);
    reg.check().map_err(|e| other(&e))?;
    match res {
        Ok(fact) => {
            let mut fv = fact.to_value();
            extract::store_fact(&kb.store, &mut fv, doc).map_err(|e| other(&e))?;
        }
        Err(Rejection::Rejected(msg)) => kb.errors.push(json!({"doc": doc, "error": msg})),
        Err(Rejection::BadType(msg)) => kb
            .errors
            .push(json!({"doc": doc, "error": msg, "code": "BAD_TYPE"})),
        Err(Rejection::Fault(f)) => return Err(f),
    }
    Ok(())
}

pub(crate) fn apply_commitment_doc(kb: &mut Kb, c: &Value) -> Result<(), Fault> {
    let doc = s_or(c, "doc", "d1");
    let meta = meta_of(s_or(c, "date", "2026-03-01"), s_or(c, "type", "STT_SUMMARY"), doc);
    let obj = json!({"records": c.get("records").cloned().unwrap_or_else(|| json!([])),
                     "entities": c.get("entities").cloned().unwrap_or_else(|| json!([]))});
    let mut errs = Vec::new();
    let mut stats = commitments::DocStats::default();
    commitments::apply_doc(
        &kb.store,
        &kb.ws,
        commitments::DocInput {
            id: doc,
            meta: &meta,
            text: s_or(c, "text", ""),
        },
        &obj,
        &mut errs,
        &mut stats,
    )
    .map_err(|e| other(&e))?;
    kb.errors.extend(
        errs.iter()
            .map(|e| json!({"doc": doc, "error": e.get("error").cloned().unwrap_or(Value::Null)})),
    );
    Ok(())
}

impl Kb {
    pub(crate) fn open(spec: &Value) -> Result<Self, Fault> {
        let dir = tempfile::tempdir().map_err(|e| Fault::new(tks_core::FaultKind::Other, e.to_string()))?;
        let corpus = dir.path().join("corpus");
        std::fs::create_dir_all(corpus.join("docs"))
            .map_err(|e| Fault::new(tks_core::FaultKind::Other, e.to_string()))?;
        for (f, c) in [("seed.json", "{}"), ("manifest.json", "{}")] {
            std::fs::write(corpus.join(f), c)
                .map_err(|e| Fault::new(tks_core::FaultKind::Other, e.to_string()))?;
        }
        let db = dir.path().join("t.db");
        let ws = Workspace::at(&db, &corpus, Some(dir.path().to_path_buf()), Some("conf2"));
        let store =
            SqliteStore::open(&db, OpenMode::ReadWrite, "2026-12-09T00:00:00Z").map_err(|e| other(&e))?;
        store.ensure_commitments().map_err(|e| other(&e))?;
        let mut kb = Self {
            dir,
            ws,
            store,
            errors: Vec::new(),
        };
        for e in list(spec, "entities") {
            add_spec_entity(&kb.store, e)?;
        }
        for s in list(spec, "noise") {
            if let Some(s) = s.as_str() {
                kb.store
                    .add_ignore_surface(s, "2026-01-01T00:00:00Z")
                    .map_err(|e| other(&e))?;
            }
        }
        for st in list(spec, "staged") {
            stage_candidate(&mut kb, st)?;
        }
        for c in list(spec, "commitments") {
            apply_commitment_doc(&mut kb, c)?;
        }
        Ok(kb)
    }
}

pub(crate) fn rows_json(store: &dyn Store, sql: &str) -> Result<Vec<Value>, Fault> {
    Ok(store
        .query(sql, &[])
        .map_err(|e| other(&e))?
        .into_iter()
        .map(Value::Object)
        .collect())
}

/// `kbharness.snapshot`: a neutral, timestamp-free, id-free picture of the knowledge base.
pub(crate) fn snapshot(kb: &Kb) -> Result<Value, Fault> {
    let st = &kb.store;
    let mut alias: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for r in st.aliases_all().map_err(|e| other(&e))? {
        alias
            .entry(row_str(&r, "entity_id").unwrap_or_default().into())
            .or_default()
            .push(row_str(&r, "alias").unwrap_or_default().into());
    }
    let defs = rows_json(
        st,
        "SELECT entity_id, type_id, name, definition FROM entities ORDER BY entity_id",
    )?;
    let ents: Vec<Value> = defs
        .iter()
        .map(|r| {
            let id = r["entity_id"].as_str().unwrap_or_default();
            let mut a = alias.get(id).cloned().unwrap_or_default();
            a.sort();
            json!({"entity_id": id, "type": r["type_id"], "name": r["name"], "aliases": a, "definition": r["definition"]})
        })
        .collect();
    let clar: Vec<Value> = rows_json(
        st,
        "SELECT surface, status, entity_id FROM clarifications ORDER BY surface",
    )?;
    let staged: Vec<Value> = rows_json(
        st,
        "SELECT subject_surface, predicate, object_surface, object, status, reject_reason, flags FROM staged_facts \
         ORDER BY subject_surface, predicate, object, source_doc",
    )?
    .iter()
    .map(|r| {
        let obj = if r["object_surface"].as_str().is_some_and(|s| !s.is_empty()) { r["object_surface"].clone() } else { r["object"].clone() };
        json!({"subject": r["subject_surface"], "predicate": r["predicate"], "object": obj, "status": r["status"],
               "reason": r["reject_reason"], "flags": r["flags"]})
    })
    .collect();
    let facts: Vec<Value> = rows_json(
        st,
        "SELECT subject, predicate, object FROM facts ORDER BY subject, predicate, object, source_doc",
    )?;
    let commits = commitments_snapshot(st)?;
    let auto: Vec<Value> = if st.has_table("auto_decisions").map_err(|e| other(&e))? {
        rows_json(st, "SELECT surface, state, action, entity_id, confidence, detail FROM auto_decisions ORDER BY surface, state")?
            .iter()
            .map(|r| {
                let q = match r["confidence"].as_f64() {
                    Some(c) => tks_core::numeric::q3(c).map_or(Value::Null, |v| json!(v)),
                    None => Value::Null,
                };
                let held = matches!(r["state"].as_str(), Some("held" | "contradicted" | "auto_contradicted"));
                json!({"surface": r["surface"], "state": r["state"], "action": r["action"], "entity_id": r["entity_id"],
                       "confidence_q3": q, "detail": if held { r["detail"].clone() } else { Value::Null }})
            })
            .collect()
    } else {
        Vec::new()
    };
    let audits: Vec<Value> = rows_json(st, "SELECT source, action, answer, undone_at FROM review_audit ORDER BY seq")?
        .iter()
        .map(|r| json!({"source": r["source"], "action": r["action"], "answer": r["answer"], "undone": !r["undone_at"].is_null()}))
        .collect();
    let mut statuses: BTreeMap<String, u64> = BTreeMap::new();
    // the LIVE events (append-only log: reverted events and the reverts are not state; RE-2)
    let events =
        tks_registry::read(&kb.ws.corpus_dir.join("registry_log.jsonl"), true).map_err(|e| other(&e))?;
    for e in tks_registry::live(&events) {
        *statuses.entry(e.status().unwrap_or("?").to_string()).or_default() += 1;
    }
    let refs: Vec<Value> = if st.has_table("entity_external_refs").map_err(|e| other(&e))? {
        rows_json(
            st,
            "SELECT entity_id, source, ext_id FROM entity_external_refs ORDER BY entity_id, source, ext_id",
        )?
    } else {
        Vec::new()
    };
    let ignore = st.ignore_surfaces_list().map_err(|e| other(&e))?;
    let _ = &kb.dir;
    Ok(
        json!({"external_refs": refs, "entities": ents, "clarifications": clar, "staged": staged, "facts": facts,
              "commitments": commits, "ignore": ignore, "auto_decisions": auto, "audits": audits, "registry_log": statuses}),
    )
}

fn commitments_snapshot(st: &dyn Store) -> Result<Vec<Value>, Fault> {
    if !st.has_table("commitments").map_err(|e| other(&e))? {
        return Ok(Vec::new());
    }
    rows_json(
        st,
        "SELECT text, owner_surface, owner_entity_id, subject_surface, subject_entity_id FROM commitments ORDER BY text",
    )
}

// ================================================================================================= extract / commitments

fn x_store_session(i: &Value) -> Result<Value, Fault> {
    let spec = json!({"entities": i.get("registry").cloned().unwrap_or_else(|| json!([])),
                      "noise": i.get("noise").cloned().unwrap_or_else(|| json!([]))});
    let kb = Kb::open(&spec)?;
    let default_meta = json!({"date": "2026-03-01", "type": "STT_SUMMARY", "file": "n.md"});
    let meta = i
        .get("meta")
        .filter(|m| !m.is_null())
        .unwrap_or(&default_meta)
        .clone();
    let text = str_of(i, "text")?;
    let mut out = Vec::new();
    for cand in list(i, "cands") {
        let reg = tks_engine::registry::StoreRegistry::new(&kb.store);
        let res = tks_validate::extract::validate_fact(cand, &text, &meta, &reg);
        reg.check().map_err(|e| other(&e))?;
        match res {
            Ok(f) => {
                let mut fv = f.to_value();
                extract::store_fact(&kb.store, &mut fv, "n").map_err(|e| other(&e))?;
                out.push(
                    json!({"staged": fv["staged"], "flags": fv["flags"], "reason": fv["reject_reason"]}),
                );
            }
            Err(Rejection::Rejected(m) | Rejection::BadType(m)) => {
                out.push(json!({"rejected": reason_of(&m, EX_REASONS)}));
            }
            Err(Rejection::Fault(f)) => return Err(f),
        }
    }
    Ok(json!({"results": out, "state": snapshot(&kb)?}))
}

fn cm_apply_doc(i: &Value) -> Result<Value, Fault> {
    let kb = Kb::open(&json!({"entities": i.get("registry").cloned().unwrap_or_else(|| json!([]))}))?;
    let doc = s_or(i, "doc", "d1");
    let meta = meta_of(s_or(i, "date", "2026-03-01"), s_or(i, "type", "STT_SUMMARY"), doc);
    let obj = i.get("obj").cloned().ok_or_else(|| Fault::missing_key("obj"))?;
    let mut errors = Vec::new();
    let mut stats = commitments::DocStats::default();
    let text = str_of(i, "text")?;
    let (kept, dropped) = commitments::apply_doc(
        &kb.store,
        &kb.ws,
        commitments::DocInput {
            id: doc,
            meta: &meta,
            text: &text,
        },
        &obj,
        &mut errors,
        &mut stats,
    )
    .map_err(|e| other(&e))?;
    let sql = "SELECT kind, text, owner_surface, owner_entity_id, subject_surface, subject_entity_id, due, due_raw, status, \
         due_confidence, due_end, flags FROM commitments ORDER BY kind, text";
    let rows = rows_json(&kb.store, sql)?;
    let staged = rows_json(
        &kb.store,
        "SELECT surface, doc, type_guess, quote FROM staged_entities ORDER BY surface, doc",
    )?;
    let mut st = Map::new();
    for (k, n) in [
        ("owners_unverified", stats.owners_unverified),
        ("due_unresolved", stats.due_unresolved),
        ("stated_by", stats.stated_by),
        ("owners_inferred_author", stats.owners_inferred_author),
        ("owners_tbd", stats.owners_tbd),
        ("owners_composite", stats.owners_composite),
        ("dues_resolved_postpass", stats.dues_resolved_postpass),
        ("dues_period", stats.dues_period),
    ] {
        if n > 0 {
            st.insert(k.into(), json!(n));
        }
    }
    // present only when a stored row has a writer (owner3): the other cases keep their shape
    let writers = rows_json(
        &kb.store,
        "SELECT kind, text, stated_by, stated_at FROM commitments WHERE stated_by IS NOT NULL ORDER BY kind, text",
    )?;
    let mut out = json!({"kept": kept, "entities_dropped": dropped,
              "errors": errors.iter().map(|e| json!({"index": e["index"],
                          "reason": reason_of(e["error"].as_str().unwrap_or_default(), CM_REASONS)})).collect::<Vec<_>>(),
              "stats": st, "commitments": rows, "staged_entities": staged});
    if !writers.is_empty() {
        out["stated"] = Value::Array(writers);
    }
    Ok(out)
}

fn cm_eval(i: &Value) -> Result<Value, Fault> {
    let kb = Kb::open(
        &json!({"entities": i.get("registry").cloned().unwrap_or_else(|| json!([])),
                              "commitments": i.get("commitments").cloned().unwrap_or_else(|| json!([]))}),
    )?;
    let gold = i.get("gold").ok_or_else(|| Fault::missing_key("gold"))?;
    let mode = |key: &str| i.get(key).and_then(Value::as_str).filter(|m| !m.is_empty());
    let bad = |what: &str| {
        Fault::new(
            tks_core::FaultKind::InvalidValue,
            format!("{what} must be one of its modes"),
        )
    };
    let owner = commitments::OwnerMode::parse(mode("owner_mode").unwrap_or("strict"))
        .map_err(|_| bad("owner_mode"))?;
    let due =
        commitments::DueMode::parse(mode("due_mode").unwrap_or("strict")).map_err(|_| bad("due_mode"))?;
    let lines = commitments::eval_modes(&kb.store, gold, owner, due).map_err(|e| other(&e))?;
    Ok(json!(lines))
}

fn cm_staged_with_suggestions(i: &Value) -> Result<Value, Fault> {
    let kb = Kb::open(
        &json!({"entities": i.get("registry").cloned().unwrap_or_else(|| json!([])),
                              "commitments": i.get("commitments").cloned().unwrap_or_else(|| json!([]))}),
    )?;
    let min_docs = usize::try_from(i.get("min_docs").and_then(Value::as_u64).unwrap_or(1)).unwrap_or(1);
    let limit = usize::try_from(i.get("limit").and_then(Value::as_u64).unwrap_or(25)).unwrap_or(25);
    let generic = i.get("include_generic").is_some_and(tks_core::pyval::truthy);
    let (rows, clusters) =
        commitments::staged_with_suggestions(&kb.store, min_docs, limit, generic).map_err(|e| other(&e))?;
    let q3 = |x: f64| tks_core::numeric::q3(x).map(|v| json!(v));
    let mut out_rows = Vec::new();
    for r in rows {
        let sg = match &r.suggestion {
            None => Value::Null,
            Some(p) => json!({"entity_id": p.entity_id, "score_q3": q3(p.score)?, "band": p.band}),
        };
        out_rows.push(
            json!({"surface": r.surface, "docs": r.docs, "type_guess": r.type_guess, "suggestion": sg}),
        );
    }
    let out_clusters: Vec<Value> = clusters
        .iter()
        .map(|c| json!({"head": c.head, "members": c.members.iter().map(|m| m.surface.clone()).collect::<Vec<_>>(), "doc_count": c.doc_count}))
        .collect();
    Ok(json!({"rows": out_rows, "clusters": out_clusters}))
}

fn cm_rebind(i: &Value) -> Result<Value, Fault> {
    let kb = Kb::open(
        &json!({"entities": i.get("registry").cloned().unwrap_or_else(|| json!([])),
                              "commitments": i.get("commitments").cloned().unwrap_or_else(|| json!([]))}),
    )?;
    let before = commitments_snapshot(&kb.store)?;
    for e in list(i, "add") {
        add_spec_entity(&kb.store, e)?;
    }
    let done = commitments::rebind(&kb.store).map_err(|e| other(&e))?;
    let again = commitments::rebind(&kb.store).map_err(|e| other(&e))?;
    let mut bound: Vec<(String, String)> = done
        .iter()
        .map(|d| (d.side.to_string(), d.entity.clone()))
        .collect();
    bound.sort();
    Ok(
        json!({"before": before, "bound": bound.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
              "second_run": again.len(), "after": commitments_snapshot(&kb.store)?}),
    )
}

// ================================================================================================= workspace

fn ws_canon(i: &Value) -> Result<Value, Fault> {
    Ok(json!(canon(
        i.get("obj").ok_or_else(|| Fault::missing_key("obj"))?
    )))
}

fn ws_workspace_id(i: &Value) -> Result<Value, Fault> {
    let mut ws = Workspace::at("/x/out/t.db", "/x/corpus", Some("/x/out".into()), Some("x"));
    ws.name = str_of(i, "name")?;
    ws.created_at = str_of(i, "created_at")?;
    Ok(json!(ws.workspace_id()))
}

fn ws_policies(i: &Value) -> Result<Value, Fault> {
    match WorkspacePolicies::from_value(i.get("d")) {
        Ok(p) => Ok(json!({"policies": p.to_value()})),
        Err(f) => Ok(json!({"rejected": match f.kind {
            tks_core::FaultKind::InvalidType => "TypeError",
            tks_core::FaultKind::MissingKey => "KeyError",
            _ => "ValueError",
        }})),
    }
}

fn ws_iso(i: &Value) -> Result<Value, Fault> {
    let v = i.get("epoch").ok_or_else(|| Fault::missing_key("epoch"))?;
    // `datetime.fromtimestamp(x)` rounds to the microsecond and `strftime` drops it: whole seconds, floor
    let e = match (v.as_i64(), v.as_f64()) {
        (Some(n), _) => n,
        #[allow(clippy::cast_possible_truncation)]
        (None, Some(f)) => ((f * 1e6).round() / 1e6).floor() as i64,
        _ => return Err(Fault::invalid_type("epoch must be a number")),
    };
    Ok(json!(iso(e)))
}

fn ws_lock_sequence(i: &Value) -> Result<Value, Fault> {
    let dir = tempfile::tempdir().map_err(|e| Fault::new(tks_core::FaultKind::Other, e.to_string()))?;
    std::fs::create_dir_all(dir.path().join("corpus"))
        .map_err(|e| Fault::new(tks_core::FaultKind::Other, e.to_string()))?;
    let names: Vec<String> = i.get("handles").and_then(Value::as_array).map_or_else(
        || vec!["a".to_string(), "b".to_string()],
        |a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
    );
    let handles: BTreeMap<String, Workspace> = names
        .into_iter()
        .map(|n| {
            (
                n,
                Workspace::at(
                    dir.path().join("t.db"),
                    dir.path().join("corpus"),
                    Some(dir.path().to_path_buf()),
                    Some("lock"),
                ),
            )
        })
        .collect();
    let mut held: BTreeMap<String, tks_workspace::LockGuard> = BTreeMap::new();
    let mut out = Vec::new();
    for st in list(i, "steps") {
        let h = str_of(st, "h")?;
        match s_or(st, "op", "") {
            "acquire" => {
                let ws = handles.get(&h).ok_or_else(|| Fault::missing_key(h.clone()))?;
                let timeout = st.get("timeout").and_then(Value::as_f64).unwrap_or(0.0);
                match ws.lock(timeout, 0.05) {
                    Ok(g) => {
                        held.insert(h.clone(), g);
                        out.push(json!({"h": h, "acquired": true}));
                    }
                    Err(e) => out.push(json!({"h": h, "acquired": false, "error": e.code.as_str(), "retryable": e.retryable,
                                              "retry_after_seconds": e.retry_after_seconds, "http_status": e.http_status()})),
                }
            }
            "release" => {
                let had = held.remove(&h).is_some();
                out.push(json!({"h": h, "released": had}));
            }
            _ => {}
        }
    }
    Ok(json!({"steps": out}))
}

// ================================================================================================= idempotency

fn id_check_key(i: &Value) -> Result<Value, Fault> {
    let Some(key) = i.get("key").and_then(Value::as_str) else {
        return Ok(json!({"rejected": "INVALID_REQUEST"}));
    };
    Ok(match check_key(key) {
        Ok(k) => json!({"key": k}),
        Err(e) => json!({"rejected": e.code.as_str()}),
    })
}

fn id_request_sha(i: &Value) -> Result<Value, Fault> {
    Ok(json!(idempotency::request_sha256(
        i.get("request").ok_or_else(|| Fault::missing_key("request"))?
    )))
}

fn id_audit_id(i: &Value) -> Result<Value, Fault> {
    Ok(json!(idempotency::audit_id(
        &str_of(i, "operation")?,
        &str_of(i, "key")?,
        &str_of(i, "sha")?
    )))
}

fn id_sequence(i: &Value) -> Result<Value, Fault> {
    let start =
        parse_iso(&str_of(i, "start")?).ok_or_else(|| Fault::invalid_value("start is not a timestamp"))?;
    let clock = SettableClock::at(start);
    let kb = Kb::open(&json!({}))?;
    let pol = WorkspacePolicies::from_value(i.get("policies"))?;
    let ws = kb.ws.with_policies(pol).with_clock(Arc::new(clock.clone()));
    let mut calls = 0_u64;
    let mut out = Vec::new();
    for st in list(i, "steps") {
        if let Some(s) = st.get("advance_seconds").and_then(Value::as_i64) {
            clock.advance(s);
            out.push(json!({"op": "advance", "now": iso(Clock::now_epoch(&clock))}));
            continue;
        }
        if st.get("op").and_then(Value::as_str) == Some("prune") {
            let n = idempotency::prune(&kb.store, &ws, st.get("days").and_then(Value::as_i64))
                .map_err(|e| other(&e))?;
            out.push(json!({"op": "prune", "deleted": n}));
            continue;
        }
        let operation = s_or(st, "operation", "op.a").to_string();
        let key = st.get("key").and_then(Value::as_str);
        let request = st.get("request").cloned().unwrap_or(Value::Null);
        let failing = st.get("fail").is_some_and(tks_core::pyval::truthy);
        let res = idempotency::run(&kb.store, &ws, &operation, key, &request, || {
            calls += 1;
            if failing {
                return Err(Error::new(ErrorCode::Internal, "boom"));
            }
            Ok(json!({"echo": request, "n": calls}))
        });
        match res {
            Ok((r, rc)) => out.push(json!({"result": r, "fn_calls": calls,
                "receipt": rc.map_or(Value::Null, |x| json!({"replayed": x.replayed, "at": x.at, "key": x.idempotency_key}))})),
            Err(e) if e.code == ErrorCode::Internal && failing => out.push(json!({"error": "fn_failed", "fn_calls": calls})),
            Err(e) => out.push(json!({"error": e.code.as_str(), "fn_calls": calls})),
        }
    }
    let stored = rows_json(
        &kb.store,
        "SELECT operation, idempotency_key, created_at FROM idempotency_keys ORDER BY operation, idempotency_key",
    )?;
    Ok(json!({"steps": out, "stored": stored}))
}

// ================================================================================================= store

/// Create a legacy-shaped database file with the given DDL and rows (no migration, no pragma, as `sqlite3.connect` does).
fn legacy_file(path: &std::path::Path, ddl: &[Value], rows: &[Value]) -> Result<(), Fault> {
    let bad = |e: &Error| other(e);
    let st = SqliteStore::open_raw(path).map_err(|e| bad(&e))?;
    for d in ddl.iter().chain(rows.iter()) {
        st.execute_batch(d.as_str().unwrap_or_default())
            .map_err(|e| bad(&e))?;
    }
    Ok(())
}

fn st_migrate(i: &Value) -> Result<Value, Fault> {
    let dir = tempfile::tempdir().map_err(|e| Fault::new(tks_core::FaultKind::Other, e.to_string()))?;
    let db = dir.path().join("legacy.db");
    legacy_file(&db, list(i, "legacy_ddl"), list(i, "legacy_rows"))?;
    let tables: Vec<String> = i.get("report_tables").and_then(Value::as_array).map_or_else(
        || {
            ["facts", "staged_facts", "clarifications", "entities"]
                .map(String::from)
                .to_vec()
        },
        |a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
    );
    let extra: Vec<String> = i.get("has_tables").and_then(Value::as_array).map_or_else(
        || {
            ["work_items", "leases", "idempotency_keys", "auto_decisions"]
                .map(String::from)
                .to_vec()
        },
        |a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
    );
    let mut out = Map::new();
    for rnd in 1..=2 {
        let st =
            SqliteStore::open(&db, OpenMode::ReadWrite, "2026-12-09T00:00:00Z").map_err(|e| other(&e))?;
        let mut columns = Map::new();
        let mut rows = Map::new();
        for t in &tables {
            columns.insert(t.clone(), json!(st.columns(t).map_err(|e| other(&e))?));
            let n = st
                .query(&format!("SELECT COUNT(*) n FROM {t}"), &[])
                .map_err(|e| other(&e))?;
            rows.insert(t.clone(), n.first().map_or(Value::Null, |r| r["n"].clone()));
        }
        let mut has = Map::new();
        for t in &extra {
            has.insert(t.clone(), json!(st.has_table(t).map_err(|e| other(&e))?));
        }
        out.insert(
            format!("open{rnd}"),
            json!({"columns": columns, "rows": rows, "has_tables": has}),
        );
    }
    let same = out.get("open1") == out.get("open2");
    out.insert("idempotent".into(), json!(same));
    Ok(Value::Object(out))
}

fn st_readonly(i: &Value) -> Result<Value, Fault> {
    let dir = tempfile::tempdir().map_err(|e| Fault::new(tks_core::FaultKind::Other, e.to_string()))?;
    let db = dir.path().join("t.db");
    if i.get("legacy_ddl").is_some_and(tks_core::pyval::truthy) {
        legacy_file(&db, list(i, "legacy_ddl"), &[])?;
    } else {
        drop(SqliteStore::open(&db, OpenMode::ReadWrite, "t").map_err(|e| other(&e))?);
    }
    let st = match SqliteStore::open(&db, OpenMode::ReadOnly, "") {
        Ok(s) => s,
        Err(e) if e.code == ErrorCode::NotFound => return Ok(json!({"open": "missing"})),
        Err(e) => return Err(other(&e)),
    };
    let mut out = Map::new();
    out.insert("open".into(), json!("ok"));
    let wanted: Vec<String> = i.get("has_tables").and_then(Value::as_array).map_or_else(
        || {
            ["facts", "work_items", "idempotency_keys"]
                .map(String::from)
                .to_vec()
        },
        |a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
    );
    let mut has = Map::new();
    for t in &wanted {
        has.insert(t.clone(), json!(st.has_table(t).map_err(|e| other(&e))?));
    }
    out.insert("has_tables".into(), Value::Object(has));
    let cols = if st.has_table("entities").map_err(|e| other(&e))? {
        json!(st.columns("entities").map_err(|e| other(&e))?)
    } else {
        Value::Null
    };
    out.insert("entity_columns".into(), cols);
    out.insert(
        "write".into(),
        json!(match st.add_entity("x", "Person", "X", &[]) {
            Ok(()) => "allowed",
            Err(e) if e.code == ErrorCode::ReadOnly => "read_only",
            Err(e) => return Err(other(&e)),
        }),
    );
    if i.get("missing").is_some_and(tks_core::pyval::truthy) {
        out.insert(
            "missing".into(),
            json!(
                match SqliteStore::open(dir.path().join("nope.db"), OpenMode::ReadOnly, "") {
                    Ok(_) => "opened",
                    Err(_) => "FileNotFoundError",
                }
            ),
        );
    }
    Ok(Value::Object(out))
}

fn st_ensure_columns(i: &Value) -> Result<Value, Fault> {
    let st = SqliteStore::open(":memory:", OpenMode::ReadWrite, "t").map_err(|e| other(&e))?;
    st.execute_batch("CREATE TABLE t_x (a TEXT)")
        .map_err(|e| other(&e))?;
    for c in list(i, "pre") {
        st.execute_batch(&format!(
            "ALTER TABLE t_x ADD COLUMN {} TEXT",
            c.as_str().unwrap_or_default()
        ))
        .map_err(|e| other(&e))?;
    }
    st.execute_batch("INSERT INTO t_x (a) VALUES ('keep')")
        .map_err(|e| other(&e))?;
    let cols: Vec<(String, String)> = i
        .get("cols")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                .collect()
        })
        .unwrap_or_default();
    let refs: Vec<(&str, &str)> = cols.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    st.ensure_columns("t_x", &refs).map_err(|e| other(&e))?;
    st.ensure_columns("t_x", &refs).map_err(|e| other(&e))?;
    Ok(json!({"columns": st.columns("t_x").map_err(|e| other(&e))?,
              "row": rows_json(&st, "SELECT a FROM t_x")?}))
}
