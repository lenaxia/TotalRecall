//! SG-5 (sg-fix): class `class_sg5_review_offers_only_names_in_three_docs_or_likely_variants`. A review focused on `min_docs` offers
//! an entity item only when one of its names is an open clarification named in `min_docs` or more documents or suggested as a likely
//! variant; every other entity item stops blocking (dormant `few_documents`), a commitment item is kept, an item already dormant keeps
//! its reason, and `min_docs` 1 changes nothing. The counts are of rows: the focus rows and all open rows. Six name shapes (an
//! identifier, a phrase, an acronym, a two-word service, a person-like name, a hyphenated name), the name written with another case or
//! spacing in the group than in its row, a group whose second member is the focused one; near-misses: 2 documents, a
//! `possible_variant`, a row with no count; corpus growth: 0 / 30 unrelated single-document rows. Invented names, years 2029-2031.
#![allow(clippy::unwrap_used, clippy::panic, clippy::too_many_lines)] // class tests: a test fails by panicking

use crate::bound::{FEW_DOCS, Item, REFERENCE, focus_items, focus_keys};
use serde_json::{Value, json};
use tks_store::Row;

/// (row surface, the group's spelling of it, `doc_count`, band, focused)
const CASES: [(&str, &str, Option<i64>, &str, bool); 9] = [
    ("QuillfenWriter", "quillfenwriter", Some(3), "new_concept", true),
    (
        "the tarn ledger sweep",
        "The  Tarn Ledger Sweep",
        Some(7),
        "possible_variant",
        true,
    ),
    ("QFXR", "QFXR", Some(1), "likely_variant", true),
    ("Heron Planner", "Heron Planner", Some(2), "likely_variant", true),
    ("Varga Brisk", "Varga Brisk", Some(4), "new_concept", true),
    ("brine-gate", "Brine-Gate", Some(2), "new_concept", false),
    ("Osric Vell", "Osric Vell", Some(1), "possible_variant", false),
    ("Talmor Index", "Talmor Index", None, "new_concept", false),
    ("ZK-2031", "zk-2031", Some(2), "possible_variant", false),
];

fn row(surface: &str, docs: Option<i64>, band: &str) -> Row {
    let mut r = Row::new();
    r.insert("surface".into(), json!(surface));
    r.insert("doc_count".into(), docs.map_or(Value::Null, |n| json!(n)));
    r.insert("suggestion_band".into(), json!(band));
    r.insert("status".into(), json!("open"));
    r
}

fn item(kind: &'static str, group: Option<usize>, dormant: Option<&'static str>) -> Item {
    Item {
        key: format!("{kind}-{group:?}"),
        kind,
        group,
        correction: None,
        members: Vec::new(),
        blocks: vec![("asks".to_string(), "rec-1".to_string())],
        effect: json!({}),
        payoff: 1.0,
        newest: "2030-05-01".into(),
        order: 0,
        settled: false,
        dormant: dormant.is_some(),
        dormant_reason: dormant,
        tier: 0,
        expired: false,
    }
}

#[test]
fn class_sg5_review_offers_only_names_in_three_docs_or_likely_variants() {
    for growth in [0usize, 30] {
        let mut rows: Vec<Row> = CASES.iter().map(|(s, _, n, b, _)| row(s, *n, b)).collect();
        for f in 0..growth {
            rows.push(row(
                &format!("Pelloran Unit {f} {}", 2029 + f % 3),
                Some(1),
                "new_concept",
            ));
        }
        rows.rotate_left(growth % 7);
        let (keys, n) = focus_keys(&rows, 3);
        assert_eq!(n, CASES.iter().filter(|c| c.4).count(), "growth {growth}");
        // one group per case (spelled as the group spells it); group 9 = an unfocused name with a focused second member
        let mut groups: Vec<Vec<String>> = CASES.iter().map(|c| vec![c.1.to_string()]).collect();
        groups.push(vec!["Osric Vell".into(), "QUILLFENWRITER".into()]);
        let mut items: Vec<Item> = (0..groups.len()).map(|g| item("entity", Some(g), None)).collect();
        items.push(item("commitment", None, None));
        items.push(item("entity", Some(5), Some(REFERENCE)));
        let members = |g: usize| groups[g].clone();
        let mut unfocused = items.clone();
        focus_items(&mut items, &members, &keys);
        for (g, c) in CASES.iter().enumerate() {
            assert_eq!(!items[g].dormant, c.4, "growth {growth} `{}`", c.0);
            assert_eq!(
                items[g].dormant_reason,
                (!c.4).then_some(FEW_DOCS),
                "growth {growth} `{}`",
                c.0
            );
        }
        assert!(!items[9].dormant, "a focused second member keeps the group");
        assert!(!items[10].dormant, "a commitment item is kept");
        assert_eq!(
            items[11].dormant_reason,
            Some(REFERENCE),
            "an item already dormant keeps its reason"
        );
        // min_docs 1: every row is in the focus, nothing changes
        let (all, n1) = focus_keys(&rows, 1);
        assert_eq!(
            n1,
            rows.iter()
                .filter(|r| r.get("doc_count").is_some_and(|v| !v.is_null())
                    || r["suggestion_band"] == "likely_variant")
                .count()
        );
        focus_items(&mut unfocused, &members, &all);
        assert!(
            unfocused
                .iter()
                .take(10)
                .all(|x| !x.dormant || x.group == Some(7)),
            "min_docs 1"
        );
    }
}
