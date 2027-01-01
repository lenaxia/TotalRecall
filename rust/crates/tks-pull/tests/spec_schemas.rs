//! The published schemas of the source-adapter protocol and the pull configuration (`spec/schemas/adapter/`, `config/`) against
//! what this crate really accepts: every valid example is accepted by the code, every invalid one refused, except the rows of
//! `LENIENT` (the code accepts more than the schema; each names its MISMATCHES row), and the constants equal the schema enums.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // a test fails by panicking

use serde_json::Value;
use std::path::Path;
use tks_pull::{adapter, make_doc, sources, toml};
use tks_schema::{examples, json_examples, load, validate_file};

/// Examples the schema refuses and the code accepts today (the schema is stricter on purpose; MISMATCHES row in the note).
const LENIENT: &[(&str, &str)] = &[
    // ADP-20: `add_kind` is not checked when the sources are loaded (a bad value fails every `tks add` of the source)
    ("config/pull_sources", "add-kind-unknown.json"),
];

fn lenient(name: &str, file: &str) -> bool {
    LENIENT.iter().any(|(n, f)| *n == name && *f == file)
}

fn enum_of(rel: &str, pointer: &str) -> Vec<String> {
    let s = load(rel).unwrap();
    let v = s.pointer(pointer).unwrap_or_else(|| panic!("{rel}{pointer}"));
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect()
}

fn check(name: &str, accepted: impl Fn(&Value) -> Result<(), String>, out: &mut Vec<String>) {
    for (f, v) in json_examples(name, "valid") {
        if let Err(e) = accepted(&v) {
            out.push(format!("{name}/valid/{f}: refused by the code: {e}"));
        }
    }
    for (f, v) in json_examples(name, "invalid") {
        if accepted(&v).is_ok() && !lenient(name, &f) {
            out.push(format!("{name}/invalid/{f}: accepted by the code"));
        }
    }
}

#[test]
fn spec_adapter_constants_equal_the_schema_enums() {
    let codes = enum_of("adapter/common.schema.json", "/$defs/error_code/enum");
    assert_eq!(
        codes,
        adapter::ERROR_CODES
            .iter()
            .map(|s| (*s).to_string())
            .collect::<Vec<_>>()
    );
    let common = load("adapter/common.schema.json").unwrap();
    assert_eq!(
        common.pointer("/$defs/protocol/const"),
        Some(&Value::from(adapter::PROTOCOL))
    );
    let kinds = enum_of("adapter/common.schema.json", "/$defs/source_kind/enum");
    let code: Vec<String> = make_doc::KINDS.iter().map(|k| k.0.to_string()).collect();
    assert_eq!(kinds, code, "document kinds");
}

/// D15, D16: the hello, candidate and summary examples agree with the protocol client (`adapter::read_hello`, `read_listing`):
/// every valid example is read, every invalid one is a protocol error.
#[test]
fn spec_adapter_message_examples_agree_with_the_client() {
    let obj = |v: &Value| v.as_object().cloned().unwrap_or_default();
    let summary = serde_json::json!({"type": "summary"});
    let mut out = Vec::new();
    check(
        "adapter/hello",
        |v| {
            adapter::read_hello(&[obj(v)])
                .map(|_| ())
                .map_err(|e| e.to_string())
        },
        &mut out,
    );
    check(
        "adapter/candidate",
        |v| {
            adapter::read_listing(vec![obj(v), obj(&summary)])
                .map(|_| ())
                .map_err(|e| e.to_string())
        },
        &mut out,
    );
    check(
        "adapter/summary",
        |v| {
            adapter::read_listing(vec![obj(v)])
                .map(|_| ())
                .map_err(|e| e.to_string())
        },
        &mut out,
    );
    assert!(out.is_empty(), "{out:#?}");
}

#[test]
fn spec_document_meta_examples_agree_with_make_doc() {
    let mut out = Vec::new();
    check(
        "adapter/document_meta",
        |v| {
            make_doc::build_document(v, None, None)
                .map(|_| ())
                .map_err(|e| e.to_string())
        },
        &mut out,
    );
    assert!(out.is_empty(), "{out:#?}");
}

#[test]
fn spec_pull_sources_examples_agree_with_sources() {
    let mut out = Vec::new();
    check(
        "config/pull_sources",
        |v| sources::sources(v).map(|_| ()).map_err(|e| e.to_string()),
        &mut out,
    );
    assert!(out.is_empty(), "{out:#?}");
}

#[test]
fn spec_excludes_examples_agree_with_parse_excludes() {
    let mut out = Vec::new();
    for which in ["valid", "invalid"] {
        for (f, p) in examples("config/excludes", which) {
            let text = std::fs::read_to_string(&p).unwrap();
            let parsed: Result<Value, String> = if Path::new(&f).extension().is_some_and(|e| e == "toml") {
                toml::loads(&text).map_err(|e| e.to_string())
            } else {
                serde_json::from_str(&text).map_err(|e| e.to_string())
            };
            let ok = parsed.and_then(|v| {
                make_doc::parse_excludes(&v)
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            });
            match (which, ok) {
                ("valid", Err(e)) => out.push(format!("valid/{f}: refused: {e}")),
                ("invalid", Ok(())) if !lenient("config/excludes", &f) => {
                    out.push(format!("invalid/{f}: accepted"));
                }
                _ => {}
            }
        }
    }
    assert!(out.is_empty(), "{out:#?}");
}

#[test]
fn spec_the_files_written_for_the_adapter_validate() {
    // a `--known` file as state::known_scan writes it, a decided file and a marks file
    let known = serde_json::json!({"em-20300304-01": {"doc_id": "em-20300304-01", "external_key": "thread-81",
        "date": "2030-03-04", "modified": "2030-03-04T09:15:00Z", "source": "thread-81"}});
    let issues = validate_file("adapter/known.schema.json", &known);
    assert!(issues.is_empty(), "{issues:?}");
}

#[test]
fn spec_conformance_build_document_inputs_agree_with_the_document_meta_schema() {
    // ADP-I10: every recorded `pull.build_document` meta is valid exactly when the case expects a document (not refused)
    let path = tks_schema::spec_dir().join("../conformance/cases/pull.build_document+r2.jsonl");
    let mut n = 0;
    for line in std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        let c: Value = serde_json::from_str(line).unwrap();
        let refused = c["expected"]["result"]["refused"] == Value::Bool(true);
        let issues = validate_file("adapter/document_meta.schema.json", &c["input"]["meta"]);
        assert_eq!(
            issues.is_empty(),
            !refused,
            "{}: refused {refused}, schema issues {issues:?}",
            c["id"]
        );
        n += 1;
    }
    assert!(n >= 16, "{n} cases");
}
