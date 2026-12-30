use super::*;
use serde_json::json;

fn id(prefix: &str, parts: &[Part<'_>]) -> String {
    stable_id(prefix, parts, MIN_LENGTH).unwrap()
}

#[test]
fn golden_stable_ids_from_the_reference() {
    assert_eq!(id("x", &[Part::Str("a")]), "x-a95a521a53d30c11d42f491f");
    assert_eq!(id("p", &[]), "p-f2c7cdefcae729ac71a98fa2");
    assert_eq!(id("p", &[Part::Null]), "p-45f46b4ab31e3bace24959cc");
    assert_eq!(
        id(
            "p",
            &[Part::Bool(true), Part::Bool(false), Part::Int(0), Part::Int(-1)]
        ),
        "p-0e450b425b90db86de648f83"
    );
    assert_eq!(
        id("p", &[Part::Int(9_007_199_254_740_993)]),
        "p-033b1752853ab911469291c4"
    );
    assert_eq!(id("p", &[Part::Str("\u{1f600}")]), "p-04d25f61f98e77741c2bdb83");
    // a lone surrogate hashes through the UTF-16 spelling
    let lone: Vec<u16> = "bad".encode_utf16().chain([0xd800]).collect();
    assert_eq!(id("p", &[Part::Utf16(&lone)]), "p-d58fcbe8e7104ca6bc3238eb");
}

#[test]
fn canonical_text_is_length_safe_and_ascii() {
    assert_eq!(
        canonical_text("p", &[Part::Str("a"), Part::Str("bc")]).unwrap(),
        "[\"p\",\"a\",\"bc\"]"
    );
    assert_ne!(
        canonical_text("p", &[Part::Str("ab"), Part::Str("c")]).unwrap(),
        canonical_text("p", &[Part::Str("a"), Part::Str("bc")]).unwrap()
    );
    let t = canonical_text("d\u{f6}c", &[Part::Str("a\"\\\n\t\u{7f}\u{0}\u{e9}")]).unwrap();
    assert_eq!(t, "[\"d\\u00f6c\",\"a\\\"\\\\\\n\\t\\u007f\\u0000\\u00e9\"]");
    assert!(t.is_ascii());
}

#[test]
fn errors_follow_the_reference_order() {
    use crate::FaultKind::InvalidValue;
    assert_eq!(
        stable_hex("", &[], 23).unwrap_err().kind,
        InvalidValue,
        "length is checked first"
    );
    assert_eq!(stable_hex("", &[], 24).unwrap_err().kind, InvalidValue);
    assert!(stable_hex("p", &[], 65).is_err());
    assert_eq!(stable_hex("p", &[Part::Str("a")], 64).unwrap().len(), 64);
    assert_eq!(
        stable_hex("p", &[Part::Str("a")], 40).unwrap(),
        "9782c2a969bf4e76339c97e823ac3e511559ebbd"
    );
}

#[test]
fn fact_ids_match_the_reference() {
    let k = FactKey {
        subject: "greta",
        predicate: "owns",
        qualifiers: &[],
        object: "oven-rota",
        observed_at: "2026-02-20",
        source_doc: "bake.md",
        assertion_mode: "OBSERVATION",
        valid_from: Some("2026-02-20"),
    };
    assert_eq!(
        fact_ids(&k),
        (
            "4ad3efb0f5a92646fc986c07".to_string(),
            "b814fcd25e2132f4f166b90e".to_string()
        )
    );
    let none = FactKey {
        valid_from: None,
        ..k
    };
    let empty = FactKey {
        valid_from: Some(""),
        ..k
    };
    assert_eq!(fact_ids(&none), fact_ids(&empty));
    // qualifiers are order independent
    let a = FactKey {
        qualifiers: &[("region", "eu"), ("milestone", "ga")],
        ..k
    };
    let b = FactKey {
        qualifiers: &[("milestone", "ga"), ("region", "eu")],
        ..k
    };
    assert_eq!(fact_ids(&a), fact_ids(&b));
    assert_eq!(
        canonical_qualifiers([("region", "eu"), ("a", "b")]),
        vec!["a=b", "region=eu"]
    );
}

#[test]
fn clarification_ids() {
    assert_eq!(clarification_id("SINK ENJIN"), clarification_id("sink enjin"));
    assert_eq!(clarification_id("\u{130}"), "fbbdb347060082cf");
    assert_ne!(clarification_id("Stra\u{df}e"), clarification_id("STRASSE"));
    assert_eq!(clarification_id("").len(), 16);
}

#[test]
fn canonical_json_sorts_and_escapes() {
    let v = json!({"b": [1, "\u{e9}"], "a": {"z": null, "y": true}});
    assert_eq!(
        canonical_json(&v),
        r#"{"a":{"y":true,"z":null},"b":[1,"\u00e9"]}"#
    );
    assert_eq!(canonical_json(&json!("\u{1f600}")), "\"\\ud83d\\ude00\"");
}
