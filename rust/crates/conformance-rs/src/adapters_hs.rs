//! rustH adapters (role s): `registry.replay` (D57: alias chains in the registry replay).

use crate::adapters::Adapter;
use serde_json::{Map, Value, json};
use tks_core::{Error, ErrorCode, Fault};
use tks_engine::facade::{FacadeError, Tks};
use tks_engine::seed::seed;
use tks_store::Store;
use tks_store::statedump::{canonical_json, logical_state};
use tks_workspace::Workspace;

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    match function {
        "registry.replay" => Some(reg_replay),
        _ => None,
    }
}

fn other(e: &Error) -> Fault {
    Fault::code(e.code, e.message.clone())
}

/// A refusal of the facade keeps its spec code as the case `kind` (`NOT_FOUND`, `INVALID_REQUEST`).
fn facade(e: &FacadeError) -> Fault {
    ErrorCode::parse(&e.kind).map_or_else(
        || Fault::new(tks_core::FaultKind::Other, format!("{}: {}", e.kind, e.message)),
        |c| Fault::code(c, e.message.clone()),
    )
}

fn io(e: &std::io::Error) -> Fault {
    Fault::new(tks_core::FaultKind::Other, e.to_string())
}

fn state_json(store: &dyn Store) -> Result<(Value, String), Fault> {
    let state = logical_state(store).map_err(|e| other(&e))?;
    let text = canonical_json(&state);
    Ok((state, text))
}

/// `registry.replay`: a workspace with `seed` and `events` (`registry_log.jsonl` lines) is opened (opening replays the log), the
/// replay is run a second time on the same database and once more on a rebuilt database.
fn reg_replay(i: &Value) -> Result<Value, Fault> {
    let dir = tempfile::tempdir().map_err(|e| io(&e))?;
    let ws = Workspace::create(dir.path(), Some("replay"), None, None, false, i.get("seed"))
        .map_err(|e| other(&e))?;
    let log = ws.corpus_dir.join("registry_log.jsonl");
    let mut raw = String::new();
    for e in i
        .get("events")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
    {
        raw.push_str(&tks_core::pyval::py_json_dumps(e));
        raw.push('\n');
    }
    std::fs::write(&log, &raw).map_err(|e| io(&e))?;
    let kb = Tks::open(ws.clone(), false).map_err(|e| facade(&e))?;
    let (_, first) = state_json(&kb.store)?;
    seed(&kb.store, &ws.corpus_dir).map_err(|e| other(&e))?;
    let (state, again) = state_json(&kb.store)?;
    let rows = |sql: &str| kb.store.query(sql, &[]).map_err(|e| other(&e));
    let entities: Vec<Value> = rows("SELECT entity_id, type_id, name FROM entities ORDER BY entity_id")?
        .iter()
        .map(|r| json!([r["entity_id"], r["type_id"], r["name"]]))
        .collect();
    let mut aliases: Map<String, Value> = Map::new();
    for r in rows("SELECT entity_id, alias FROM entity_aliases ORDER BY entity_id, alias")? {
        let key = r["entity_id"].as_str().unwrap_or_default().to_string();
        if let Value::Array(a) = aliases.entry(key).or_insert_with(|| json!([])) {
            a.push(r["alias"].clone());
        }
    }
    let notes: Vec<Value> = state
        .get("replay_notes")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .map(|n| json!([n["old_value"], n["new_value"]]))
        .collect();
    let rebuilt = {
        let kb2 = kb.rebuild_db().map_err(|e| facade(&e))?;
        state_json(&kb2.store)?.1
    };
    let log_unchanged = std::fs::read_to_string(&log).map_err(|e| io(&e))? == raw;
    Ok(json!({
        "entities": entities, "aliases": aliases, "notes": notes, "log_unchanged": log_unchanged,
        "second_replay_same": again == first, "rebuild_same": rebuilt == first,
    }))
}
