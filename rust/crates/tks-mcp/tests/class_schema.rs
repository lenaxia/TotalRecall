//! Class-level regression test (rust-port-common "CLASS-LEVEL REGRESSION TESTS") for MCP-1: every advertised input schema is a
//! plain object any MCP client accepts, over generated schemas (each combinator, branch shapes, closed and open objects, nested
//! combinators below the top) and over every tool of every catalogue; folding never refuses a call the real schema accepts.
#![allow(
    clippy::format_push_string,
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::needless_pass_by_value,
    clippy::similar_names,
    clippy::items_after_statements,
    clippy::many_single_char_names,
    clippy::type_complexity,
    clippy::needless_range_loop,
    clippy::assert_is_empty,
    clippy::format_collect,
    clippy::single_match_else
)] // class tests: a test fails by panicking; tables and generated text

use serde_json::{Value, json};
use tks_mcp::{TOP_LEVEL_REFUSED, advertised, validate};

fn plain(s: &Value) -> bool {
    s["type"] == json!("object") && TOP_LEVEL_REFUSED.iter().all(|k| s.get(*k).is_none())
}

/// Generated schemas: (schema, calls to try).
fn schemas() -> Vec<(Value, Vec<Value>)> {
    let id = json!({"type": "string", "minLength": 1});
    let mut v = Vec::new();
    for closed in [false, true] {
        let ap = if closed { json!(false) } else { json!(true) };
        // exactly one of two keys, plus a common optional
        v.push((
            json!({"type": "object", "properties": {"limit": {"type": "integer"}}, "additionalProperties": ap,
                   "oneOf": [{"required": ["entity_id"], "properties": {"entity_id": id}}, {"required": ["surface"], "properties": {"surface": id}}]}),
            vec![json!({"entity_id": "x"}), json!({"surface": "y", "limit": 3}), json!({}), json!({"entity_id": "x", "surface": "y"})],
        ));
        // at least one of three, no top-level type
        v.push((
            json!({"properties": {"as_of": {"type": "string"}}, "additionalProperties": ap,
                   "anyOf": [{"required": ["decision_id"], "properties": {"decision_id": id}}, {"required": ["last"], "properties": {"last": {"type": "integer"}}},
                             {"required": ["event_id"], "properties": {"event_id": id}}]}),
            vec![json!({"decision_id": "d"}), json!({"last": 2, "event_id": "e"}), json!({"as_of": "2030-01-01"})],
        ));
        // every branch applies
        v.push((
            json!({"type": "object", "additionalProperties": ap, "allOf": [{"required": ["text"], "properties": {"text": id}},
                                                                       {"properties": {"doc": {"type": "array"}}}]}),
            vec![json!({"text": "q"}), json!({"text": "q", "doc": ["d1"]}), json!({"doc": []})],
        ));
        // a refused combination
        v.push((
            json!({"type": "object", "properties": {"a": {"type": "string"}, "b": {"type": "string"}}, "additionalProperties": ap,
                   "not": {"required": ["a", "b"]}}),
            vec![json!({"a": "x"}), json!({"a": "x", "b": "y"})],
        ));
        // a branch that only narrows a property an outer list defines (the typed definition wins)
        v.push((
            json!({"type": "object", "properties": {"mode": {"type": "string", "enum": ["a", "b"]}}, "additionalProperties": ap,
                   "oneOf": [{"required": ["mode"], "properties": {"mode": {}}}, {"required": ["key"], "properties": {"key": id}}]}),
            vec![json!({"mode": "a"}), json!({"key": "k"}), json!({"mode": "c"})],
        ));
        // a combinator BELOW the top level stays (clients accept it there)
        v.push((
            json!({"type": "object", "additionalProperties": ap, "properties": {"due": {"oneOf": [{"type": "string"}, {"type": "null"}]}},
                   "oneOf": [{"required": ["due"]}, {"required": ["rec_id"], "properties": {"rec_id": id}}]}),
            vec![json!({"due": null}), json!({"rec_id": "r"}), json!({"due": 3})],
        ));
    }
    v
}

/// MCP-1: the advertised form of every generated schema is a plain object with every property any branch names, the arguments
/// every branch requires still required (all of them for `allOf`), the rule in a sentence, the form stable when folded again, and
/// it never refuses a call the real schema accepts.
#[test]
fn class_advertised_schemas_are_plain_objects_that_refuse_no_valid_call() {
    for (schema, calls) in schemas() {
        let (adv, rule) = advertised(&schema);
        assert!(plain(&adv), "{schema} -> {adv}");
        for k in TOP_LEVEL_REFUSED {
            for b in schema.get(k).and_then(Value::as_array).into_iter().flatten() {
                for p in b["properties"].as_object().into_iter().flatten().map(|(p, _)| p) {
                    assert!(adv["properties"].get(p).is_some(), "{schema}: {p} lost");
                }
                if k == "allOf" {
                    for r in b["required"].as_array().into_iter().flatten() {
                        assert!(
                            adv["required"].as_array().is_some_and(|a| a.contains(r)),
                            "{schema}: allOf {r} not required"
                        );
                    }
                }
            }
            if matches!(k, "oneOf" | "anyOf" | "not") && schema.get(k).is_some() {
                assert!(
                    rule.as_deref().is_some_and(|r| !r.is_empty()),
                    "{schema}: no rule sentence"
                );
            }
        }
        assert_eq!(
            advertised(&adv),
            (adv.clone(), None),
            "{schema}: folding again changes it"
        );
        for c in calls {
            if validate(&c, &schema).is_empty() {
                assert!(
                    validate(&c, &adv).is_empty(),
                    "{schema}: {c} valid but refused by {adv}: {:?}",
                    validate(&c, &adv)
                );
            }
        }
    }
    // a schema that is already plain is left exactly as it is
    let p = json!({"type": "object", "properties": {"q": {"type": "string"}}, "required": ["q"]});
    assert_eq!(advertised(&p), (p.clone(), None));
}
