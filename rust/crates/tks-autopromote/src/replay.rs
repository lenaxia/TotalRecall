//! Registry-log replay of the `auto_*` events (`autopromote.replay_event`): recreate what an auto-promotion event recorded, the
//! `auto_decisions` row (confidence, rule, evidence, touched rows), a `review_audit` row so `undo` works after a rebuild, the
//! clarification status.
//!
//! `tks_engine::seed` replays the same events (the engine cannot depend on this crate); this port is the reference-shaped twin the
//! parity test compares it against.

use crate::deps::key_of;
use crate::model::{Result, internal};
use crate::run::{NewDecision, insert_decision};
use serde_json::{Map, Value, json};
use tks_core::pyval::{py_json_dumps, py_str, truthy};
use tks_store::{Store, row_str};

fn need<'a>(ev: &'a Value, k: &str) -> Result<&'a Value> {
    ev.get(k).ok_or_else(|| internal(format!("KeyError: {k}")))
}

fn text(ev: &Value, k: &str) -> Option<String> {
    ev.get(k).filter(|v| truthy(v)).map(py_str)
}

fn need_text(ev: &Value, k: &str) -> Result<String> {
    Ok(py_str(need(ev, k)?))
}

fn obj(v: Option<&Value>) -> Map<String, Value> {
    v.and_then(Value::as_object).cloned().unwrap_or_default()
}

fn arr(v: Option<&Value>) -> Vec<Value> {
    v.and_then(Value::as_array).cloned().unwrap_or_default()
}

/// `replay_event(store, ev, raw_line)`. Idempotent: rows are keyed by ids stored in the event; nothing already present is changed
/// except by a LATER event (confirmation, reversal, contradiction), which is how the live database got there too.
#[allow(clippy::too_many_lines)]
pub fn replay_event(store: &dyn Store, ev: &Value, raw_line: &str) -> Result<()> {
    let st = ev.get("status").and_then(Value::as_str).unwrap_or_default();
    let key = text(ev, "surface_key")
        .unwrap_or_else(|| key_of(&ev.get("surface").map_or_else(String::new, py_str)));
    match st {
        "auto_decision" => {
            let surface = need_text(ev, "surface")?;
            let action = need_text(ev, "action")?;
            let entity = need_text(ev, "entity_id")?;
            let decided_at = need_text(ev, "decided_at")?;
            let members_raw = ev.get("members").cloned().unwrap_or_else(|| json!([surface]));
            insert_decision(
                store,
                &NewDecision {
                    decision_id: Some(need_text(ev, "decision_id")?),
                    surface_key: key,
                    surface: surface.clone(),
                    state: "auto".into(),
                    action: Some(action.clone()),
                    entity_id: Some(entity.clone()),
                    confidence: ev.get("confidence").and_then(Value::as_f64),
                    evidence: arr(ev.get("evidence")),
                    rule: obj(ev.get("rule")),
                    audit_id: text(ev, "audit_id"),
                    touched: obj(ev.get("touched")),
                    detail: Some(py_json_dumps(&json!({ "members": members_raw }))),
                    decided_at: Some(decided_at.clone()),
                    log_dir: None,
                },
            )?;
            let members: Vec<String> = {
                let m: Vec<String> = ev
                    .get("members")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().map(py_str).collect())
                    .unwrap_or_default();
                if m.is_empty() { vec![surface.clone()] } else { m }
            };
            let is_alias = action == "alias";
            if let Some(audit) = text(ev, "audit_id")
                && store
                    .query("SELECT 1 FROM review_audit WHERE audit_id=?", &[json!(audit)])?
                    .is_empty()
            {
                let clar: Map<String, Value> = members.iter().map(|m| (key_of(m), Value::Null)).collect();
                let refs: Vec<Value> = arr(ev.get("external_refs"))
                    .iter()
                    .map(|x| {
                        json!([
                            entity,
                            x.get("source"),
                            x.get("id").map_or_else(|| "None".into(), py_str)
                        ])
                    })
                    .collect();
                let mut lines = arr(ev.get("log_lines"));
                lines.push(json!(raw_line));
                let before = json!({
                        "clarifications": clar,
                        "aliases_added": if is_alias { members.iter().map(|m| json!([entity, m])).collect::<Vec<_>>() } else { vec![] },
                        "entity_created": if action == "new_entity" { json!({"entity_id": entity}) } else { Value::Null },
                        "ignore_added": [], "auto_states": {}, "external_refs_added": refs, "log_lines": lines});
                let word = if is_alias { "alias" } else { "new" };
                store.insert_review_audit(
                    &audit,
                    &decided_at,
                    word,
                    &py_json_dumps(&json!(members)),
                    &format!("{word}:{entity}"),
                    &py_json_dumps(&before),
                    &py_json_dumps(&json!({"promoted": [], "bound": []})),
                )?;
            }
            for m in &members {
                store.mark_clarification_auto(m, &entity, text(ev, "type").as_deref(), &decided_at)?;
            }
        }
        "auto_confirmed" => {
            let did = need_text(ev, "decision_id")?;
            store.execute(
                "UPDATE auto_decisions SET state='confirmed' WHERE decision_id=?",
                &[json!(did)],
            )?;
            for r in store.query(
                "SELECT a.audit_id, a.before_json FROM review_audit a JOIN auto_decisions d ON d.audit_id=a.audit_id \
                 WHERE d.decision_id=?",
                &[json!(did)],
            )? {
                let mut before: Value =
                    tks_core::json::parse_str(row_str(&r, "before_json").unwrap_or("{}")).unwrap_or_else(|_| json!({}));
                let mut lines = arr(before.get("log_lines"));
                if !lines.iter().any(|l| l.as_str() == Some(raw_line)) {
                    // undoing the decision also removes this line
                    lines.push(json!(raw_line));
                    before["log_lines"] = Value::Array(lines);
                    store.execute(
                        "UPDATE review_audit SET before_json=? WHERE audit_id=?",
                        &[json!(py_json_dumps(&before)), r["audit_id"].clone()],
                    )?;
                }
            }
            let detail = store
                .query(
                    "SELECT detail FROM auto_decisions WHERE decision_id=?",
                    &[json!(did)],
                )?
                .first()
                .and_then(|r| row_str(r, "detail").map(str::to_string))
                .filter(|d| !d.is_empty())
                .unwrap_or_else(|| "{}".into());
            let members: Vec<String> = tks_core::json::parse_str(&detail)
                .ok()
                .map(|d| arr(d.get("members")))
                .unwrap_or_default()
                .iter()
                .map(|x| key_of(&py_str(x)))
                .collect();
            let status = if ev.get("action").and_then(Value::as_str) == Some("new_entity") {
                "new_entity"
            } else {
                "alias"
            };
            for m in store.query(
                "SELECT id, surface FROM clarifications WHERE status='auto' AND entity_id=? ORDER BY id",
                &[ev.get("entity_id").cloned().unwrap_or(Value::Null)],
            )? {
                if members.contains(&key_of(row_str(&m, "surface").unwrap_or_default())) {
                    store.execute(
                        "UPDATE clarifications SET status=? WHERE id=?",
                        &[json!(status), m["id"].clone()],
                    )?;
                }
            }
        }
        "auto_reverted" => {
            let did = need_text(ev, "decision_id")?;
            if store
                .query("SELECT 1 FROM auto_decisions WHERE decision_id=?", &[json!(did)])?
                .is_empty()
            {
                insert_decision(
                    store,
                    &NewDecision {
                        decision_id: Some(did),
                        surface_key: key,
                        surface: need_text(ev, "surface")?,
                        state: "reverted".into(),
                        decided_at: Some(need_text(ev, "decided_at")?),
                        ..NewDecision::default()
                    },
                )?;
            } else {
                store.execute(
                    "UPDATE auto_decisions SET state='reverted' WHERE decision_id=?",
                    &[json!(did)],
                )?;
            }
        }
        "auto_flag" => {
            let state = need_text(ev, "state")?;
            if state != "auto_contradicted" {
                // that state is a transition of an existing decision, not a new row
                insert_decision(
                    store,
                    &NewDecision {
                        decision_id: Some(need_text(ev, "decision_id")?),
                        surface_key: key,
                        surface: need_text(ev, "surface")?,
                        state: state.clone(),
                        confidence: ev.get("confidence").and_then(Value::as_f64),
                        evidence: arr(ev.get("evidence")),
                        rule: obj(ev.get("rule")),
                        detail: ev.get("detail").filter(|v| !v.is_null()).map(py_str),
                        decided_at: Some(need_text(ev, "decided_at")?),
                        ..NewDecision::default()
                    },
                )?;
            }
            if state == "auto_contradicted"
                && let Some(target) = text(ev, "target_decision_id")
            {
                store.execute(
                        "UPDATE auto_decisions SET state='auto_contradicted', detail=? WHERE decision_id=? AND state='auto'",
                        &[ev.get("detail").cloned().unwrap_or(Value::Null), json!(target)],
                    )?;
            }
        }
        _ => {}
    }
    Ok(())
}
