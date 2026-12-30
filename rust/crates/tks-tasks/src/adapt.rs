//! JSON glue of the work-item operations: the scenario / line-protocol form (`plan`, `next`, `heartbeat`, `release`, `requeue`,
//! `tasks_status`, `submit_task`) over [`TasksFacade`], and a dump of the work-item state (tables + passes files) for differentials.
//!
//! A step names an earlier result with `from_step` (+ `index` of the item in a `next` result): its `work_item_id` and `lease_id`
//! are the ones the step uses (`conformance/runner/scenario_exec.py::_ref`).

use crate::config::PassConfig;
use crate::facade::TasksFacade;
use crate::tasks::str_list;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use tks_core::SortDyn;
use tks_core::{Error, ErrorCode};
use tks_store::Store;
use tks_workspace::Workspace;

type Result<T> = std::result::Result<T, Error>;

/// The operations of this module.
pub const TASK_OPS: [&str; 8] = [
    "plan",
    "next",
    "heartbeat",
    "release",
    "requeue",
    "tasks_status",
    "submit_task",
    "get",
];

fn task_ref(a: &Value, results: &BTreeMap<i64, Value>) -> Result<(String, String)> {
    let idx = a
        .get("index")
        .and_then(Value::as_u64)
        .and_then(|i| usize::try_from(i).ok())
        .unwrap_or(0);
    let item = a
        .get("from_step")
        .and_then(Value::as_i64)
        .and_then(|n| results.get(&n))
        .and_then(|r| r["items"].get(idx))
        .ok_or_else(|| {
            Error::new(
                ErrorCode::InvalidRequest,
                "from_step does not name a `next` result with that item",
            )
        })?;
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    Ok((text(&item["work_item_id"]), text(&item["lease"]["lease_id"])))
}

/// `scenario_exec._shape_items`: the prompt text itself is not contract (`nonempty` / `empty`).
#[must_use]
pub fn shape_items(mut v: Value) -> Value {
    if let Some(items) = v.get_mut("items").and_then(Value::as_array_mut) {
        for i in items {
            let nonempty = i["prompt"].as_object().is_some_and(|p| !p.is_empty());
            i["prompt"] = json!(if nonempty { "nonempty" } else { "empty" });
        }
    }
    v
}

/// The `step_token` of a `submit_task` step: a literal token, or (`step_token_from_step`) the token of the item of an earlier `next`
/// step (the item at `index`); the second wins (`scenario_exec._op_submit`).
fn step_token_arg(args: &Value, results: &BTreeMap<i64, Value>) -> Result<Option<String>> {
    let literal = args.get("step_token").and_then(Value::as_str).map(str::to_string);
    let Some(n) = args.get("step_token_from_step").and_then(Value::as_i64) else {
        return Ok(literal);
    };
    let idx = args
        .get("index")
        .and_then(Value::as_u64)
        .and_then(|i| usize::try_from(i).ok())
        .unwrap_or(0);
    results
        .get(&n)
        .and_then(|r| r["items"].get(idx))
        .and_then(|i| i["step_token"].as_str())
        .map(|t| Some(t.to_string()))
        .ok_or_else(|| {
            Error::new(
                ErrorCode::InvalidRequest,
                "step_token_from_step does not name a `next` result with a token",
            )
        })
}

/// Differential extension: `tasks.get` of a literal id, of an item of an earlier `next` result (`from_step`, `index`) or of an id of
/// an earlier `plan` result (`from_plan_step`, `index`); the prompt is shaped like the `next` items.
fn op_get(f: &TasksFacade<'_>, args: &Value, results: &BTreeMap<i64, Value>) -> Result<Value> {
    let idx = args
        .get("index")
        .and_then(Value::as_u64)
        .and_then(|i| usize::try_from(i).ok())
        .unwrap_or(0);
    let wid = if let Some(n) = args.get("from_plan_step").and_then(Value::as_i64) {
        results
            .get(&n)
            .and_then(|r| r["work_item_ids"].get(idx))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    } else if args.get("from_step").is_some() {
        task_ref(args, results)?.0
    } else {
        args.get("work_item_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let include = args
        .get("include_prompt")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut v = f.get(&wid, include)?;
    let nonempty = v["work_item"]["prompt"]
        .as_object()
        .is_some_and(|p| !p.is_empty());
    v["work_item"]["prompt"] = json!(if nonempty { "nonempty" } else { "empty" });
    Ok(v)
}

/// Run one work-item step. `args` are the step's arguments, `results` the raw results of the earlier steps by number.
pub fn run_op(
    store: &dyn Store,
    ws: &Workspace,
    cfg: &PassConfig,
    op: &str,
    args: &Value,
    results: &BTreeMap<i64, Value>,
) -> Result<Value> {
    let mut f = TasksFacade::new(store, ws);
    f.cfg = cfg.clone();
    let key = args
        .get("idempotency_key")
        .and_then(Value::as_str)
        .filter(|k| !k.is_empty());
    let text = |k: &str| args.get(k).and_then(Value::as_str);
    let num = |k: &str| args.get(k).and_then(Value::as_i64);
    match op {
        "plan" => f.plan(
            str_list(args.get("doc_ids")).as_deref(),
            str_list(args.get("kinds")).as_deref(),
            key,
        ),
        "next" => f
            .next(
                args.get("worker").unwrap_or(&Value::Null),
                str_list(args.get("kinds")).as_deref(),
                text("doc_id"),
                num("max_items").unwrap_or(1),
                num("lease_seconds"),
                key,
            )
            .map(shape_items),
        "tasks_status" => f.status(text("doc_id")),
        "get" => op_get(&f, args, results),
        "submit_task" | "heartbeat" | "release" | "requeue" => {
            let (wid, lid) = task_ref(args, results)?;
            match op {
                "submit_task" => {
                    let tok = step_token_arg(args, results)?;
                    f.submit(
                        &wid,
                        &lid,
                        args.get("response").unwrap_or(&Value::Null),
                        key,
                        None,
                        tok.as_deref(),
                    )
                }
                "heartbeat" => f.heartbeat(&wid, &lid, num("extend_seconds"), key),
                "release" => f.release(&wid, &lid, text("reason").unwrap_or_default(), text("note"), key),
                _ => f.requeue(&wid, key),
            }
        }
        other => Err(Error::new(
            ErrorCode::InvalidRequest,
            format!("unknown work-item operation {other:?}"),
        )),
    }
}

fn parsed(path: &Path) -> Option<Value> {
    crate::json::read_json(path)
}

fn files_of(dir: &Path, rel: &str, out: &mut Map<String, Value>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.filter_map(std::result::Result::ok).collect();
    entries.sort_by_key_dyn(std::fs::DirEntry::file_name);
    for e in entries {
        let name = e.file_name().to_string_lossy().to_string();
        let path = e.path();
        let rel_name = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        if path.is_dir() {
            if name != "prompts" && name != "redo" {
                files_of(&path, &rel_name, out);
            }
        } else if path.extension().is_some_and(|e| e == "json")
            && let Some(mut v) = parsed(&path)
        {
            strip_volatile(&mut v);
            out.insert(rel_name, v);
        }
    }
}

/// Fields that differ by run, not by behaviour (wall-clock stamps, prompt files).
fn strip_volatile(v: &mut Value) {
    match v {
        Value::Object(m) => {
            for k in [
                "answered_at",
                "prompt_file",
                "prompt_chars",
                "approx_tokens",
                "expects",
                "at",
                "moved_to",
            ] {
                m.remove(k);
            }
            for x in m.values_mut() {
                strip_volatile(x);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(strip_volatile),
        _ => {}
    }
}

/// The work-item state: `work_items`, `leases`, `work_item_responses` (all columns, ordered) and the passes files of every
/// document (parsed JSON; rolling indexes, prompts and wall-clock stamps left out).
pub fn dump_state(store: &dyn Store, ws: &Workspace) -> Result<Value> {
    let table = |sql: &str| -> Result<Value> {
        Ok(Value::Array(
            store.query(sql, &[])?.into_iter().map(Value::Object).collect(),
        ))
    };
    let mut passes = Map::new();
    let base = ws.passes_base().join("passes");
    if let Ok(rd) = std::fs::read_dir(&base) {
        let mut docs: Vec<_> = rd.filter_map(std::result::Result::ok).collect();
        docs.sort_by_key_dyn(std::fs::DirEntry::file_name);
        for d in docs {
            let mut files = Map::new();
            files_of(&d.path(), "", &mut files);
            passes.insert(d.file_name().to_string_lossy().to_string(), Value::Object(files));
        }
    }
    Ok(json!({
        "work_items": table("SELECT * FROM work_items ORDER BY work_item_id")?,
        "leases": table("SELECT * FROM leases ORDER BY lease_id")?,
        "work_item_responses": table("SELECT * FROM work_item_responses ORDER BY response_id")?,
        "term_evidence": table("SELECT * FROM term_evidence ORDER BY term_norm, doc, chunk, quote, definition")?,
        "passes": passes,
    }))
}

/// The `redo` operation of the differential (`passes redo DOC --step STEP`): the reopened step, its dependents and the next step.
/// The error kinds follow the reference's exception classes (`invalid_value` for a `ValueError`).
pub fn run_redo(
    store: &dyn Store,
    ws: &Workspace,
    cfg: &PassConfig,
    args: &Value,
) -> std::result::Result<Value, (String, String)> {
    let fail = |e: Error| {
        let kind = if e.code == ErrorCode::InvalidRequest {
            "invalid_value".to_string()
        } else {
            e.code.as_str().to_string()
        };
        (kind, e.message)
    };
    let t = crate::tasks::Tasks::new(store, ws, cfg.clone()).map_err(fail)?;
    let sess = t
        .session(args.get("doc_id").and_then(Value::as_str).unwrap_or_default())
        .map_err(fail)?;
    let ids = sess.chunk_ids().map_err(fail)?;
    let (stage, cid) =
        crate::redo::parse_step_spec(args.get("step").and_then(Value::as_str), None, None, &ids)
            .map_err(|f| ("invalid_value".to_string(), f.message))?;
    let mut out = crate::redo::redo_step(
        &sess,
        &stage,
        cid.as_deref(),
        &crate::submit::stamp(&ws.now_iso()),
    )
    .map_err(fail)?;
    if let Some(m) = out.as_object_mut() {
        m.shift_remove("moved_to");
    }
    Ok(out)
}
