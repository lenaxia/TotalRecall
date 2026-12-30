//! owner3: surface match keys (D63) and the writer of a sentence (D62). Expected values were produced by the reference
//! (`tks/surface_match.py`, `tks/stated_by.py`, Python 3.9).

use crate::stated::{Counts, apply_fixes, decide, record_readable};
use crate::surface::{composite_parts, same_surface, surface_key, tokens, tokens_value};
use serde_json::{Value, json};
use tks_chunker::correspondence::correspondence_blocks;

fn toks(s: &str) -> Vec<String> {
    tokens(s)
}

fn v(xs: &[&str]) -> Vec<String> {
    xs.iter().map(ToString::to_string).collect()
}

#[test]
fn tokens_fold_case_accents_and_punctuation() {
    assert_eq!(toks("Jos\u{e9} O'Brien"), v(&["jose", "obrien"]));
    assert_eq!(toks("@Odile"), v(&["odile"]));
    assert_eq!(toks("Boyd,"), v(&["boyd"]));
    assert_eq!(toks(", Boyd"), v(&["boyd"]));
    assert_eq!(toks("  "), Vec::<String>::new());
    assert_eq!(tokens_value(&json!(5)), Vec::<String>::new());
    assert_eq!(tokens_value(&Value::Null), Vec::<String>::new());
}

#[test]
fn last_first_is_read_as_first_last_only_with_exactly_one_comma() {
    assert_eq!(toks("Smith, Jane"), v(&["jane", "smith"]));
    assert_eq!(toks("a, b, c"), v(&["a", "b", "c"]));
}

#[test]
fn team_words_and_the_are_ignored_at_the_edges_but_never_leave_only_digits() {
    assert_eq!(toks("Glaze team"), v(&["glaze"]));
    assert_eq!(toks("The Glaze Group"), v(&["glaze"]));
    assert_eq!(toks("team Glaze org"), v(&["glaze"]));
    assert_eq!(toks("12 team"), v(&["12", "team"]));
    assert_eq!(toks("team"), v(&["team"]));
}

#[test]
fn surface_key_sorts_two_or_more_tokens() {
    assert_eq!(surface_key("Smith, Jane"), "jane smith");
    assert_eq!(surface_key("Jane Smith"), "jane smith");
    assert_eq!(surface_key("Odile"), "odile");
    assert_eq!(surface_key(""), "");
}

#[test]
fn same_surface_follows_the_reference_rules() {
    assert!(same_surface("Smith, Jane", "Jane Smith"));
    assert!(same_surface("J Smith", "Jane Smith"));
    assert!(same_surface("Jane Q Smith", "Smith, Jane"));
    assert!(same_surface("Foo team", "Foo"));
    assert!(!same_surface("Jane Q Smith", "Jane R Smith"));
    assert!(!same_surface("Data Sync", "Data Sync Engine"));
    assert!(!same_surface("Jane", "Jane Smith"));
    assert!(!same_surface("", "Jane Smith"));
}

#[test]
fn composite_parts_lists_several_owners_and_never_splits_one_name() {
    let parts = |s: &str| composite_parts(s, None);
    assert_eq!(parts("Odile and Marek"), Some(v(&["Odile", "Marek"])));
    assert_eq!(parts("odile / marek"), Some(v(&["odile", "marek"])));
    assert_eq!(parts("A, B, and C"), Some(v(&["A", "B", "C"])));
    assert_eq!(
        parts("Marek, Tamsin, Odile"),
        Some(v(&["Marek", "Tamsin", "Odile"]))
    );
    assert_eq!(parts("Smith, Jane"), None, "Last, First is one name");
    assert_eq!(parts("Research and Development team"), None);
    assert_eq!(parts("Odile"), None);
    assert_eq!(parts(""), None);
    let known = |x: &str| x.to_lowercase() == "odile and marek";
    assert_eq!(composite_parts("Odile and Marek", Some(&known)), None);
}

const DOC: &str = "Source: ticket\nId: 31\nSubject: Kiln shelf cracked\nFrom: odile\nDate: 2026-05-04\n\nThe third shelf cracked during the glaze firing.\n\n--- odile @ 2026-05-04T09:00:00Z (reply)\nI'll order two new shelves today.\n\n--- marek @ 2026-05-06T14:20:00Z (reply)\nWe decided to fire at cone 5.\n\nOn Mon, May 4, 2026, Tamsin Boyd wrote:\n> Please confirm the date.\n";

fn span_of(needle: &str) -> Option<(usize, usize)> {
    let b = DOC.find(needle)?;
    let s = DOC[..b].chars().count();
    Some((s, s + needle.chars().count()))
}

#[test]
fn decide_gives_the_header_author_and_date_or_the_first_refusal() {
    let blocks = correspondence_blocks(DOC, &Value::Null);
    let d = decide(span_of("I'll order two new shelves today."), &blocks);
    assert_eq!(
        (d["set"].clone(), d["stated_by"].clone(), d["stated_at"].clone()),
        (json!(true), json!("odile"), json!("2026-05-04"))
    );
    assert_eq!(d["reason"], "stated");
    let d = decide(span_of("We decided to fire at cone 5."), &blocks);
    assert_eq!(
        (d["stated_by"].clone(), d["stated_at"].clone()),
        (json!("marek"), json!("2026-05-06"))
    );
    // stated_by v2 (CF-2): a quoted older message with its own header is written by that header's author
    let d = decide(span_of("Please confirm the date."), &blocks);
    assert_eq!(
        (
            d["reason"].clone(),
            d["stated_by"].clone(),
            d["stated_at"].clone(),
            d["style"].clone()
        ),
        (
            json!("stated"),
            json!("Tamsin Boyd"),
            json!("2026-05-04"),
            json!("wrote")
        )
    );
    assert_eq!(decide(None, &blocks)["reason"], "no_span");
    assert_eq!(decide(Some((9000, 9010)), &blocks)["reason"], "no_block");
}

fn rec(text: &str) -> Value {
    json!({"kind": "action", "text": text, "quote": "I'll order two new shelves today."})
}

#[test]
fn apply_fixes_sets_both_fields_and_merges_the_basis_into_the_provenance() {
    let mut recs = vec![rec("order shelves"), json!(5)];
    let key = crate::fix_key(&recs[0]).unwrap();
    let fixes = vec![
        json!({"key": key, "kind": "stated_by", "stated_by": "odile", "stated_at": "2026-05-04", "basis": {"stated_by_header": "--- odile"}}),
        json!("junk"),
        json!({"key": key, "kind": "stated_by", "stated_by": " ", "stated_at": "2026-05-04"}),
        json!({"key": "nosuchkey", "kind": "stated_by", "stated_by": "x", "stated_at": "2026-05-04"}),
    ];
    let c = apply_fixes(&mut recs, &fixes).unwrap();
    assert_eq!(
        c,
        Counts {
            stated: 1,
            unmatched: 3
        }
    );
    assert_eq!(recs[0]["stated_by"], "odile");
    assert_eq!(recs[0]["stated_at"], "2026-05-04");
    assert_eq!(recs[0]["provenance"], json!({"stated_by_header": "--- odile"}));
    assert!(recs[0].get("owner").is_none(), "owner is never touched");
    // no fixes: nothing happens, even to a record that cannot be read
    assert_eq!(apply_fixes(&mut recs, &[]).unwrap(), Counts::default());
}

#[test]
fn apply_fixes_skips_a_record_whose_provenance_is_not_a_mapping() {
    let mut r = rec("order shelves");
    r["provenance"] = json!("text");
    let key = crate::fix_key(&r).unwrap();
    let fix = json!({"key": key, "kind": "stated_by", "stated_by": "odile", "stated_at": "2026-05-04", "basis": {"a": 1}});
    // pocfix6 row 43: such a record is unreadable (`shapes.problem`), so nothing is matched and nothing fails
    let mut recs = [r];
    let c = apply_fixes(&mut recs, &[fix]).unwrap();
    assert_eq!((c.stated, c.unmatched), (0, 1));
    assert_eq!(recs[0]["provenance"], json!("text"));
}

#[test]
fn record_readable_is_the_shape_check_of_a_record() {
    assert!(record_readable(&rec("x")));
    assert!(!record_readable(&json!({"kind": 5})));
    assert!(!record_readable(&json!({"sources": [1]})));
    assert!(!record_readable(&json!("x")));
}
