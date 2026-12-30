//! The published site-profile schema (`spec/schemas/config/site.schema.json`) against `Site::from_value` and the example profile.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // a test fails by panicking

use serde_json::Value;
use tks_schema::{json_examples, load, validate_file};
use tks_site::{ENTITY_TYPES, EXAMPLE_JSON, Site};

#[test]
fn spec_the_example_profile_validates() {
    let v: Value = serde_json::from_str(EXAMPLE_JSON).unwrap();
    let issues = validate_file("config/site.schema.json", &v);
    assert!(issues.is_empty(), "{issues:?}");
}

#[test]
fn spec_site_examples_agree_with_from_value() {
    let mut out = Vec::new();
    for (f, v) in json_examples("config/site", "valid") {
        if let Err(e) = Site::from_value(&v) {
            out.push(format!("valid/{f}: refused: {e}"));
        }
    }
    for (f, v) in json_examples("config/site", "invalid") {
        if Site::from_value(&v).is_ok() {
            out.push(format!("invalid/{f}: accepted"));
        }
    }
    assert!(out.is_empty(), "{out:#?}");
}

#[test]
fn spec_entity_types_equal_the_schema_enum() {
    let s = load("config/site.schema.json").unwrap();
    let text = s.to_string();
    for t in ENTITY_TYPES {
        assert!(
            text.contains(&format!("\"{t}\"")),
            "{t} missing from the site schema"
        );
    }
    let props: Vec<&String> = s["properties"].as_object().unwrap().keys().collect();
    let example: Value = serde_json::from_str(EXAMPLE_JSON).unwrap();
    for k in example.as_object().unwrap().keys() {
        assert!(props.contains(&k), "example key {k} has no schema property");
    }
}

#[test]
fn spec_every_schema_property_is_a_key_the_code_reads() {
    let s = load("config/site.schema.json").unwrap();
    for (k, p) in s["properties"].as_object().unwrap() {
        let sample = match (k.as_str(), p["type"].as_str()) {
            ("version", _) => continue,
            ("object_shapes" | "anchor_patterns", _) => serde_json::json!([]),
            ("author_label_pattern", _) => Value::from("^bot:(.+)$"),
            (_, Some("array")) => serde_json::json!(["word"]),
            _ => Value::from("word"),
        };
        let v = serde_json::json!({"version": 1, k.as_str(): sample});
        assert!(Site::from_value(&v).is_ok(), "{k}: refused by the code");
        assert!(
            validate_file("config/site.schema.json", &v).is_empty(),
            "{k}: refused by the schema"
        );
    }
    assert!(Site::from_value(&serde_json::json!({"version": 1, "no_such_key": []})).is_err());
}
