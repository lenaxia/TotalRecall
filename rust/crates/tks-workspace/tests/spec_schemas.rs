//! The published workspace schemas (`spec/schemas/config/policies.schema.json`, `workspace.schema.json`) against
//! `WorkspacePolicies` and a freshly created `workspace.json`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // a test fails by panicking

use serde_json::Value;
use tks_schema::{json_examples, validate_file};
use tks_workspace::{Workspace, WorkspacePolicies};

#[test]
fn spec_default_policies_validate() {
    let v = WorkspacePolicies::default().to_value();
    let issues = validate_file("config/policies.schema.json", &v);
    assert!(issues.is_empty(), "{issues:?}");
}

#[test]
fn spec_policies_examples_round_trip() {
    let mut out = Vec::new();
    for (f, v) in json_examples("config/policies", "valid") {
        match WorkspacePolicies::from_value(Some(&v)) {
            Ok(p) => {
                let issues = validate_file("config/policies.schema.json", &p.to_value());
                if !issues.is_empty() {
                    out.push(format!("valid/{f}: to_value does not validate: {issues:?}"));
                }
            }
            Err(e) => out.push(format!("valid/{f}: refused: {e:?}")),
        }
    }
    for (f, v) in json_examples("config/policies", "invalid") {
        if WorkspacePolicies::from_value(Some(&v)).is_ok() {
            out.push(format!("invalid/{f}: accepted"));
        }
    }
    assert!(out.is_empty(), "{out:#?}");
}

#[test]
fn spec_a_created_manifest_validates() {
    let t = tempfile::tempdir().unwrap();
    Workspace::create(t.path(), Some("spec"), None, None, false, None).unwrap();
    let v: Value =
        serde_json::from_str(&std::fs::read_to_string(t.path().join("workspace.json")).unwrap()).unwrap();
    let issues = validate_file("config/workspace.schema.json", &v);
    assert!(issues.is_empty(), "{issues:?}");
}

/// WP05 (D31): the workspace examples through `Workspace::open` itself: every valid one opens, every invalid one is refused.
#[test]
fn spec_workspace_examples_open_as_the_schema_says() {
    let mut out = Vec::new();
    for (kind, ok) in [("valid", true), ("invalid", false)] {
        for (f, v) in json_examples("config/workspace", kind) {
            let t = tempfile::tempdir().unwrap();
            std::fs::write(t.path().join("workspace.json"), v.to_string()).unwrap();
            let opened = Workspace::open(t.path(), true, None);
            if opened.is_ok() != ok {
                out.push(format!("{kind}/{f}: open {:?}", opened.err().map(|e| e.message)));
            }
        }
    }
    assert!(out.is_empty(), "{out:#?}");
}
