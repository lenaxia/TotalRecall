//! Provenance and review of auto decisions: `_basis`, `provenance_maps`, `_fmt_decision`, `auto_log`, `confirm_decision`,
//! `auto_review`.

use crate::deps::{cid_of, key_of};
use crate::evaluate::fmt2;
use crate::model::Result;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{BufRead, Write};
use std::path::Path;
use tks_core::pyval::py_str;
use tks_store::{Row, Store, row_str};
use tks_triage::{TriageError, actor, append_log_event, insert_audit, undo_audit};

fn parse(text: Option<&str>, default: Value) -> Value {
    match text.filter(|t| !t.is_empty()) {
        Some(t) => tks_core::json::parse_str(t).unwrap_or(default),
        None => default,
    }
}

fn io_err(e: &std::io::Error) -> tks_core::Error {
    tks_core::Error::new(
        tks_core::ErrorCode::Internal,
        format!("write output: {}", e.kind()),
    )
}

/// `(documents, sources)` an evidence list rests on: distinct non-source documents, sorted distinct source names.
fn doc_and_sources(ev: &Value) -> (usize, Vec<String>) {
    let rows = ev.as_array().map_or(&[][..], Vec::as_slice);
    let is_src = |e: &Value| e.get("origin").and_then(Value::as_str) == Some("source");
    let docs: std::collections::BTreeSet<String> = rows
        .iter()
        .filter(|e| !is_src(e))
        .map(|e| e.get("doc").map_or_else(|| "None".into(), py_str))
        .collect();
    let srcs: std::collections::BTreeSet<String> = rows
        .iter()
        .filter(|e| is_src(e))
        .map(|e| e.get("source").map_or_else(|| "None".into(), py_str))
        .collect();
    (docs.len(), srcs.into_iter().collect())
}

fn confidence_of(d: &Row) -> Option<f64> {
    d.get("confidence").and_then(Value::as_f64)
}

/// `_basis(d)`: `confidence 0.93, 2 docs` / `confidence 0.93, source:people` / `confidence 0.93, 1 doc, source:people`.
#[must_use]
pub fn basis(d: &Row) -> String {
    let ev = parse(row_str(d, "evidence_json"), json!([]));
    let (docs, srcs) = doc_and_sources(&ev);
    let mut bits = vec![format!("confidence {}", fmt2(confidence_of(d).unwrap_or(0.0)))];
    if docs > 0 || srcs.is_empty() {
        bits.push(format!("{docs} doc{}", if docs == 1 { "" } else { "s" }));
    }
    bits.extend(srcs.iter().map(|x| format!("source:{x}")));
    bits.join(", ")
}

/// What the live auto decisions touched: `{facts, records, entities}` -> provenance text. The projection lives on the read side
/// (`tks_engine::readproj::provenance_maps`, `tks/readproj.py`); these names are kept for the callers of this crate.
pub type ProvenanceMaps = tks_engine::read::Provenance;

/// `provenance_maps(store)`: the rows touched by a live auto decision (state `auto` / `auto_contradicted`).
pub fn provenance_maps(store: &dyn Store) -> Result<ProvenanceMaps> {
    tks_engine::readproj::provenance_maps(store)
}

/// `_fmt_decision(d, full)`.
#[must_use]
pub fn fmt_decision(d: &Row, full: bool) -> String {
    let ev = parse(row_str(d, "evidence_json"), json!([]));
    let rule = parse(row_str(d, "rule_json"), json!({}));
    let (docs, srcs) = doc_and_sources(&ev);
    let state = row_str(d, "state").unwrap_or_default();
    let src_txt = if srcs.is_empty() {
        String::new()
    } else {
        format!(", source:{}", srcs.join(", source:"))
    };
    let head = format!(
        "[{state}] {} -> {} ({}) confidence {}, {docs} doc(s){src_txt}, {}",
        tks_core::pyval::py_repr_str(row_str(d, "surface").unwrap_or_default()),
        row_str(d, "entity_id").filter(|s| !s.is_empty()).unwrap_or("-"),
        row_str(d, "action").filter(|s| !s.is_empty()).unwrap_or("flag"),
        fmt2(confidence_of(d).unwrap_or(0.0)),
        row_str(d, "created_at").unwrap_or_default()
    );
    let mut lines = vec![head];
    let rget = |k: &str| rule.get(k).map_or_else(|| "None".to_string(), py_str);
    if rule.as_object().is_some_and(|o| !o.is_empty()) {
        lines.push(format!(
            "    rule: {} strength {} x fidelity {} x consistency {} x match {} x type {} + bonus {} (threshold {})",
            rget("pattern"),
            rget("strength"),
            rget("fidelity"),
            rget("consistency"),
            rget("match_factor"),
            rget("type_factor"),
            rget("bonus"),
            rget("threshold")
        ));
    }
    let detail = row_str(d, "detail").filter(|s| !s.is_empty());
    if let Some(detail) = detail
        && (state == "contradicted" || state == "auto_contradicted")
    {
        lines.push(format!("    FLAG: {detail}"));
    }
    if state == "held" {
        let join = |k: &str, sep: &str| -> String {
            rule.get(k)
                .and_then(Value::as_array)
                .map(|a| a.iter().map(py_str).collect::<Vec<_>>().join(sep))
                .unwrap_or_default()
        };
        lines.push(format!(
            "    HELD: {} - {} source evidence ({}) cannot create an entity on its own; answer it in the queue, or add \
             documents / a glossary row",
            detail.unwrap_or("None"),
            join("trust", "/"),
            join("sources", ", ")
        ));
    }
    let n = if full { 6 } else { 2 };
    for e in ev.as_array().into_iter().flatten().take(n) {
        let quote: String = e
            .get("quote")
            .map_or_else(String::new, py_str)
            .chars()
            .take(200)
            .collect();
        let mut line = format!(
            "    \"{quote}\"  [{}, {}]",
            e.get("doc").map_or_else(|| "None".into(), py_str),
            e.get("pattern").map_or_else(|| "None".into(), py_str)
        );
        if e.get("origin").and_then(Value::as_str) == Some("source") {
            let _ = write!(line, " {}", e.get("trust").map_or_else(|| "None".into(), py_str));
            if let Some(u) = e.get("url").filter(|u| tks_core::pyval::truthy(u)) {
                let _ = write!(line, " {}", py_str(u));
            }
        }
        lines.push(line);
    }
    lines.join("\n")
}

/// `auto_log(store, out, limit)`: print the automatic decisions, newest first; returns the rows shown.
pub fn auto_log(store: &dyn Store, out: &mut dyn Write, limit: i64) -> Result<Vec<Row>> {
    let rows = store.query(
        &format!(
            "SELECT * FROM auto_decisions ORDER BY {} LIMIT ?",
            store.dialect().decision_order(true)
        ),
        &[json!(limit)],
    )?;
    let mut shown = Vec::new();
    for d in rows {
        // a held row of a decided surface is stale
        if row_str(&d, "state") == Some("held")
            && store
                .resolve_entity(row_str(&d, "surface").unwrap_or_default())?
                .is_some()
        {
            continue;
        }
        shown.push(d);
    }
    if shown.is_empty() {
        writeln!(out, "no automatic decisions yet").map_err(|e| io_err(&e))?;
    }
    for d in &shown {
        writeln!(out, "{}", fmt_decision(d, true)).map_err(|e| io_err(&e))?;
    }
    Ok(shown)
}

/// `confirm_decision(store, d, actor, log_dir)`: turn an auto decision into a human decision (status `alias` / `new_entity`).
/// Audited and undoable.
pub fn confirm_decision(
    store: &dyn Store,
    d: &Row,
    who: Option<&str>,
    log_dir: Option<&Path>,
) -> Result<String> {
    let state = row_str(d, "state").unwrap_or_default();
    let audit_id = row_str(d, "audit_id").unwrap_or_default();
    let from_detail: Option<Vec<String>> = if state == "auto" {
        parse(row_str(d, "detail"), json!({}))
            .get("members")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
    } else {
        None
    };
    let audit = store.query(
        "SELECT surfaces_json FROM review_audit WHERE audit_id=?",
        &[json!(audit_id)],
    )?;
    let surfaces: Vec<String> = if let Some(a) = audit.first() {
        parse(row_str(a, "surfaces_json"), json!([]))
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
            .unwrap_or_default()
    } else {
        from_detail
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| vec![row_str(d, "surface").unwrap_or_default().to_string()])
    };
    let decision_id = row_str(d, "decision_id").unwrap_or_default();
    let mut clar = Map::new();
    for f in &surfaces {
        let row = store
            .query("SELECT * FROM clarifications WHERE id=?", &[json!(cid_of(f))])?
            .into_iter()
            .next();
        clar.insert(key_of(f), row.map_or(Value::Null, Value::Object));
    }
    let before = json!({"clarifications": clar, "aliases_added": [], "entity_created": null, "ignore_added": [],
                        "log_lines": [], "auto_states": {decision_id: state}});
    let status = if row_str(d, "action") == Some("new_entity") {
        "new_entity"
    } else {
        "alias"
    };
    for f in &surfaces {
        store.execute(
            "UPDATE clarifications SET status=? WHERE id=? AND status='auto'",
            &[json!(status), json!(cid_of(f))],
        )?;
    }
    store.execute(
        "UPDATE auto_decisions SET state='confirmed' WHERE decision_id=?",
        &[json!(decision_id)],
    )?;
    let entity_txt = row_str(d, "entity_id")
        .filter(|s| !s.is_empty())
        .unwrap_or("None");
    let who = who.map_or_else(|| actor(Some(store)), str::to_string);
    let aid = insert_audit(
        store,
        "auto-review",
        "confirm",
        &surfaces,
        &format!("confirm:{entity_txt}"),
        &before,
        &who,
    )?;
    // supersedes the auto flag on replay; undoing this confirmation removes the line again
    append_log_event(
        store,
        &aid,
        &json!({"status": "auto_confirmed", "surface": row_str(d, "surface"), "surface_key": row_str(d, "surface_key"),
                "decision_id": decision_id, "entity_id": row_str(d, "entity_id"), "action": row_str(d, "action"),
                "decided_at": store.now_iso()}),
        log_dir,
    )?;
    Ok(format!(
        "confirmed {} -> {entity_txt} as a human decision",
        tks_core::pyval::py_repr_str(row_str(d, "surface").unwrap_or_default())
    ))
}

/// `Reader.read(prompt)`: print the prompt, read one line, echo it; `None` at end of input.
fn read_line(inp: &mut dyn BufRead, out: &mut dyn Write, prompt: &str) -> Result<Option<String>> {
    write!(out, "{prompt}").map_err(|e| io_err(&e))?;
    let mut ln = String::new();
    let n = inp.read_line(&mut ln).map_err(|e| {
        tks_core::Error::new(tks_core::ErrorCode::Internal, format!("read input: {}", e.kind()))
    })?;
    if n == 0 {
        writeln!(out).map_err(|e| io_err(&e))?;
        return Ok(None);
    }
    let ln = ln.strip_suffix('\n').unwrap_or(&ln).to_string();
    writeln!(out, "{ln}").map_err(|e| io_err(&e))?;
    Ok(Some(ln))
}

/// `auto_review(store, n, inp, out, log_dir)`: one-key review of auto decisions: `c` confirm, `r` revert, `l` leave (also Enter /
/// `k`), `?` full evidence, `q` quit. Returns the tally.
pub fn auto_review(
    store: &dyn Store,
    n: i64,
    inp: &mut dyn BufRead,
    out: &mut dyn Write,
    log_dir: Option<&Path>,
) -> Result<BTreeMap<String, i64>> {
    let rows = store.query(
        &format!(
            "SELECT * FROM auto_decisions WHERE state IN ('auto_contradicted','auto') AND action IS NOT NULL \
             ORDER BY CASE state WHEN 'auto_contradicted' THEN 0 ELSE 1 END, {} LIMIT ?",
            store.dialect().decision_order(true)
        ),
        &[json!(n)],
    )?;
    let mut tally: BTreeMap<String, i64> = BTreeMap::new();
    writeln!(
        out,
        "auto-review: {} decision(s). keys: c confirm (becomes a human decision) | r revert | l leave | ? evidence | q quit",
        rows.len()
    )
    .map_err(|e| io_err(&e))?;
    'rows: for (i, d) in rows.iter().enumerate() {
        loop {
            writeln!(out, "\n[{}/{}] {}", i + 1, rows.len(), fmt_decision(d, false))
                .map_err(|e| io_err(&e))?;
            let Some(line) = read_line(inp, out, "c/r/l/?/q: ")? else {
                break 'rows;
            };
            let k = line.trim().to_lowercase();
            match k.as_str() {
                "?" => {
                    writeln!(out, "{}", fmt_decision(d, true)).map_err(|e| io_err(&e))?;
                    continue;
                }
                "q" => break 'rows,
                "c" => {
                    writeln!(out, "  -> {}", confirm_decision(store, d, None, log_dir)?)
                        .map_err(|e| io_err(&e))?;
                    *tally.entry("confirmed".into()).or_default() += 1;
                }
                "r" => match undo_audit(store, row_str(d, "audit_id").unwrap_or_default(), log_dir) {
                    Ok(msg) => {
                        writeln!(out, "  -> {msg}").map_err(|e| io_err(&e))?;
                        *tally.entry("reverted".into()).or_default() += 1;
                    }
                    Err(TriageError::Decision(e)) => {
                        writeln!(out, "  NOT reverted: {e}").map_err(|e| io_err(&e))?;
                        continue;
                    }
                    Err(TriageError::Store(e)) => return Err(e),
                },
                "l" | "k" | "" => {
                    *tally.entry("left".into()).or_default() += 1;
                }
                _ => {
                    writeln!(out, "unknown key").map_err(|e| io_err(&e))?;
                    continue;
                }
            }
            break;
        }
    }
    let summary = if tally.is_empty() {
        "no decisions".to_string()
    } else {
        tally
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    writeln!(out, "\nsummary: {summary}").map_err(|e| io_err(&e))?;
    Ok(tally)
}
