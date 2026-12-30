//! Class-level regression test (rust-port-common "CLASS-LEVEL REGRESSION TESTS") for QF-1: an ambiguous request body (an object
//! that names a key twice, at any depth, in any position) is refused naming the key; distinct keys, the same key in sibling objects
//! and a key repeated only inside a string are not.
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

use tks_http::rules::{StrictJsonError, parse_strict_json};

#[test]
fn class_a_repeated_key_at_any_depth_is_refused() {
    let dup = [
        (r#"{"subject": "halvard", "subject": "x"}"#, "subject"),
        (r#"{"a": 1, "b": 2, "a": 3}"#, "a"),
        (r#"{"q": {"limit": 3, "limit": 4}}"#, "limit"),
        (r#"{"rows": [{"id": 1}, {"id": 2, "id": 3}]}"#, "id"),
        (r#"{"x": {"y": {"z": {"k": 1, "k": 1}}}}"#, "k"),
        (r#"  {"text":"a","predicate":"owns","text":"b"}  "#, "text"),
        (r#"{"\u0061": 1, "a": 2}"#, "a"),
    ];
    for (body, key) in dup {
        match parse_strict_json(body.as_bytes()) {
            Err(StrictJsonError::DuplicateKey(k)) => assert_eq!(k, key, "{body}"),
            other => panic!("{body}: {other:?}"),
        }
    }
    for body in [
        r#"{"a": {"id": 1}, "b": {"id": 2}}"#,
        r#"[{"id": 1}, {"id": 1}]"#,
        r#"{"text": "subject subject", "subject": "x"}"#,
        r#"{"A": 1, "a": 2}"#,
        "   ",
        r#"{"a": "\"a\": 2"}"#,
    ] {
        assert!(parse_strict_json(body.as_bytes()).is_ok(), "{body}");
    }
}
