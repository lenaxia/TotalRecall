//! Unit tests of the regex engine and of the text scanners (the reference's behaviour, each checked against Python 3.9).

use crate::parse::{full_dates, order_hint, parse_partial, pattern_table};
use crate::pyre::{Regex, flex_search, word_chars};
use serde_json::json;

fn cs(s: &str) -> Vec<char> {
    s.chars().collect()
}

fn find(p: &str, icase: bool, text: &str) -> Option<(usize, usize)> {
    let re = Regex::new(p, icase).unwrap();
    re.search(&cs(text)).map(|m| m.span(0).unwrap())
}

#[test]
fn every_reference_pattern_compiles() {
    let table = pattern_table();
    assert_eq!(table.len(), 25);
    for (name, pattern, icase) in table {
        Regex::new(&pattern, icase).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

#[test]
fn lookaround_and_boundaries() {
    assert_eq!(find(r"(?<![0-9-])[0-9]{4}", false, "x-2026 2027"), Some((7, 11)));
    assert_eq!(find(r"[0-9]{2}(?![0-9])", false, "123 45"), Some((1, 3)));
    assert_eq!(find(r"\bmay\b", true, "Maybe MAY."), Some((6, 9)));
    // \w is Unicode alphanumeric or underscore: a letter with an accent is a word character
    assert_eq!(find(r"\bx", false, "\u{e9}x x"), Some((3, 4)));
    assert_eq!(
        find(r"a$", false, "a\n"),
        Some((0, 1)),
        "$ matches before a final newline"
    );
    assert_eq!(find(r"a$", false, "a\nb"), None);
    assert_eq!(find(r"^\s*>", false, "  > q"), Some((0, 3)));
}

#[test]
fn alternation_priority_and_backtracking() {
    // the first alternative that lets the rest match wins, not the longest
    assert_eq!(find(r"(a|ab)(c|bcd)", false, "abcd"), Some((0, 4)));
    assert_eq!(find(r"(?:sep|sept)", false, "sept"), Some((0, 3)));
    assert_eq!(find(r"(?:sept|sep)", false, "sept"), Some((0, 4)));
    // a failing continuation backtracks into the next alternative
    assert_eq!(find(r"(?:sep|sept)\b", false, "sept"), Some((0, 4)));
    let re = Regex::new(
        r"([0-9]{1,2})/([0-9]{1,2})(?:/([0-9]{4}|[0-9]{2}))?(?![0-9/])",
        false,
    )
    .unwrap();
    let t = cs("3/4/20260");
    assert!(re.search(&t).is_none());
    let t = cs("3/4/2026");
    let m = re.search(&t).unwrap();
    assert_eq!(m.text(&t, 3).as_deref(), Some("2026"));
    // lazy and counted repeats
    assert_eq!(find(r"a{2,3}?", false, "aaaa"), Some((0, 2)));
    assert_eq!(find(r"a{2,}", false, "aaaa"), Some((0, 4)));
}

#[test]
fn ignore_case_is_ascii_only_for_the_four_guarded_code_points() {
    // D40: `re.I` is ASCII-only in the date module; U+017F, U+0130, U+0131 and U+212A fold with nothing
    assert_eq!(find("sep", true, "\u{17f}EP"), None, "LONG S is not an s");
    assert_eq!(find("fri", true, "FR\u{131}"), None, "dotless i is not an i");
    assert_eq!(find("fri", true, "FR\u{130}"), None, "dotted I is not an i");
    assert_eq!(
        find("[a-z]+", true, "\u{212a}elvin"),
        Some((1, 6)),
        "Kelvin sign is not a k"
    );
    assert_eq!(find("SEP", true, "sEp"), Some((0, 3)), "ASCII folds");
    assert_eq!(
        find("\u{17f}", true, "\u{17f}"),
        Some((0, 1)),
        "a guarded code point matches itself"
    );
    assert_eq!(find("q", true, "x"), None);
    // other equivalence classes of sre keep working
    assert_eq!(find("\u{b5}", true, "\u{3bc}"), Some((0, 1)));
    // an uncased pattern character matches exactly
    assert_eq!(find("1", true, "\u{0661}"), None);
}

#[test]
fn flexible_quote_search() {
    let t = cs("a  b\u{a0}\u{200b}c d");
    let w = word_chars("b c");
    assert_eq!(flex_search(&t, &w, 0, false), Some((3, 7)));
    assert_eq!(
        flex_search(&t, &word_chars("bc"), 0, false),
        None,
        "a run of whitespace is needed between words"
    );
    assert_eq!(
        flex_search(&cs("MAY 5"), &word_chars("may   5"), 0, true),
        Some((0, 5))
    );
    assert_eq!(flex_search(&cs("MAY 5"), &word_chars("may 5"), 0, false), None);
    assert_eq!(
        flex_search(&cs("abc"), &word_chars("   "), 0, false),
        Some((0, 0)),
        "an empty pattern matches at once"
    );
}

#[test]
fn full_dates_and_partials() {
    let found = full_dates(
        "Sent 2026-03-01, then 3/4/2026 and 13/2/2026 and Mar 5th, 1960",
        None,
    )
    .unwrap();
    let got: Vec<(usize, String)> = found.iter().map(|f| (f.start, f.date.to_string())).collect();
    // 3/4/2026 is ambiguous without an order; 1960 is outside 1970..2100
    assert_eq!(got, vec![(5, "2026-03-01".into()), (35, "2026-02-13".into())]);
    let p = parse_partial("by the 3rd of March", None).unwrap().unwrap();
    assert_eq!((p.month, p.day, p.year), (Some(3), Some(3), None));
    let p = parse_partial("Q3 2027", None).unwrap().unwrap();
    assert_eq!(p.period.as_ref().map(|x| x.label.as_str()), Some("q3"));
    assert_eq!(p.year, Some(2027));
    let p = parse_partial("3/4", None).unwrap().unwrap();
    assert!(p.assumed);
    assert_eq!(
        parse_partial("3/4", Some("CONFLICT"))
            .unwrap()
            .unwrap()
            .alts
            .len(),
        2
    );
    // the first ISO-looking match decides, even when it is not a calendar date
    assert!(parse_partial("2026-02-30 and March 5", None).unwrap().is_none());
    // a folded spelling is no month phrase any more (D40): nothing to resolve, no error
    assert!(parse_partial("beg\u{131}nning March", None).unwrap().is_none());
    assert_eq!(
        parse_partial("March", None).unwrap().map(|p| p.month),
        Some(Some(3))
    );
}

#[test]
fn order_hint_from_manifest_and_text() {
    assert_eq!(
        order_hint(&json!({"date_order": "dmy"}), &[]).unwrap(),
        Some("DMY")
    );
    assert_eq!(
        order_hint(&json!({}), &["15/3", "see 3/16"]).unwrap(),
        Some("CONFLICT")
    );
    assert_eq!(order_hint(&json!({}), &["15/3"]).unwrap(), Some("DMY"));
    assert_eq!(order_hint(&json!({"date_order": 0}), &[]).unwrap(), None);
    // D39: a non-string or unknown order is no order, the text decides; a non-mapping meta is no metadata
    assert_eq!(
        order_hint(&json!({"date_order": 5}), &["15/3"]).unwrap(),
        Some("DMY")
    );
    assert_eq!(order_hint(&json!({"date_order": ["MDY"]}), &[]).unwrap(), None);
    assert_eq!(order_hint(&json!({"date_order": " mdy"}), &[]).unwrap(), None);
    assert_eq!(order_hint(&json!(5), &[]).unwrap(), None);
}
