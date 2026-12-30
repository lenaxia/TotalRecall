//! `tasks_jsonl --work DIR < scenario.json > result.json`: run a work-item scenario through `tks-tasks` and dump the work-item
//! state after every step. The differential driver (`conformance/runner/rust/fuzz_hw.py`) runs the same scenario through
//! `tks.api.TKS` and compares the two outputs.
//!
//! Scenario: `{"setup": {"start_time", "seed", "policies", "cfg"}, "steps": [{"n", "op", "args"}]}` with the ops of
//! `tks_tasks::adapt::TASK_OPS` plus `ingest_doc`, `advance_clock` and `dump`.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use tks_engine::facade::Tks;
use tks_tasks::PassConfig;
use tks_tasks::adapt::{TASK_OPS, dump_state, run_op};
use tks_workspace::{Clock, SettableClock, Workspace, WorkspacePolicies, iso, parse_iso};

fn fail(msg: &str) -> ExitCode {
    eprintln!("tasks_jsonl: {msg}");
    ExitCode::from(2)
}

fn err_json(kind: &str, message: &str) -> Value {
    json!({"kind": kind, "message": message})
}

#[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one interpreter loop
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(work) = args
        .iter()
        .position(|a| a == "--work")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
    else {
        return fail("usage: tasks_jsonl --work DIR < scenario.json");
    };
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        return fail("cannot read stdin");
    }
    let Ok(sc) = tks_core::json::parse_str(&tks_textnorm::lone::rewrite_lone_surrogates(&input)) else {
        return fail("stdin is not JSON");
    };
    let setup = &sc["setup"];
    let corpus = work.join("corpus");
    let made = std::fs::create_dir_all(corpus.join("docs"))
        .and_then(|()| std::fs::write(corpus.join("seed.json"), setup["seed"].to_string()))
        .and_then(|()| std::fs::write(corpus.join("manifest.json"), "{}"));
    if made.is_err() {
        return fail("cannot write the workspace files");
    }
    let clock = SettableClock::at(
        setup
            .get("start_time")
            .and_then(Value::as_str)
            .and_then(parse_iso)
            .unwrap_or(0),
    );
    let mut ws = Workspace::at(work.join("t.db"), &corpus, Some(work.clone()), Some("corpus"));
    ws.policies = WorkspacePolicies::from_value(setup.get("policies")).unwrap_or_default();
    ws = ws.with_clock(Arc::new(clock.clone()));
    let cfg = PassConfig::default().with_overrides(setup.get("cfg").unwrap_or(&Value::Null));
    let mut tks = match Tks::open(ws.clone(), false) {
        Ok(t) => t,
        Err(e) => return fail(&format!("cannot open the workspace: {}", e.message)),
    };
    let mut results: BTreeMap<i64, Value> = BTreeMap::new();
    let mut out = Vec::new();
    for st in sc["steps"].as_array().cloned().unwrap_or_default() {
        let n = st["n"].as_i64().unwrap_or(0);
        let op = st["op"].as_str().unwrap_or_default().to_string();
        let a = st.get("args").cloned().unwrap_or_else(|| json!({}));
        let s = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let r: Result<Value, Value> = if TASK_OPS.contains(&op.as_str()) {
            run_op(&tks.store, &ws, &cfg, &op, &a, &results)
                .map_err(|e| err_json(e.code.as_str(), &e.message))
        } else if op == "ingest_doc" {
            tks.ingest_doc(
                &s("text"),
                &s("source"),
                &s("date"),
                a.get("doc_id").and_then(Value::as_str),
                a.get("doc_type").and_then(Value::as_str).unwrap_or("STT_SUMMARY"),
                None,
            )
            .map(|mut v| {
                let nonempty = v["prompt"].as_str().is_some_and(|p| !p.is_empty());
                v["prompt"] = json!(if nonempty { "nonempty" } else { "empty" });
                v
            })
            .map_err(|e| err_json(&e.kind, &e.message))
        } else if op == "advance_clock" {
            clock.advance(a["seconds"].as_i64().unwrap_or(0));
            Ok(json!({"now": iso(Clock::now_epoch(&clock))}))
        } else if op == "redo" {
            tks_tasks::adapt::run_redo(&tks.store, &ws, &cfg, &a).map_err(|(k, m)| err_json(&k, &m))
        } else if op == "dump" {
            Ok(json!({}))
        } else {
            Err(err_json("other", &format!("unknown op {op}")))
        };
        if let Ok(v) = &r {
            results.insert(n, v.clone());
        }
        let state = dump_state(&tks.store, &ws).unwrap_or_else(|e| json!({"error": e.message}));
        let mut rec = json!({"n": n, "tasks_state": state});
        match r {
            Ok(v) => rec["result"] = v,
            Err(e) => rec["error"] = e,
        }
        out.push(rec);
    }
    println!("{}", json!({"steps": out}));
    ExitCode::SUCCESS
}
