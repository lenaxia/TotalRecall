//! `dates_jsonl`: the line protocol of `conformance/tools/diff_harness.py` for the `dates.*` functions only.
//!
//! stdin: one `{"function": ..., "input": ...}` per line; stdout: one `{"result": ...}` or `{"error": {"kind", "message"}}` per
//! line, same order and count. It exists so the differential sweep against the Python reference does not depend on the other
//! crates of the workspace (`conformance-rs --jsonl` answers the same requests).

use serde_json::{Value, json};
use std::io::{BufRead, Write};

fn answer(line: &str) -> Value {
    let req: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return json!({"error": {"kind": "other", "message": format!("bad request line: {e}")}}),
    };
    let function = req["function"].as_str().unwrap_or("");
    match tks_dates::adapt::call(function, &req["input"]) {
        None => json!({"error": {"kind": "other", "message": format!("not implemented: {function}")}}),
        Some(Ok(v)) => json!({"result": v}),
        Some(Err(f)) => json!({"error": {"kind": f.kind.as_str(), "message": f.message}}),
    }
}

fn main() -> std::process::ExitCode {
    let stdin = std::io::stdin();
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            return std::process::ExitCode::FAILURE;
        };
        if line.trim().is_empty() {
            continue;
        }
        if writeln!(out, "{}", answer(&line)).is_err() {
            return std::process::ExitCode::FAILURE;
        }
    }
    if out.flush().is_err() {
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}
