//! `tks-statedump`: the canonical dump of the AUTHORITATIVE logical state (`tks/statedump.py`, `docs/STATE.md`).
//!
//! [`logical_state`] returns plain data (sorted lists of objects, no timestamps, no row ids) of every table whose content must
//! survive `rm db && seed`; [`canonical_json`] is the byte-exact text used to compare two databases:
//! `json.dumps(state, sort_keys=True, ensure_ascii=False, indent=1)`.
//!
//! `replay_notes` (the registry-log alias events that were resolved to their entity) appear only when there is one.
//!
//! Excluded on purpose (derived from documents and saved responses, or operational): facts, staged facts, soft links,
//! commitments, staged entities, unresolved mentions, term and scan evidence, the auto ledger, `held` auto decisions, open
//! clarifications, review audit and skips, and every timestamp.
//!
//! Sorting: rows are sorted by the key columns rendered as text (NULL as the empty string), by code point, which is also UTF-8
//! byte order, so the order does not depend on the engine.

use crate::{Row, Store, pyjson};
use serde_json::{Map, Value};
use tks_core::SortDyn;
use tks_core::{Error, ErrorCode};

type Result<T> = std::result::Result<T, Error>;

struct Spec {
    name: &'static str,
    table: &'static str,
    sql: &'static str,
    key: &'static [&'static str],
}

const SPEC: [Spec; 8] = [
    Spec {
        name: "entities",
        table: "entities",
        sql: "SELECT entity_id, type_id, name, definition FROM entities",
        key: &["entity_id"],
    },
    Spec {
        name: "entity_aliases",
        table: "entity_aliases",
        sql: "SELECT entity_id, alias FROM entity_aliases",
        key: &["entity_id", "alias"],
    },
    Spec {
        name: "ignore_surfaces",
        table: "ignore_surfaces",
        sql: "SELECT surface FROM ignore_surfaces",
        key: &["surface"],
    },
    Spec {
        name: "dismissed_claims",
        table: "events",
        sql: "SELECT event_id, kind, claim_key, reason FROM events",
        key: &["event_id"],
    },
    Spec {
        name: "clarification_answers",
        table: "clarifications",
        // keyed on the clarification id (sha256 of the lower-cased surface, so case variants share one row); the surface is dumped
        // lower-cased: WHICH case variant the row keeps depends on the order its writers ran (MP-4)
        sql: "SELECT id, surface, status, entity_id, kind FROM clarifications WHERE status<>'open'",
        key: &["id"],
    },
    Spec {
        name: "retypes",
        table: "entity_audit",
        sql: "SELECT DISTINCT entity_id, old_value, new_value FROM entity_audit WHERE action='retype'",
        key: &["entity_id", "old_value", "new_value"],
    },
    Spec {
        name: "auto_decisions",
        table: "auto_decisions",
        sql: "SELECT decision_id, surface_key, surface, action, entity_id, confidence, evidence_json, rule_json, state, \
              audit_id, touched_json, detail FROM auto_decisions WHERE state<>'held'",
        key: &["decision_id"],
    },
    Spec {
        name: "external_refs",
        table: "entity_external_refs",
        sql: "SELECT entity_id, source, ext_id, url, name FROM entity_external_refs",
        key: &["entity_id", "source", "ext_id"],
    },
];

fn key_text(r: &Row, k: &str) -> String {
    match r.get(k) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

fn bad(msg: impl Into<String>) -> Error {
    Error::new(ErrorCode::Internal, msg)
}

/// The logical state of the registry in `store`.
pub fn logical_state(store: &dyn Store) -> Result<Value> {
    let mut out = Map::new();
    for spec in &SPEC {
        if !store.has_table(spec.table)? {
            out.insert(spec.name.into(), Value::Array(Vec::new()));
            continue;
        }
        let mut rows = store.query(spec.sql, &[])?;
        for r in &mut rows {
            if let Some(c) = r.get("confidence").and_then(Value::as_f64) {
                let q = tks_core::numeric::q3(c).map_err(|f| bad(f.message))?;
                r.insert(
                    "confidence".into(),
                    Value::from(i64::try_from(q).map_err(|_| bad("confidence out of range"))?),
                );
            }
            if spec.name == "clarification_answers" {
                let low = r
                    .get("surface")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_lowercase();
                r.insert("surface".into(), Value::String(low));
                if r.get("status").and_then(Value::as_str) != Some("new_entity") {
                    r.insert("kind".into(), Value::Null);
                }
            }
            for k in ["evidence_json", "rule_json", "touched_json"] {
                let text = match r.get(k) {
                    Some(Value::String(s)) if !s.is_empty() => s.clone(),
                    _ => continue,
                };
                let parsed: Value =
                    tks_core::json::parse_str(&text).map_err(|e| bad(format!("{k} is not JSON: {e}")))?;
                r.insert(k.into(), parsed);
            }
        }
        rows.sort_by_dyn(|a, b| {
            let ka: Vec<String> = spec.key.iter().map(|k| key_text(a, k)).collect();
            let kb: Vec<String> = spec.key.iter().map(|k| key_text(b, k)).collect();
            ka.cmp(&kb)
        });
        out.insert(
            spec.name.into(),
            Value::Array(rows.into_iter().map(Value::Object).collect()),
        );
    }
    // Replay notes (pocfix5, D57): present ONLY when a registry-log `alias` event had to be resolved to its entity, so a log without
    // chains dumps exactly as before.
    if store.has_table("entity_audit")? {
        let mut notes = store.query(
            "SELECT DISTINCT entity_id, old_value, new_value FROM entity_audit WHERE action='replay_alias_resolved'",
            &[],
        )?;
        if !notes.is_empty() {
            notes.sort_by_dyn(|a, b| {
                let k = |r: &Row| {
                    [
                        key_text(r, "entity_id"),
                        key_text(r, "old_value"),
                        key_text(r, "new_value"),
                    ]
                };
                k(a).cmp(&k(b))
            });
            out.insert(
                "replay_notes".into(),
                Value::Array(notes.into_iter().map(Value::Object).collect()),
            );
        }
    }
    Ok(Value::Object(out))
}

/// `json.dumps(state, sort_keys=True, ensure_ascii=False, indent=1)`.
#[must_use]
pub fn canonical_json(state: &Value) -> String {
    pyjson::dumps_indent(state, 1)
}

/// What `python3 -m tks.statedump DB` prints: the canonical JSON and a newline.
pub fn dump_text(store: &dyn Store) -> Result<String> {
    Ok(format!("{}\n", canonical_json(&logical_state(store)?)))
}

#[cfg(test)]
mod tests;
