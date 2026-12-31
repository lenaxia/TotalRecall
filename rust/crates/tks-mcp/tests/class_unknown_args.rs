//! Class-level regression test (rust-port-common "CLASS-LEVEL REGRESSION TESTS") for UA-1: a tool called with a top-level argument it
//! does not take is still refused (`INVALID_REQUEST`, the reference's issue list), and the refusal names every argument the tool takes and,
//! per unknown key, the other tools of the catalogue that take it. Variants: every tool of every catalogue, unknown keys that other tools
//! take (`since`, `until`, `owner`, `entity`) and keys no tool takes (invented), alone, mixed with a missing required argument, two at once.
//! Near-misses: a valid call, a call refused only for a missing argument or a bad value, and an unknown key nested below the top level
//! carry no hint.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)] // a test fails by panicking

use serde_json::{Map, Value, json};
use std::sync::Arc;
use tks_mcp::{CATALOGUES, McpServer, Session};
use tks_sdk::{Api, TksError};

struct Ok_;

impl Api for Ok_ {
    fn call(&self, _op: &str, _req: &Value) -> Result<Value, TksError> {
        Ok(json!({}))
    }
}

fn call(s: &McpServer, name: &str, args: &Value) -> Value {
    let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}});
    s.handle(&msg, &Session::default()).unwrap()
}

fn props(t: &tks_mcp::Tool) -> Vec<String> {
    t.listing["inputSchema"]["properties"]
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default()
}

#[test]
fn class_unknown_argument_names_what_the_tool_takes() {
    let mut checked = 0;
    for which in CATALOGUES {
        let s = McpServer::new(Arc::new(Ok_), which).unwrap();
        let tools = &s.catalogue().tools;
        for t in tools {
            let accepted = props(t);
            for keys in [
                vec!["since"],
                vec!["until"],
                vec!["owner"],
                vec!["entity"],
                vec!["zq_window_2031"],
                vec!["since", "zq_lens_2029"],
            ] {
                if keys.iter().any(|k| accepted.iter().any(|a| a == k)) {
                    continue; // the tool takes it: not this class
                }
                let mut args = Map::new();
                for k in &keys {
                    args.insert((*k).to_string(), json!("2030-03-04"));
                }
                let r = call(&s, &t.name, &Value::Object(args));
                // a closed schema refuses the key; an open one (the legacy tools) only refuses the call for another reason
                let closed = t.schema.get("additionalProperties") == Some(&json!(false))
                    || ["oneOf", "anyOf"].iter().any(|c| {
                        t.schema[*c].as_array().is_some_and(|b| {
                            b.iter()
                                .all(|x| x.get("additionalProperties") == Some(&json!(false)))
                        })
                    });
                let Some(e) = r.get("error") else {
                    assert!(!closed, "{which} {} {keys:?}: still refused", t.name);
                    continue;
                };
                assert_eq!(
                    e["code"],
                    json!(-32602),
                    "{which} {} {keys:?}: still refused",
                    t.name
                );
                let msg = e["message"].as_str().unwrap();
                assert!(
                    msg.starts_with(&format!(
                        "INVALID_REQUEST: {}: arguments do not match the input schema: ",
                        t.name
                    )),
                    "{msg}"
                );
                assert_eq!(
                    e["data"]["message"].as_str().unwrap(),
                    &msg["INVALID_REQUEST: ".len()..]
                );
                // the issue list is the reference's (an `unknown property` issue, or the `oneOf` no branch matched), without a fix
                let issues = e["data"]["issues"].as_array().unwrap();
                assert!(
                    !issues.is_empty() && issues.iter().all(|i| i["fix"].is_null()),
                    "{which} {}",
                    t.name
                );
                let top = t.schema.get("oneOf").is_some() || t.schema.get("anyOf").is_some();
                for k in &keys {
                    assert!(
                        top || !closed
                            || issues
                                .iter()
                                .any(|i| i["message"] == json!(format!("unknown property '{k}'"))),
                        "{which} {} {k}",
                        t.name
                    );
                }
                let d = &e["data"]["details"];
                assert_eq!(d["tool"], json!(t.name));
                assert_eq!(d["accepted"], json!(accepted), "{which} {}", t.name);
                if accepted.is_empty() {
                    assert!(msg.contains(&format!("; {} takes no arguments", t.name)), "{msg}");
                } else {
                    assert!(
                        msg.contains(&format!("; {} accepts: {}", t.name, accepted.join(", "))),
                        "{msg}"
                    );
                }
                for k in &keys {
                    let others: Vec<&str> = tools
                        .iter()
                        .filter(|o| o.name != t.name && props(o).iter().any(|a| a == k))
                        .map(|o| o.name.as_str())
                        .collect();
                    assert_eq!(d["elsewhere"][*k], json!(others), "{which} {} {k}", t.name);
                    let named = format!("; '{k}' is an argument of {}", others.join(", "));
                    assert_eq!(
                        msg.contains(&named),
                        !others.is_empty(),
                        "{which} {} {k}: {msg}",
                        t.name
                    );
                }
                checked += 1;
            }
        }
    }
    assert!(checked > 200, "{checked}");
    // SB-1: in the answerer profile the hint names only the tools it lists
    let s = McpServer::new(Arc::new(Ok_), "daily").unwrap();
    let r = call(
        &s,
        "tks_entity",
        &json!({"surface": "Orla Venn", "since": "2030-12-01"}),
    );
    let msg = r["error"]["message"].as_str().unwrap();
    assert!(
        msg.ends_with("'since' is an argument of tks_search, tks_commitments"),
        "{msg}"
    );
    // the tks_entity refusal the audit saw (the 22 tools, now `full`): a time filter is named where it exists
    let s = McpServer::new(Arc::new(Ok_), "full").unwrap();
    let r = call(
        &s,
        "tks_entity",
        &json!({"surface": "Orla Venn", "since": "2030-12-01", "compact": true}),
    );
    let msg = r["error"]["message"].as_str().unwrap();
    for t in ["tks_search", "tks_timeline", "tks_history", "tks_commitments"] {
        assert!(msg.contains(t), "{msg}");
    }
    assert!(msg.contains(
        "tks_entity accepts: entity_id, as_of, include_unconfirmed, compact, doc, revision, limits, surface"
    ));
}

#[test]
fn class_unknown_argument_near_misses_carry_no_hint() {
    let s = McpServer::new(Arc::new(Ok_), "full").unwrap();
    // valid calls are answered
    for (name, args) in [
        (
            "tks_entity",
            json!({"surface": "Orla Venn", "as_of": "2030-05-06"}),
        ),
        (
            "tks_timeline",
            json!({"text": "Kestrel ledger", "since": "2029-11-01"}),
        ),
        (
            "tks_commitments",
            json!({"for_person": "Ines Paley", "since": "2031-01-02"}),
        ),
        ("tks_stats", json!({})),
    ] {
        let r = call(&s, name, &args);
        assert!(r.get("error").is_none(), "{name}: {r}");
    }
    // refused for another reason: the reference's message and details exactly
    for (name, args) in [
        ("tks_ask", json!({"subject": "Kestrel ledger"})),
        ("tks_search", json!({"text": "Kestrel", "limit": 0})),
        ("tks_timeline", json!({"text": "Kestrel", "since": "2030-02-30"})),
        (
            "tks_entity",
            json!({"surface": "Orla Venn", "limits": {"zq_rows_2030": 3}}),
        ),
        ("tks_entity", json!({"entity_id": "e1", "surface": "Orla Venn"})),
        ("tks_entity", json!({"as_of": "2030-05-06"})),
    ] {
        let r = call(&s, name, &args);
        let e = &r["error"];
        assert_eq!(e["code"], json!(-32602), "{name}");
        assert!(
            !e["message"].as_str().unwrap().contains("; "),
            "{name}: {}",
            e["message"]
        );
        // D26: the refusal names the argument in details.path, and nothing else is added
        let d = e["data"]["details"].as_object().unwrap();
        assert_eq!(d.keys().collect::<Vec<_>>(), ["tool", "path"], "{name}");
        assert_eq!(d["tool"], json!(name), "{name}");
        assert!(d["path"].as_str().is_some_and(|p| !p.is_empty()), "{name}: {d:?}");
    }
}
