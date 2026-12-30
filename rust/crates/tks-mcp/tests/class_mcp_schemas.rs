//! The published MCP tool schemas (`spec/schemas/mcp/tools/<tool>.input.schema.json`) against the catalogues the server lists:
//! for every tool of the `daily`, `owner` and `full` profiles the published input schema, without its annotations, is the
//! schema the server validates arguments with, and the tool is in the schema's `x-profiles`; the `legacy` catalogue lists the
//! published legacy schemas. The `tools/list` answers validate against `mcp/jsonrpc/tools-list.result`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // a test fails by panicking

use serde_json::{Map, Value, json};
use tks_mcp::Catalogue;
use tks_schema::{schemas_dir, validate_file};

fn strip(v: &Value, top: bool) -> Value {
    match v {
        Value::Object(m) => {
            let mut out = Map::new();
            for (k, x) in m {
                if k.starts_with("x-")
                    || (top && matches!(k.as_str(), "$schema" | "$id" | "title" | "description"))
                {
                    continue;
                }
                out.insert(k.clone(), strip(x, false));
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| strip(x, false)).collect()),
        _ => v.clone(),
    }
}

fn published(name: &str) -> Option<Value> {
    let p = schemas_dir().join("mcp/tools").join(name);
    let t = std::fs::read_to_string(p).ok()?;
    serde_json::from_str(&t).ok()
}

#[test]
fn spec_daily_family_input_schemas_are_the_published_ones() {
    let mut out = Vec::new();
    for profile in ["daily", "owner", "full"] {
        let cat = Catalogue::get(profile).unwrap();
        for t in &cat.tools {
            let Some(file) = published(&format!("{}.input.schema.json", t.name)) else {
                out.push(format!("{profile}/{}: no published input schema", t.name));
                continue;
            };
            let profiles = file["x-profiles"].as_array().cloned().unwrap_or_default();
            if !profiles.contains(&json!(profile)) {
                out.push(format!("{profile}/{}: not in x-profiles {profiles:?}", t.name));
            }
            if strip(&file, true) != strip(&t.schema, false) {
                out.push(format!(
                    "{profile}/{}: published {} vs served {}",
                    t.name,
                    strip(&file, true),
                    t.schema
                ));
            }
        }
    }
    assert!(out.is_empty(), "{out:#?}");
}

#[test]
fn spec_legacy_input_schemas_are_the_published_ones() {
    let mut out = Vec::new();
    let cat = Catalogue::get("legacy").unwrap();
    for t in &cat.tools {
        let file = published(&format!("{}.legacy.input.schema.json", t.name))
            .or_else(|| published(&format!("{}.input.schema.json", t.name)));
        let Some(file) = file else {
            out.push(format!("legacy/{}: no published schema", t.name));
            continue;
        };
        let mut want = strip(&file, true);
        if let Value::Object(m) = &mut want {
            m.remove("additionalProperties");
        }
        let mut got = strip(&t.listing["inputSchema"], false);
        if let Value::Object(m) = &mut got {
            m.remove("additionalProperties");
        }
        if want != got {
            out.push(format!("legacy/{}: published {want} vs listed {got}", t.name));
        }
    }
    assert!(out.is_empty(), "{out:#?}");
}

#[test]
fn spec_tools_list_answers_validate() {
    for profile in ["daily", "owner", "full", "legacy"] {
        let cat = Catalogue::get(profile).unwrap();
        let tools: Vec<Value> = cat.tools.iter().map(|t| t.listing.clone()).collect();
        let issues = validate_file(
            "mcp/jsonrpc/tools-list.result.schema.json",
            &json!({"jsonrpc": "2.0", "id": 1, "result": {"tools": tools}}),
        );
        assert!(issues.is_empty(), "{profile}: {issues:?}");
    }
}
