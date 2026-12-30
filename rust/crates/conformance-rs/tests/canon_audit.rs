//! Canonical-JSON audit (R-1 integrator, 2026-12-14): every helper that hashes or canonicalises JSON must sort object keys at
//! EVERY level by code point, as Python's `json.dumps(sort_keys=True)` does, whatever the insertion order of the `Value` (the
//! workspace enables `serde_json` `preserve_order`). The input is inserted UNSORTED, with keys whose order differs by insertion, case
//! (`Z` < `a`) and non-ASCII (`é`, `ä` after `z`); every expected string was produced by the Python reference (`json.dumps`,
//! `tks.workspace._canon`, `tks.idempotency.request_sha256`, `tks.sources.contract`, `tks.statedump`). The hashing sites route
//! through these helpers.

use serde_json::Value;

const SRC: &str = "{\"z\": 1, \"a\": {\"y\": [{\"q\": true, \"b\": null}], \"é\": \"ünï\", \"A\": 0.5}, \"Z\": \"x\", \"ä\": [3, \"é\"]}";
const CA: &str = "{\"Z\":\"x\",\"a\":{\"A\":0.5,\"y\":[{\"b\":null,\"q\":true}],\"\\u00e9\":\"\\u00fcn\\u00ef\"},\"z\":1,\"\\u00e4\":[3,\"\\u00e9\"]}";
const CR: &str =
    "{\"Z\":\"x\",\"a\":{\"A\":0.5,\"y\":[{\"b\":null,\"q\":true}],\"é\":\"ünï\"},\"z\":1,\"ä\":[3,\"é\"]}";
const DR: &str = "{\"Z\": \"x\", \"a\": {\"A\": 0.5, \"y\": [{\"b\": null, \"q\": true}], \"é\": \"ünï\"}, \"z\": 1, \"ä\": [3, \"é\"]}";
const DA: &str = "{\"Z\": \"x\", \"a\": {\"A\": 0.5, \"y\": [{\"b\": null, \"q\": true}], \"\\u00e9\": \"\\u00fcn\\u00ef\"}, \"z\": 1, \"\\u00e4\": [3, \"\\u00e9\"]}";
const I1R: &str = "{\n \"Z\": \"x\",\n \"a\": {\n  \"A\": 0.5,\n  \"y\": [\n   {\n    \"b\": null,\n    \"q\": true\n   }\n  ],\n  \"é\": \"ünï\"\n },\n \"z\": 1,\n \"ä\": [\n  3,\n  \"é\"\n ]\n}";
const I1A: &str = "{\n \"Z\": \"x\",\n \"a\": {\n  \"A\": 0.5,\n  \"y\": [\n   {\n    \"b\": null,\n    \"q\": true\n   }\n  ],\n  \"\\u00e9\": \"\\u00fcn\\u00ef\"\n },\n \"z\": 1,\n \"\\u00e4\": [\n  3,\n  \"\\u00e9\"\n ]\n}";
const I2A: &str = "{\n  \"Z\": \"x\",\n  \"a\": {\n    \"A\": 0.5,\n    \"y\": [\n      {\n        \"b\": null,\n        \"q\": true\n      }\n    ],\n    \"\\u00e9\": \"\\u00fcn\\u00ef\"\n  },\n  \"z\": 1,\n  \"\\u00e4\": [\n    3,\n    \"\\u00e9\"\n  ]\n}";
const WS: &str =
    "{\"Z\":\"x\",\"a\":{\"A\":0.5,\"y\":[{\"b\":null,\"q\":true}],\"é\":\"ünï\"},\"z\":1,\"ä\":[3,\"é\"]}";
const REQ: &str = "8e3086ef25e3e40c732de8553a3a77461850ab66ddd076999fd3237e45d6b9da";
const SD: &str = "{\n \"Z\": \"x\",\n \"a\": {\n  \"A\": 0.5,\n  \"y\": [\n   {\n    \"b\": null,\n    \"q\": true\n   }\n  ],\n  \"é\": \"ünï\"\n },\n \"z\": 1,\n \"ä\": [\n  3,\n  \"é\"\n ]\n}";

fn v() -> Value {
    serde_json::from_str(SRC).unwrap_or(Value::Null)
}

#[test]
fn input_keeps_insertion_order() {
    // the premise: without explicit sorting a serialised Value keeps the insertion order
    assert_eq!(
        serde_json::to_string(&v()).expect("dump"),
        SRC.replace(", ", ",").replace(": ", ":")
    );
}

#[test]
fn tks_ids_canonical_json() {
    assert_eq!(tks_core::ids::canonical_json(&v()), CA);
}

#[test]
fn tks_store_pyjson_all_forms() {
    assert_eq!(tks_store::pyjson::dumps_compact(&v()), CR);
    assert_eq!(tks_store::pyjson::dumps_sorted(&v()), DR);
    assert_eq!(tks_store::pyjson::dumps_compact_ascii(&v()), CA);
    assert_eq!(tks_store::pyjson::dumps_indent(&v(), 1), I1R);
    assert_eq!(tks_store::pyjson::dumps_indent_ascii(&v(), 2), I2A);
}

#[test]
fn tks_workspace_canon_and_idempotency_hash() {
    assert_eq!(tks_workspace::canon(&v()), WS);
    assert_eq!(tks_workspace::idempotency::request_sha256(&v()), REQ);
}

#[test]
fn tks_pyval_sorted() {
    // (the lookup-source contract's canonical form and request hash went with tks-sources, sources-prune SP-2)
    assert_eq!(tks_core::pyval::py_json_dumps_sorted(&v()), DA);
}

#[test]
fn tks_pyjson_sorted_options() {
    use tks_core::pyjson::Dumps;
    assert_eq!(Dumps::default().sorted(true).dumps(&v()), DA);
    assert_eq!(Dumps::compact().sorted(true).dumps(&v()), CA);
    assert_eq!(Dumps::default().indent(1).sorted(true).dumps(&v()), I1A);
    assert_eq!(Dumps::default().ascii(false).sorted(true).dumps(&v()), DR);
}

#[test]
fn tks_statedump_and_engine_pydump() {
    assert_eq!(tks_store::statedump::canonical_json(&v()), SD);
    assert_eq!(
        tks_core::pyjson::Dumps::default()
            .indent(2)
            .sorted(true)
            .dumps(&v()),
        I2A
    );
}
