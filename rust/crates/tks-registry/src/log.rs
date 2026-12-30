//! The registry log's line format (`tks/registry_log.py`): the envelope (`event_id`, `actor`, `decided_at`), ids, and parsing.
//!
//! * `event_id`: `rev-<24 hex>` = `stable_id("rev", sequence number of the line, the event without its envelope keys)`
//!   ([`new_id`]); a writer may set its own. Lines written before the envelope carry none: their id is
//!   [`legacy_id`]`(line number, raw line)`.
//! * `actor`: the writer's, else `auto` for automatic events, else the workspace actor (`TKS_ACTOR`), else `local`.
//! * `decided_at`: the workspace clock (a writer's own `decided_at` / `created_at` is kept).

use crate::{Result, err, fault, io_err, py_strip, truthy};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::path::Path;
use tks_core::ErrorCode;
use tks_core::ids::{Part, stable_id};
use tks_core::pyval::py_str;

/// The envelope keys `stamp` adds.
pub const ENVELOPE: [&str; 3] = ["event_id", "actor", "decided_at"];
/// The status of a compensating event.
pub const REVERT: &str = "revert";

/// One line of the log: its 1-based number among the non-blank lines, the raw text, the parsed object and its id.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub lineno: usize,
    pub raw: String,
    pub ev: Map<String, Value>,
    pub event_id: String,
}

impl Event {
    /// `ev.get("status")` as text.
    #[must_use]
    pub fn status(&self) -> Option<&str> {
        self.ev.get("status").and_then(Value::as_str)
    }

    /// A text field of the event.
    #[must_use]
    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.ev.get(key).and_then(Value::as_str)
    }

    /// Is this a compensating event?
    #[must_use]
    pub fn is_revert(&self) -> bool {
        self.status() == Some(REVERT)
    }
}

/// The id of a line written without an envelope: its position and its exact text (stable because the log is append-only).
pub fn legacy_id(lineno: usize, raw: &str) -> Result<String> {
    stable_id(
        "rev",
        &[
            Part::Int(i128::try_from(lineno).unwrap_or(i128::MAX)),
            Part::Str(raw),
        ],
        24,
    )
    .map_err(|f| fault(&f))
}

/// `_line_ref`: a stored log line counts by its event id (a line that is not a JSON object counts as itself).
fn line_ref(ln: &Value) -> Value {
    let Value::String(s) = ln else {
        return ln.clone();
    };
    match tks_core::json::parse_str(s) {
        Ok(Value::Object(m)) => m.get("event_id").cloned().unwrap_or_else(|| ln.clone()),
        _ => ln.clone(),
    }
}

/// Content and sequence only, never the clock (D90): the envelope keys and `created_at` are left out, and the `log_lines` an
/// automatic decision carries count by their event ids.
pub fn new_id(seq: usize, ev: &Map<String, Value>) -> Result<String> {
    let mut body: Map<String, Value> = ev
        .iter()
        .filter(|(k, _)| !ENVELOPE.contains(&k.as_str()) && k.as_str() != "created_at")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if let Some(Value::Array(ll)) = body.get("log_lines") {
        let refs: Vec<Value> = ll.iter().map(line_ref).collect();
        body.insert("log_lines".into(), Value::Array(refs));
    }
    let text = tks_store::pyjson::dumps_compact_ascii(&Value::Object(body));
    stable_id(
        "rev",
        &[
            Part::Int(i128::try_from(seq).unwrap_or(i128::MAX)),
            Part::Str(&text),
        ],
        24,
    )
    .map_err(|f| fault(&f))
}

/// `default_actor`: the event's own, `auto` for an automatic event, else the workspace actor, else `local`.
#[must_use]
pub fn default_actor(ev: &Map<String, Value>, ws_actor: Option<&str>) -> String {
    if let Some(a) = ev.get("actor").filter(|a| tks_core::pyval::truthy(a)) {
        return py_str(a);
    }
    let st = ev.get("status").map(py_str_or_empty).unwrap_or_default();
    if truthy(ev.get("auto")) || st.starts_with("auto_") {
        return "auto".into();
    }
    ws_actor.filter(|a| !a.is_empty()).unwrap_or("local").to_string()
}

fn py_str_or_empty(v: &Value) -> String {
    if tks_core::pyval::truthy(v) {
        py_str(v)
    } else {
        String::new()
    }
}

/// Copies of `events` with the envelope added (existing keys are kept in place; new envelope keys go last). `seq0`: the sequence
/// number (line number) the first one gets; `now`: the workspace clock.
pub fn stamp(
    events: &[Value],
    seq0: usize,
    ws_actor: Option<&str>,
    now: &str,
) -> Result<Vec<Map<String, Value>>> {
    let mut out = Vec::with_capacity(events.len());
    for (i, e) in events.iter().enumerate() {
        let Value::Object(m) = e else {
            return Err(err(
                ErrorCode::InvalidRequest,
                "a registry event is a JSON object",
                json!({"index": i}),
            ));
        };
        let mut m = m.clone();
        let id = new_id(seq0 + i, &m)?;
        m.entry("event_id").or_insert(Value::String(id));
        let actor = default_actor(&m, ws_actor);
        m.insert("actor".into(), Value::String(actor));
        if !truthy(m.get("decided_at")) {
            let at = m
                .get("created_at")
                .filter(|v| tks_core::pyval::truthy(v))
                .cloned()
                .unwrap_or_else(|| Value::String(now.to_string()));
            m.insert("decided_at".into(), at);
        }
        out.push(m);
    }
    Ok(out)
}

/// [`Event`]s of the non-blank lines. `strict`: a line that is not a JSON object is `INVALID_REQUEST` (the replay fails loud);
/// otherwise it is skipped (it still counts as a line).
pub fn parse<'a, I: IntoIterator<Item = &'a str>>(lines: I, strict: bool) -> Result<Vec<Event>> {
    let mut out = Vec::new();
    let mut n = 0usize;
    for ln in lines {
        if py_strip(ln).is_empty() {
            continue;
        }
        n += 1;
        let ev = match tks_core::json::parse_str(ln) {
            Ok(Value::Object(m)) => m,
            Ok(_) => {
                if strict {
                    return Err(err(
                        ErrorCode::InvalidRequest,
                        format!("registry_log.jsonl line {n} is not an object"),
                        json!({"line": n}),
                    ));
                }
                continue;
            }
            Err(_) => {
                if strict {
                    return Err(err(
                        ErrorCode::InvalidRequest,
                        format!("registry_log.jsonl line {n} is not JSON"),
                        json!({"line": n}),
                    ));
                }
                continue;
            }
        };
        let event_id = match ev.get("event_id") {
            Some(Value::String(s)) if !s.is_empty() => s.clone(),
            _ => legacy_id(n, ln)?,
        };
        out.push(Event {
            lineno: n,
            raw: ln.to_string(),
            ev,
            event_id,
        });
    }
    Ok(out)
}

/// The events of the log file at `path` (empty when it does not exist).
pub fn read(path: &Path, strict: bool) -> Result<Vec<Event>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(path).map_err(|e| io_err("read registry log", &e))?;
    parse(text.lines(), strict)
}

/// The number of non-blank lines of the log at `path` plus one: the sequence number the next event gets.
pub fn next_seq(path: &Path) -> Result<usize> {
    if !path.exists() {
        return Ok(1);
    }
    let text = std::fs::read_to_string(path).map_err(|e| io_err("read registry log", &e))?;
    Ok(text.lines().filter(|l| !py_strip(l).is_empty()).count() + 1)
}

fn reverts_of(e: &Event) -> impl Iterator<Item = &str> {
    e.ev.get("reverts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

/// `{event id: index of the live revert event that names it}` (the same walk as [`reverted_ids`]).
#[must_use]
pub fn reverted_by(events: &[Event]) -> std::collections::BTreeMap<String, usize> {
    let mut out = std::collections::BTreeMap::new();
    for (i, e) in events.iter().enumerate().rev() {
        if e.is_revert() && !out.contains_key(&e.event_id) {
            for x in reverts_of(e) {
                out.entry(x.to_string()).or_insert(i);
            }
        }
    }
    out
}

/// Ids a live revert names. Walked newest first, so a revert that is itself reverted names nothing.
#[must_use]
pub fn reverted_ids(events: &[Event]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for e in events.iter().rev() {
        if e.is_revert() && !out.contains(&e.event_id) {
            out.extend(reverts_of(e).map(str::to_string));
        }
    }
    out
}
