//! `conformance-rs --jsonl`: the line protocol of `conformance/tools/diff_harness.py` (`tks-conformance --jsonl`).
//!
//! stdin: one `{"function": ..., "input": ...}` per line; stdout: one `{"result": ...}` or `{"error": {"kind", "message"}}` per
//! line, same order and count, canonical JSON (sorted keys, ASCII, no whitespace). Only the functions with an adapter answer;
//! another function id is `{"error": {"kind": "other", "message": "not implemented ..."}}`.

use crate::{adapters, load};
use serde_json::{Value, json};
use std::io::{BufRead, Write};

fn answer(line: &str) -> Value {
    let req = match load::parse_line(line) {
        Ok(v) => v,
        Err(e) => return json!({"error": {"kind": "other", "message": format!("bad request line: {e}")}}),
    };
    let function = req["function"].as_str().unwrap_or("");
    let Some(adapter) = adapters::lookup(function) else {
        return json!({"error": {"kind": "other", "message": format!("not implemented: {function}")}});
    };
    match adapter(&req["input"]) {
        Ok(v) => json!({"result": v}),
        Err(f) => json!({"error": {"kind": f.kind.as_str(), "message": f.message}}),
    }
}

/// Serve requests until end of input.
pub fn serve() -> Result<(), String> {
    let stdin = std::io::stdin();
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for line in stdin.lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let text = tks_textnorm::lone::unmark_json_escapes(&tks_core::ids::canonical_json(&answer(&line)));
        writeln!(out, "{text}").map_err(|e| e.to_string())?;
    }
    out.flush().map_err(|e| e.to_string())
}
