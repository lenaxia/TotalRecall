//! Scenario op -> wire operation (`tests/tks_agent_scenarios.py` `wire`): how the executable scenarios (`conformance/scenarios/poc-*.json`)
//! reach the dispatcher. A scenario step `{op, args}` becomes `(operation, request)` plus a post-processing of the result (the scenario
//! file records `nonempty` / `empty` for prompt texts, and `groups` for the review queue).

use crate::OpError;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use tks_core::ErrorCode;
use tks_core::ids::{FactKey, fact_ids};

/// What to do with the result before comparing it with the scenario file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Post {
    Identity,
    /// `ingest_doc`: `prompt` -> `"nonempty"` / `"empty"`
    IngestPrompt,
    /// `queue`: `{groups: items}`
    QueueGroups,
    /// `next`: every item's `prompt` -> `"nonempty"` / `"empty"`
    NextPrompts,
}

/// One wire call.
#[derive(Debug, Clone)]
pub struct Wire {
    pub operation: &'static str,
    pub request: Value,
    pub post: Post,
}

impl Wire {
    /// The result as the scenario file shows it.
    #[must_use]
    pub fn shape(&self, mut r: Value) -> Value {
        match self.post {
            Post::Identity => r,
            Post::IngestPrompt => {
                let nonempty = r["prompt"].as_str().is_some_and(|p| !p.is_empty());
                r["prompt"] = json!(if nonempty { "nonempty" } else { "empty" });
                r
            }
            Post::QueueGroups => json!({"groups": r["items"]}),
            Post::NextPrompts => {
                if let Some(items) = r.get_mut("items").and_then(Value::as_array_mut) {
                    for i in items {
                        let nonempty = i["prompt"].as_object().is_some_and(|p| !p.is_empty())
                            || i["prompt"].as_str().is_some_and(|p| !p.is_empty());
                        i["prompt"] = json!(if nonempty { "nonempty" } else { "empty" });
                    }
                }
                r
            }
        }
    }
}

fn key_of(a: &Value) -> Option<Value> {
    a.get("idempotency_key")
        .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
        .cloned()
}

/// Only the keys with a value (Python's `{k: v for ... if v is not None}`).
fn obj(pairs: Vec<(&str, Option<Value>)>) -> Value {
    let mut m = Map::new();
    for (k, v) in pairs {
        if let Some(v) = v.filter(|v| !v.is_null()) {
            m.insert(k.into(), v);
        }
    }
    Value::Object(m)
}

/// `scenario claim_of [subject, predicate, qualifiers, object]` -> the claim key of an `OBSERVATION` without a date.
#[must_use]
pub fn claim_key(c: &[Value]) -> String {
    let text = |i: usize| c.get(i).and_then(Value::as_str).unwrap_or_default().to_string();
    let quals: Vec<(String, String)> = c
        .get(2)
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                .collect()
        })
        .unwrap_or_default();
    let refs: Vec<(&str, &str)> = quals.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let (subject, predicate, object) = (text(0), text(1), text(3));
    fact_ids(&FactKey {
        subject: &subject,
        predicate: &predicate,
        qualifiers: &refs,
        object: &object,
        observed_at: "",
        source_doc: "",
        assertion_mode: "OBSERVATION",
        valid_from: None,
    })
    .1
}

fn item_of<'a>(a: &Value, results: &'a BTreeMap<i64, Value>, from: &str) -> Result<&'a Value, OpError> {
    let idx = a
        .get("index")
        .and_then(Value::as_u64)
        .and_then(|i| usize::try_from(i).ok())
        .unwrap_or(0);
    a.get(from)
        .and_then(Value::as_i64)
        .and_then(|n| results.get(&n))
        .and_then(|r| r["items"].get(idx))
        .ok_or_else(|| {
            OpError::new(
                ErrorCode::InvalidRequest,
                format!("{from} does not name a `next` result with that item"),
            )
        })
}

/// The wire call of a scenario step, or `None` when the step is local to the harness (clock, registry lines, rebuild).
///
/// # Errors
/// `INVALID_REQUEST` when a `from_step` reference names no earlier `next` result.
#[allow(clippy::too_many_lines)] // one match over the scenario ops
pub fn wire(op: &str, a: &Value, results: &BTreeMap<i64, Value>) -> Result<Option<Wire>, OpError> {
    let get = |k: &str| a.get(k).cloned();
    let key = key_of(a).map(|k| ("idempotency_key", Some(k)));
    let with_key = |mut pairs: Vec<(&'static str, Option<Value>)>| {
        if let Some(k) = key.clone() {
            pairs.push(k);
        }
        obj(pairs)
    };
    let flag = |k: &str| {
        a.get(k)
            .and_then(Value::as_bool)
            .filter(|b| *b)
            .map(|_| json!(true))
    };
    let w = |operation: &'static str, request: Value, post: Post| {
        Ok(Some(Wire {
            operation,
            request,
            post,
        }))
    };
    match op {
        "ingest_doc" => w(
            "poc.ingest_doc",
            with_key(vec![
                ("text", get("text")),
                ("source", get("source")),
                ("date", get("date")),
                ("doc_id", get("doc_id")),
                ("doc_type", get("doc_type")),
            ]),
            Post::IngestPrompt,
        ),
        "apply_response" => w(
            "poc.apply_response",
            with_key(vec![("doc_id", get("doc_id")), ("response", get("response"))]),
            Post::Identity,
        ),
        "ask" => w(
            "facts.ask",
            obj(vec![
                ("subject", get("subject")),
                ("predicate", get("predicate")),
                ("as_of", get("as_of")),
                (
                    "via_object",
                    Some(json!(
                        a.get("via_object").and_then(Value::as_bool).unwrap_or(false)
                    )),
                ),
                (
                    "include_unconfirmed",
                    Some(a.get("include_unconfirmed").cloned().unwrap_or(json!(true))),
                ),
                (
                    "include_weak",
                    Some(a.get("include_weak").cloned().unwrap_or(json!(false))),
                ),
                ("doc", get("doc")),
                ("compact", flag("compact")),
                ("include_history", flag("include_history")),
            ]),
            Post::Identity,
        ),
        "query" => w(
            "facts.query",
            obj(vec![
                ("text", get("text")),
                ("predicate", get("predicate")),
                (
                    "include_unconfirmed",
                    Some(a.get("include_unconfirmed").cloned().unwrap_or(json!(true))),
                ),
                (
                    "include_weak",
                    Some(a.get("include_weak").cloned().unwrap_or(json!(false))),
                ),
                ("include_history", flag("include_history")),
            ]),
            Post::Identity,
        ),
        "pending" => w("poc.pending", json!({}), Post::Identity),
        "resolve_clarification" => w(
            "poc.resolve_clarification",
            with_key(vec![("surface", get("surface")), ("action", get("action"))]),
            Post::Identity,
        ),
        "correct" => {
            let c = a
                .get("claim_of")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            w(
                "facts.dismiss",
                with_key(vec![
                    ("claim_key", Some(json!(claim_key(&c)))),
                    (
                        "reason",
                        Some(a.get("reason").cloned().unwrap_or(json!("conformance"))),
                    ),
                ]),
                Post::Identity,
            )
        }
        "retype_entity" => w(
            "entities.retype",
            with_key(vec![
                ("entity_id", get("entity_id")),
                ("new_type", get("new_type")),
            ]),
            Post::Identity,
        ),
        "promote" => w("poc.promote", json!({}), Post::Identity),
        "answer_group" => w(
            "poc.answer_group",
            with_key(vec![("members", get("members")), ("answer", get("answer"))]),
            Post::Identity,
        ),
        "undo" => w(
            "clarifications.undo",
            with_key(vec![("last", Some(a.get("n").cloned().unwrap_or(json!(1))))]),
            Post::Identity,
        ),
        "queue" => w(
            "clarifications.queue",
            obj(vec![
                ("limit", Some(a.get("n").cloned().unwrap_or(json!(20)))),
                ("kind", Some(a.get("kind").cloned().unwrap_or(json!("any")))),
            ]),
            Post::QueueGroups,
        ),
        "stats" => w("workspace.stats", json!({}), Post::Identity),
        "harvest" => w("poc.harvest", json!({}), Post::Identity),
        "prune_idempotency" => w(
            "poc.prune_idempotency",
            obj(vec![("days", get("days"))]),
            Post::Identity,
        ),
        "plan" => w(
            "tasks.plan",
            with_key(vec![("doc_ids", get("doc_ids")), ("kinds", get("kinds"))]),
            Post::Identity,
        ),
        "next" => w(
            "tasks.next",
            with_key(vec![
                ("worker", get("worker")),
                ("kinds", get("kinds")),
                ("doc_id", get("doc_id")),
                ("max_items", Some(a.get("max_items").cloned().unwrap_or(json!(1)))),
                ("lease_seconds", get("lease_seconds")),
            ]),
            Post::NextPrompts,
        ),
        "submit_task" | "heartbeat" | "release" | "requeue" => {
            let item = item_of(a, results, "from_step")?;
            let mut base = vec![("work_item_id", Some(item["work_item_id"].clone()))];
            if op != "requeue" {
                base.push(("lease_id", Some(item["lease"]["lease_id"].clone())));
            }
            match op {
                "submit_task" => {
                    let mut tok = get("step_token");
                    if a.get("step_token_from_step").is_some_and(|v| !v.is_null()) {
                        tok = Some(item_of(a, results, "step_token_from_step")?["step_token"].clone());
                    }
                    base.extend([("response", get("response")), ("step_token", tok)]);
                    w("tasks.submit", with_key(base), Post::Identity)
                }
                "heartbeat" => {
                    base.push((
                        "extend_seconds",
                        get("extend_seconds").filter(|v| v.as_i64().is_some_and(|n| n != 0)),
                    ));
                    w("tasks.heartbeat", with_key(base), Post::Identity)
                }
                "release" => {
                    base.extend([
                        ("reason", get("reason")),
                        (
                            "note",
                            get("note").filter(|v| v.as_str().is_some_and(|s| !s.is_empty())),
                        ),
                    ]);
                    w("tasks.release", with_key(base), Post::Identity)
                }
                _ => w("tasks.requeue", with_key(base), Post::Identity),
            }
        }
        "tasks_status" => w(
            "tasks.status",
            obj(vec![("doc_id", get("doc_id"))]),
            Post::Identity,
        ),
        _ => Ok(None),
    }
}
