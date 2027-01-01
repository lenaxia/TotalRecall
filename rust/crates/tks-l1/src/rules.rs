//! The request rules every operation shares (D25, D26; `docs/api.md` §2 "Request rules"), applied by the dispatcher before any
//! handler runs, so the L1 dispatcher, the HTTP server, the MCP tools and the SDK (all built on it) refuse a request the same way:
//!
//! * `null` is the same as leaving the key out, for every key of every operation;
//! * `limit` is one rule: an integer from 1 to the operation's maximum ([`limit_max`]); 0, a negative number, a number above the
//!   maximum, a fraction, a boolean or a string is `INVALID_REQUEST` with `details.path` `limit` (never lowered silently);
//! * `actor` (every mutating operation) is an `ActorRef`: an object with `id` (1..128 characters) and the optional `kind` (`human`,
//!   `agent`, `script`, `system`) and `on_behalf_of` (1..128 characters); a string is read as `{"id": <string>}`;
//! * every refusal names the offending key in `details.path` ([`name_the_key`]).

use crate::error::OpError;
use crate::ops::OpDef;
use serde_json::{Map, Value, json};
use tks_core::SortDyn;

/// The largest `limit` an operation takes (the bound its engine already used); `None` = the operation has no `limit`.
#[must_use]
pub fn limit_max(operation: &str) -> Option<i64> {
    match operation {
        "documents.list"
        | "facts.query"
        | "facts.search"
        | "commitments.query"
        | "commitments.asks"
        | "clarifications.queue"
        | "clarifications.pack"
        | "registry.events" => Some(200),
        "facts.history" => Some(500),
        "entities.search" => Some(50),
        _ => None,
    }
}

/// The `kind` values of an `ActorRef` (spec `ClientKind`).
pub const ACTOR_KINDS: [&str; 4] = ["human", "agent", "script", "system"];

fn actor_text(v: Option<&Value>, path: &str) -> Result<Option<String>, OpError> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if (1..=128).contains(&s.chars().count()) => Ok(Some(s.clone())),
        Some(_) => Err(OpError::bad(
            format!("{path} must be a string of 1..128 characters"),
            path,
        )),
    }
}

/// The `ActorRef` of a request's `actor` (D25): `{id, kind?, on_behalf_of?}` with only the keys given; a string is `{id}`.
pub fn actor_ref(v: &Value) -> Result<Value, OpError> {
    let m = match v {
        Value::String(_) => {
            let id = actor_text(Some(v), "actor")?;
            return Ok(json!({"id": id}));
        }
        Value::Object(m) => m,
        _ => {
            return Err(OpError::bad(
                "actor must be an object with an id of 1..128 characters (or that id as a string)",
                "actor",
            ));
        }
    };
    let mut extra: Vec<&String> = m
        .keys()
        .filter(|k| !matches!(k.as_str(), "id" | "kind" | "on_behalf_of"))
        .collect();
    extra.sort_dyn();
    if let Some(k) = extra.first() {
        return Err(OpError::bad(
            format!("actor takes id, kind and on_behalf_of, not {k}"),
            &format!("actor.{k}"),
        ));
    }
    let Some(id) = actor_text(m.get("id"), "actor.id")? else {
        return Err(OpError::bad(
            "actor.id must be a string of 1..128 characters",
            "actor.id",
        ));
    };
    let mut out = Map::new();
    out.insert("id".into(), json!(id));
    match m.get("kind") {
        None | Some(Value::Null) => {}
        Some(Value::String(k)) if ACTOR_KINDS.contains(&k.as_str()) => {
            out.insert("kind".into(), json!(k));
        }
        Some(_) => {
            return Err(OpError::bad(
                format!("actor.kind must be one of {}", ACTOR_KINDS.join(", ")),
                "actor.kind",
            ));
        }
    }
    if let Some(b) = actor_text(m.get("on_behalf_of"), "actor.on_behalf_of")? {
        out.insert("on_behalf_of".into(), json!(b));
    }
    Ok(Value::Object(out))
}

/// The request as every handler sees it: without null values, `limit` checked, `actor` as an `ActorRef`.
pub fn apply(d: &OpDef, a: &Map<String, Value>) -> Result<Map<String, Value>, OpError> {
    let mut out: Map<String, Value> = a
        .iter()
        .filter(|(_, v)| !v.is_null())
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if let (Some(max), Some(v)) = (limit_max(d.name), out.get("limit")) {
        let n = v
            .as_i64()
            .filter(|_| !v.as_number().is_some_and(serde_json::Number::is_f64));
        if !n.is_some_and(|n| (1..=max).contains(&n)) {
            return Err(
                OpError::bad(format!("limit must be an integer from 1 to {max}"), "limit").with_detail(
                    "fix",
                    json!(format!(
                        "send an integer from 1 to {max}, or leave limit out for the default"
                    )),
                ),
            );
        }
    }
    if d.mutating
        && let Some(v) = out.get("actor")
    {
        let r = actor_ref(v)?;
        out.insert("actor".into(), r);
    }
    Ok(out)
}

/// D26: every refusal names its key in `details.path`. A `field` detail (the history and entity views, the asks view, the registry)
/// becomes `path`; a refusal without either whose message starts with one of the operation's request keys (`date_from must be an ISO
/// date`) gets that key.
pub fn name_the_key(e: &mut OpError, d: &OpDef) {
    if e.details.contains_key("path") {
        return;
    }
    if let Some(f) = e.details.shift_remove("field") {
        e.details.insert("path".into(), f);
        return;
    }
    let head: String = e
        .message
        .chars()
        .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.'))
        .collect();
    let key = head.split('.').next().unwrap_or_default();
    let rest = &e.message[head.len()..];
    let known = d.required.contains(&key)
        || d.optional.contains(&key)
        || (d.mutating && matches!(key, "idempotency_key" | "actor"));
    if !key.is_empty() && rest.starts_with(' ') && known {
        e.details.insert("path".into(), json!(head.trim_end_matches('.')));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn actor_shapes() {
        assert_eq!(actor_ref(&json!("ops-bot")).unwrap(), json!({"id": "ops-bot"}));
        assert_eq!(
            actor_ref(&json!({"kind": "agent", "id": "w1", "on_behalf_of": null})).unwrap(),
            json!({"id": "w1", "kind": "agent"})
        );
        for (v, path) in [
            (json!(""), "actor"),
            (json!(7), "actor"),
            (json!({"kind": "agent"}), "actor.id"),
            (json!({"id": "w", "kind": "robot"}), "actor.kind"),
            (json!({"id": "w", "role": "x"}), "actor.role"),
            (json!({"id": "w", "on_behalf_of": ""}), "actor.on_behalf_of"),
        ] {
            assert_eq!(actor_ref(&v).unwrap_err().details["path"], json!(path), "{v}");
        }
    }
}
