//! dist-room DS-2: the JSON data files are compiled in minified by `rust/tools/json_min.rs` (whitespace outside strings dropped).
//! Class: a minified data file parses to a different value than its source (a byte inside a string lost, a key reordered or
//! dropped, a number rewritten). Every data file of every crate that minifies is checked, plus synthetic texts with the hard cases
//! (spaces, tabs and newlines inside strings, escaped quotes and backslashes, a backslash before the closing quote, duplicate keys,
//! non-ASCII text, number forms); and tks-cli's compiled-in copies are the minifier's output of their sources.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // a test

mod json_min {
    include!("../../../tools/json_min.rs");
    pub fn min(s: &str) -> String {
        minify_json(s)
    }
}

use serde_json::Value;

fn same(src: &str, what: &str) {
    let m = json_min::min(src);
    let a: serde_json::Result<Value> = serde_json::from_str(src);
    let b: serde_json::Result<Value> = serde_json::from_str(&m);
    assert!(a.is_ok(), "{what}: source does not parse");
    assert!(b.is_ok(), "{what}: minified does not parse");
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(a, b, "{what}: value");
    // preserve_order: the same keys in the same order
    assert_eq!(a.to_string(), b.to_string(), "{what}: key order");
    assert!(m.len() <= src.len(), "{what}: grew");
    assert!(!m.contains('\n'), "{what}: a newline outside a string survived");
}

const DATA: &[&str] = &[
    "data/api_cli.json",
    "data/clarify.json",
    "data/commitments.json",
    "data/extract.json",
    "data/passes_links.json",
    "data/registry_events.json",
    "data/split.json",
    "data/alias_guard.json",
    "data/merge.json",
    "data/http_server.json",
    "data/passes.json",
    "../tks-dates/data/holidays.json",
    "../tks-dates/data/horizons.json",
    "../tks-recall/data/cues.json",
    "../tks-mcp/data/legacy-tools.json",
];

#[test]
fn class_minified_data_parses_to_the_source_value() {
    let dir = env!("CARGO_MANIFEST_DIR");
    for rel in DATA {
        let src = std::fs::read_to_string(format!("{dir}/{rel}"));
        assert!(src.is_ok(), "{rel}: unreadable");
        let src = src.unwrap();
        same(&src, rel);
    }
}

#[test]
fn class_minified_json_keeps_strings_and_numbers() {
    let cases = [
        // spaces, tab and newline escapes inside a string; a real space and an escaped quote
        "{\n  \"a b\" : \"x  y\\t\\n\\\" z\" ,\n  \"n\": 1\n}",
        // a backslash right before the closing quote, then more keys
        "{ \"p\": \"C:\\\\dir\\\\\", \"q\" : [ 1 , 2.50 , -0.0, 1e+30 ] }",
        // duplicate keys: the last one wins in both
        "{\"k\": 1,\n \"k\": 2}",
        // non-ASCII text and a literal tab inside a value, raw tab outside
        "{\t\"Zoë Quarrington\":\t\"2030-03-04 — “due”  ok\"}",
        // nested arrays and objects, empty ones, true / false / null
        "[ { } , [ ] , true , false , null , { \"x\" : [ { \"y\" : \"  \" } ] } ]",
        // a string that looks like JSON
        "{\"s\": \"{ \\\"t\\\" : [ 1, 2 ] }\"}",
    ];
    for (i, c) in cases.iter().enumerate() {
        same(c, &format!("case {i}"));
    }
    // near-miss: the whitespace inside every string survives byte for byte
    let m = json_min::min("{\"a\": \"  two  spaces \\\" and\\\\ \"}");
    assert_eq!(m, "{\"a\":\"  two  spaces \\\" and\\\\ \"}");
}

#[test]
fn class_compiled_in_specs_are_the_minified_sources() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let built = [
        ("api_cli", include_str!(concat!(env!("OUT_DIR"), "/api_cli.json"))),
        ("clarify", include_str!(concat!(env!("OUT_DIR"), "/clarify.json"))),
        (
            "commitments",
            include_str!(concat!(env!("OUT_DIR"), "/commitments.json")),
        ),
        ("merge", include_str!(concat!(env!("OUT_DIR"), "/merge.json"))),
        (
            "http_server",
            include_str!(concat!(env!("OUT_DIR"), "/http_server.json")),
        ),
    ];
    for (name, text) in built {
        let src = std::fs::read_to_string(format!("{dir}/data/{name}.json")).unwrap();
        assert_eq!(text, json_min::min(&src), "{name}");
    }
}
