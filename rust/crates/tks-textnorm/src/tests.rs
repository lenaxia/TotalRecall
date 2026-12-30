use super::*;

#[test]
fn newlines() {
    assert_eq!(normalize_newlines("a\r\nb\rc\n"), "a\nb\nc\n");
    assert_eq!(normalize_newlines("a\u{2028}b\u{85}"), "a\u{2028}b\u{85}");
    assert_eq!(decode_bytes(b"\xEF\xBB\xBFhi\r\nthere"), "hi\nthere");
    assert_eq!(decode_bytes(b"a\xFFb"), "a\u{FFFD}b");
}

#[test]
fn whitespace_set_is_python_isspace_plus_zero_width() {
    for c in [
        '\t', '\n', '\u{b}', '\u{c}', '\r', '\u{1c}', '\u{1f}', ' ', '\u{85}', '\u{a0}', '\u{1680}',
        '\u{2000}', '\u{200a}', '\u{2028}', '\u{2029}', '\u{202f}', '\u{205f}', '\u{3000}', '\u{200b}',
        '\u{2060}', '\u{feff}',
    ] {
        assert!(is_ws(c), "{c:?} must be whitespace");
    }
    for c in [
        '\u{200c}', '\u{200d}', '\u{200e}', '\u{202a}', '\u{2066}', '\u{180e}', 'a', '_',
    ] {
        assert!(!is_ws(c), "{c:?} must not be whitespace");
    }
}

#[test]
fn collapse() {
    assert_eq!(collapse_ws("  a \t\n b\u{a0}\u{200b}c  "), "a b c");
    assert_eq!(collapse_ws(""), "");
    assert_eq!(collapse_ws(" \u{200b} "), "");
    // ZWNJ / ZWJ are part of words
    assert_eq!(collapse_ws("a\u{200d}b"), "a\u{200d}b");
    assert_eq!(words(" x  y "), vec!["x", "y"]);
    assert_eq!(words("   ").len(), 0);
}

#[test]
fn match_key_is_canonical_caseless() {
    assert_eq!(match_key("Cafe\u{301}"), match_key("CAF\u{c9}"));
    assert_eq!(match_key("Strasse"), match_key("STRA\u{df}E"));
    assert_eq!(match_key("  Sprout   Row "), "sprout row");
    assert_ne!(match_key("cafe"), match_key("caf\u{e9}"), "no accent stripping");
    assert_eq!(match_key(""), "");
}

#[test]
fn loose_key_rules() {
    assert_eq!(
        loose_key("SOURDOUGH STARTER Project", false),
        "sourdough starter project"
    );
    assert_eq!(loose_key("long-ish explanation", false), "long ish explanation");
    assert_eq!(loose_key("Caf\u{e9}", false), "cafe"); // marks dropped by NFKD + ccc
    assert_eq!(loose_key("O'Brien", false), "obrien");
    assert_eq!(loose_key("O\u{2019}Brien", true), "o brien");
    assert_eq!(
        loose_key("\u{41f}\u{440}\u{438}\u{432}\u{435}\u{442}", false),
        "\u{43f}\u{440}\u{438}\u{432}\u{435}\u{442}"
    );
    assert_eq!(loose_key("a__b--c", false), "a b c");
    assert_eq!(loose_key("\u{ff21}\u{ff22}", false), "ab"); // fullwidth via NFKD
    assert_eq!(loose_key("", false), "");
}

#[test]
fn quotes() {
    assert!(quote_in_text("a  b", "x a\n b y"));
    assert!(!quote_in_text("A b", "a b"));
    assert!(!quote_in_text("", "a"));
    assert!(!quote_in_text("   ", "a"));
    assert!(quote_in_text("cafe\u{301}", "caf\u{e9}"));
    // ZWSP is whitespace: "foo<ZWSP>bar" is "foo bar", so it differs from "foobar"
    assert!(!quote_in_text("foobar", "foo\u{200b}bar"));
    assert!(quote_in_text("foo bar", "foo\u{200b}bar"));
    assert!(quote_in_text("foo bar", "foo\u{200b} bar"));
    // ZWJ is not whitespace: it stays inside the word
    assert!(!quote_in_text("foo bar", "foo\u{200d}bar"));
}

#[test]
fn find_quote_offsets_are_code_points() {
    let text = "\u{1f600} x  y\n z";
    assert_eq!(find_quote(text, "x y z", 0), Some((2, 9)));
    assert_eq!(find_quote(text, "x y z", 3), None);
    assert_eq!(find_quote(text, "x y z", -5), Some((2, 9)));
    assert_eq!(find_quote("abc", "abc", 4), None);
    assert_eq!(find_quote("abc", "", 0), None);
    // an NFC quote is found in decomposed text via the NFD spelling
    assert_eq!(find_quote("cafe\u{301}!", "caf\u{e9}", 0), Some((0, 5)));
    // and an NFD quote in composed text via the NFC spelling
    assert_eq!(find_quote("caf\u{e9}!", "cafe\u{301}", 0), Some((0, 4)));
    // overlapping prefix then miss
    assert_eq!(find_quote("aab aab b", "aab b", 0), Some((4, 9)));
}

#[test]
fn offsets() {
    let t = "a\u{1f600}b";
    assert_eq!(from_char_offset(t, 2, OffsetUnit::Utf8).unwrap(), 5);
    assert_eq!(from_char_offset(t, 2, OffsetUnit::Utf16).unwrap(), 3);
    assert_eq!(from_char_offset(t, 2, OffsetUnit::Char).unwrap(), 2);
    assert!(from_char_offset(t, 4, OffsetUnit::Utf8).is_err());
    assert_eq!(
        from_char_offset_named(t, 4, "utf32").unwrap_err().kind,
        tks_core::FaultKind::OutOfRange
    );
    assert_eq!(
        from_char_offset_named(t, 1, "utf32").unwrap_err().kind,
        tks_core::FaultKind::InvalidValue
    );
    assert_eq!(to_char_offset(t, 5, OffsetUnit::Utf8).unwrap(), 2);
    assert_eq!(to_char_offset(t, 6, OffsetUnit::Utf8).unwrap(), 3);
    assert_eq!(
        to_char_offset(t, 2, OffsetUnit::Utf8).unwrap_err().kind,
        tks_core::FaultKind::InvalidValue
    );
    assert_eq!(
        to_char_offset(t, 7, OffsetUnit::Utf8).unwrap_err().kind,
        tks_core::FaultKind::OutOfRange
    );
    assert_eq!(
        to_char_offset(t, -1, OffsetUnit::Utf8).unwrap_err().kind,
        tks_core::FaultKind::OutOfRange
    );
    assert_eq!(to_char_offset("", 0, OffsetUnit::Utf8).unwrap(), 0);
    assert_eq!(
        to_char_offset(t, 4, OffsetUnit::Char).unwrap_err().kind,
        tks_core::FaultKind::OutOfRange
    );
    assert_eq!(
        to_char_offset_named(t, 0, "bytes").unwrap_err().kind,
        tks_core::FaultKind::InvalidValue
    );
}

#[test]
fn char_index_round_trip() {
    let t = "a\u{e9}\u{1f600}z";
    let ix = CharIndex::new(t);
    assert_eq!(ix.len(), 4);
    for i in 0..=ix.len() {
        let b = ix.byte_of(i).unwrap();
        assert_eq!(ix.char_of(b), Some(i));
    }
    assert_eq!(ix.char_of(2), None, "inside a two-byte character");
    assert_eq!(ix.byte_of(5), None);
}

#[test]
fn lower_matches_python_final_sigma() {
    // expected values from Python 3.9 `str.lower()`
    assert_eq!("\u{391}\u{3a3}".to_lowercase(), "\u{3b1}\u{3c2}");
    assert_eq!("\u{391}\u{3a3}\u{391}".to_lowercase(), "\u{3b1}\u{3c3}\u{3b1}");
    assert_eq!("\u{3a3}".to_lowercase(), "\u{3c3}");
    assert_eq!("\u{130}".to_lowercase(), "i\u{307}");
    assert_eq!("\u{391}.\u{3a3}".to_lowercase(), "\u{3b1}.\u{3c2}"); // '.' is case-ignorable
    assert_eq!("\u{391}\u{3a3}\u{3a3}".to_lowercase(), "\u{3b1}\u{3c3}\u{3c2}");
    assert_eq!("\u{391}\u{3a3}-\u{391}".to_lowercase(), "\u{3b1}\u{3c2}-\u{3b1}");
    assert_eq!(
        "A\u{3a3}\u{2019}\u{391}".to_lowercase(),
        "a\u{3c3}\u{2019}\u{3b1}"
    );
}

#[test]
fn version_pins_are_visible() {
    let v = unicode_versions();
    assert!(
        v.iter().all(|(_, (major, _, _))| *major >= 13),
        "all tables must be at least Unicode 13: {v:?}"
    );
}

#[test]
fn tail_of_zero_or_less_is_empty() {
    assert_eq!(tail_str("abcdef", 3), "def");
    assert_eq!(tail_str("abcdef", 0), "");
    assert_eq!(tail_str("abcdef", -2), "");
    assert_eq!(tail_str("abcdef", 99), "abcdef");
    assert_eq!(tail_str("a\u{1f600}b", 2), "\u{1f600}b");
    assert_eq!(tail(&[1, 2, 3], 2), [2, 3]);
    assert_eq!(tail(&[1, 2, 3], -1), &[] as &[i32]);
}
