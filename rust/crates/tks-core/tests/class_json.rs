//! Class-level regression test (rust-port-common "CLASS-LEVEL REGRESSION TESTS") for SW-4: the one JSON value parser answers
//! exactly as `serde_json` does, for valid and invalid text and bytes.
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

use serde_json::Value;

#[test]
fn class_the_shared_json_parser_is_serde_json() {
    let cases = [
        r#"{"a": [1, 2.5, -0, 1e300, 18446744073709551615, -9223372036854775808], "b": {"c": null, "d": true}}"#,
        r#""\u00e9\ud83d\ude00 tab\t""#,
        r#"{"a": 1, "a": 2}"#,
        "[]",
        "  {}  ",
        "{\"k\": \"v\"} trailing",
        "",
        "{\"unterminated\": ",
        "[1, 2,]",
        "NaN",
        r#""\ud800""#,
        "123456789012345678901234567890",
    ];
    for c in cases {
        let ours = tks_core::json::parse_str(c).ok();
        let theirs = serde_json::from_str::<Value>(c).ok();
        assert_eq!(ours, theirs, "{c:?}");
        assert_eq!(
            tks_core::json::parse_slice(c.as_bytes()).ok(),
            theirs,
            "{c:?} as bytes"
        );
    }
    for b in [&b"\xff\xfe{}"[..], b"{\"a\": \"\xc3\x28\"}", b"\"ok\""] {
        assert_eq!(
            tks_core::json::parse_slice(b).ok(),
            serde_json::from_slice::<Value>(b).ok(),
            "{b:?}"
        );
    }
}
