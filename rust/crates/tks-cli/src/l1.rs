//! `tks l1 serve`: the Level 1 dispatcher (`tks-l1`) over a workspace, one JSON request per input line, one JSON answer per output line.
//!
//! ```text
//! tks l1 serve (--root DIR [--create [--name N] [--seed FILE]] | --db DB --corpus DIR [--out DIR] [--name N] [--no-auto]) [--now ISO] [--cfg JSON] [--no-keys]
//!     {"op": "documents.put", "args": {...}}   ->   {"ok": <result>}  |  {"error": <spec Error envelope>}
//! ```
//!
//! A development and differential tool (no transport, no authentication): the line protocol is what `conformance/runner/rust/diff_docrev_l.py`
//! drives next to the Python `Dispatcher`. `--now` pins the workspace clock; `--cfg` overrides the pass configuration (`{"relations": 1,
//! "chunk_target": 260}`); `--no-keys` is the legacy `require_keys=False`.

use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::sync::Arc;
use tks_engine::facade::Tks;
use tks_l1::Dispatcher;
use tks_tasks::PassConfig;
use tks_workspace::{Clock, Workspace};

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn has(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

/// `tks l1 <command> ...`
pub fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("serve") => serve(&args[1..]),
        _ => Err("usage: tks l1 serve (--root DIR [--create [--name N] [--seed FILE]] | --db DB --corpus DIR [--out DIR] [--name N] [--no-auto]) [--now ISO] [--cfg JSON] [--no-keys]".into()),
    }
}

fn serve(args: &[String]) -> Result<(), String> {
    let root = std::path::PathBuf::from(flag(args, "--root").unwrap_or_default());
    let clock: Option<Arc<dyn Clock>> = match flag(args, "--now") {
        Some(now) => Some(crate::pinned_clock(&now).map_err(|e| e.clone())?),
        None => None,
    };
    if flag(args, "--root").is_none() && flag(args, "--db").is_none() {
        return Err("--root DIR or --db DB --corpus DIR is required".into());
    }
    let ws = if let Some(db) = flag(args, "--db") {
        // a workspace given by its parts (a corpus and a database that exist): `--db DB --corpus DIR [--out DIR] [--name N] [--no-auto]`
        let corpus =
            std::path::PathBuf::from(flag(args, "--corpus").ok_or("--corpus DIR is required with --db")?);
        let out = flag(args, "--out").map(std::path::PathBuf::from);
        let mut ws = Workspace::at(
            std::path::Path::new(&db),
            &corpus,
            out,
            flag(args, "--name").as_deref(),
        );
        if let Some(c) = clock {
            ws = ws.with_clock(c);
        }
        if has(args, "--no-auto") {
            ws.policies.auto_promotion.enabled = false;
        }
        ws
    } else if has(args, "--create") {
        let seed: Option<Value> = match flag(args, "--seed") {
            Some(f) => Some(
                tks_core::json::parse_slice(&std::fs::read(&f).map_err(|e| format!("--seed: {}", e.kind()))?)
                    .map_err(|e| format!("--seed: {e}"))?,
            ),
            None => Some(json!({})),
        };
        Workspace::create(
            &root,
            flag(args, "--name").as_deref(),
            None,
            clock,
            false,
            seed.as_ref(),
        )
        .map_err(|e| e.to_string())?
    } else {
        Workspace::open(&root, false, clock).map_err(|e| e.to_string())?
    };
    let cfg_over: Value = match flag(args, "--cfg") {
        Some(c) => tks_core::json::parse_str(&c).map_err(|e| format!("--cfg: {e}"))?,
        None => Value::Null,
    };
    let cfg = PassConfig::default().with_overrides(&cfg_over);
    // the read side asks for the rows an automatic decision touched; `tks-autopromote` sits above the engine, so the process registers it
    let _ = tks_engine::read::set_provenance_fn(crate::retrieve::provenance_fn);
    let kb = Tks::open(ws, false).map_err(|e| e.message)?;
    let mut d = Dispatcher::new(kb, cfg, !has(args, "--no-keys"));
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line.map_err(|e| e.kind().to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let answer = match tks_core::json::parse_str(&line) {
            Err(e) => json!({"error": {"code": "INVALID_REQUEST", "message": format!("not JSON: {e}")}}),
            Ok(req) => {
                let op = req
                    .get("op")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                match d.call(&op, req.get("args").unwrap_or(&Value::Null)) {
                    Ok(v) => json!({"ok": v}),
                    Err(e) => json!({"error": e.envelope()}),
                }
            }
        };
        writeln!(out, "{answer}").map_err(|e| e.kind().to_string())?;
        out.flush().map_err(|e| e.kind().to_string())?;
    }
    Ok(())
}
