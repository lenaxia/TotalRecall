//! The conformance harness ops of package c for `l1.session` (`conformance/runner/adapters_ops.py` `_harness`, `adapters_rare.py`): what
//! the reference's CLIs do to a workspace between two Level-1 calls. [`harness`] answers `None` for an op it does not own.
//!
//! * `set_policies {policies}`: the workspace policies from here on; `{policies: <the poc policies>}`;
//! * `backlog.run {dry_run?}`, `backlog.rerun {dry_run?}`, `backlog.rerun_undo {event_id}`;
//! * `rebuild {swap?, settle?, max_rounds?}`: the database again from the files (seed + replay, term evidence, extract apply, commitments
//!   apply, reconcile, settle) -> `{equal, differs, counts, reconcile, settle_rounds?}`; `swap`: it becomes the live database;
//! * `registry.append {lines}`, `registry.migrate {dry_run?}`, `docs.remove {external_key}`.

use crate::Result;
use serde_json::{Map, Value, json};
use std::io::Write as _;
use std::path::Path;
use tks_core::SortDyn;
use tks_core::{Error, ErrorCode};
use tks_engine::facade::Tks;
use tks_store::{Store, row_i64};
use tks_workspace::WorkspacePolicies;

fn internal(what: &str, e: impl std::fmt::Display) -> Error {
    Error::new(ErrorCode::Internal, format!("{what}: {e}"))
}

fn flag(a: &Value, k: &str) -> bool {
    a.get(k).is_some_and(tks_core::pyval::truthy)
}

/// The harness op `op` of package c, or `None` when it is not one.
pub fn harness(tks: &mut Tks, op: &str, args: &Value, tmp: &Path, n: usize) -> Option<Result<Value>> {
    Some(match op {
        "set_policies" => set_policies(tks, args),
        "backlog.run" => crate::backlog::run_with(&tks.store, &tks.ws, flag(args, "dry_run"), None, None)
            .map(|r| tks_core::pyval::sorted_keys(&r.to_value())),
        "backlog.rerun" => {
            crate::backlog_rerun::rerun(&tks.store, &tks.ws, flag(args, "dry_run"), None, true)
        }
        "backlog.rerun_undo" => match args.get("event_id").and_then(Value::as_str) {
            Some(id) => crate::backlog_rerun::rerun_undo(&tks.store, &tks.ws, id),
            None => Err(Error::new(ErrorCode::InvalidRequest, "event_id")),
        },
        "rebuild" => rebuild(tks, args, tmp, n),
        "registry.append" => registry_append(tks, args),
        "registry.migrate" => crate::ops::migrate_workspace(&tks.store, &tks.ws, flag(args, "dry_run")),
        "docs.remove" => docs_remove(tks, args),
        _ => return None,
    })
}

fn set_policies(tks: &mut Tks, args: &Value) -> Result<Value> {
    let pol = WorkspacePolicies::from_value(args.get("policies"))
        .map_err(|f| Error::new(ErrorCode::InvalidRequest, f.message))?;
    tks.ws = tks.ws.with_policies(pol);
    let v = tks.ws.policies.to_value();
    Ok(json!({"policies": v.get("poc").cloned().unwrap_or(Value::Null)}))
}

fn registry_append(tks: &Tks, args: &Value) -> Result<Value> {
    let lines = args
        .get("lines")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(tks.ws.registry_log())
        .map_err(|e| internal("open registry log", e))?;
    let mut buf = String::new();
    for ln in &lines {
        match ln {
            Value::String(s) => buf.push_str(s),
            v => buf.push_str(&tks_core::pyval::py_json_dumps_sorted(v)),
        }
        buf.push('\n');
    }
    f.write_all(buf.as_bytes())
        .map_err(|e| internal("write registry log", e))?;
    Ok(json!({"lines": lines.len()}))
}

fn doc_id(x: &str) -> String {
    if x.starts_with("doc_") {
        x.to_string()
    } else {
        tks_engine::revisions::new_doc_id(x)
    }
}

fn docs_remove(tks: &Tks, args: &Value) -> Result<Value> {
    let did = doc_id(args.get("external_key").and_then(Value::as_str).unwrap_or(""));
    let mp = tks.ws.corpus_dir.join("manifest.json");
    let text = std::fs::read_to_string(&mp).map_err(|e| internal("read manifest", e))?;
    let mut man: Map<String, Value> = serde_json::from_str(&text).map_err(|e| internal("manifest", e))?;
    let meta = man.shift_remove(&did);
    if let Some(file) = meta.as_ref().and_then(|m| m.get("file")).and_then(Value::as_str) {
        let f = tks.ws.corpus_dir.join("docs").join(file);
        if f.exists() {
            std::fs::remove_file(&f).map_err(|e| internal("remove document", e))?;
        }
    }
    std::fs::write(&mp, tks_core::pyval::py_json_dumps(&Value::Object(man)))
        .map_err(|e| internal("write manifest", e))?;
    Ok(json!({"removed": meta.is_some()}))
}

/// The statedump as `{top-level key: canonical JSON}` (the reference compares `canon(logical_state)` dicts).
fn state_parts(store: &dyn Store) -> Result<Map<String, Value>> {
    let st = tks_store::statedump::logical_state(store)?;
    Ok(st.as_object().cloned().unwrap_or_default())
}

fn count(store: &dyn Store, t: &str) -> Result<i64> {
    Ok(store
        .query(&format!("SELECT COUNT(*) AS n FROM {t}"), &[])?
        .first()
        .and_then(|r| row_i64(r, "n"))
        .unwrap_or(0))
}

fn rebuild(tks: &mut Tks, args: &Value, tmp: &Path, n: usize) -> Result<Value> {
    let live = state_parts(&tks.store)?;
    let db = tmp.join(format!("rebuild-{n:04}.db"));
    let mut ws2 = tks.ws.clone();
    ws2.db_path.clone_from(&db);
    let st = ws2.open_store_raw(false)?;
    tks_engine::seed::seed(&st, &ws2.corpus_dir)?;
    crate::reconcile::sync_term_evidence(&ws2, &st, None)?;
    tks_engine::extract::apply(&ws2, &st)?;
    tks_engine::commitments::apply(&ws2, &st)?;
    let rec = crate::reconcile::reconcile_and_apply(&ws2, &st, None, false)?;
    let rounds = if flag(args, "settle") {
        let max = args
            .get("max_rounds")
            .and_then(Value::as_u64)
            .and_then(|x| usize::try_from(x).ok())
            .unwrap_or(5);
        Some(crate::settle::settle(&st, &ws2, max)?)
    } else {
        None
    };
    let new = state_parts(&st)?;
    let mut keys: Vec<&String> = live.keys().chain(new.keys()).collect();
    keys.sort_dyn();
    keys.dedup();
    let differs: Vec<&String> = keys.into_iter().filter(|k| live.get(*k) != new.get(*k)).collect();
    let mut counts = Map::new();
    for t in [
        "documents",
        "facts",
        "staged_facts",
        "commitments",
        "entities",
        "auto_decisions",
        "clarifications",
    ] {
        counts.insert(t.into(), json!(count(&st, t)?));
    }
    let mut out = json!({"equal": differs.is_empty(), "differs": differs, "counts": counts,
                         "reconcile": {"reconciled": rec.reconciled, "unchanged": rec.unchanged.len()}});
    if let Some(r) = rounds {
        out["settle_rounds"] = json!(r.len());
    }
    drop(st);
    if flag(args, "swap") {
        // both closed first: a closed SQLite file holds its whole state (no -wal beside it)
        drop(std::mem::replace(&mut tks.store, ws2.open_store_raw(false)?));
        for suf in ["-wal", "-shm"] {
            let p = std::path::PathBuf::from(format!("{}{suf}", tks.ws.db_path.display()));
            if p.exists() {
                std::fs::remove_file(&p).map_err(|e| internal("remove wal", e))?;
            }
        }
        std::fs::copy(&db, &tks.ws.db_path).map_err(|e| internal("copy rebuilt database", e))?;
        drop(std::mem::replace(&mut tks.store, tks.ws.open_store_raw(false)?));
    }
    Ok(out)
}
