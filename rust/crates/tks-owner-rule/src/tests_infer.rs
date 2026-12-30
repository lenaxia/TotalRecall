//! The pure rules of the owner inference: wording, other owner, placeholders, the decision and the coverage. Expected values were
//! produced by the reference (`tks/owner_infer.py`, Python 3.9).

use crate::infer::{coverage, decide, first_person, other_owner, patterns_compile};
use crate::is_placeholder;
use serde_json::{Value, json};
use tks_chunker::correspondence::correspondence_blocks;

const DOC: &str = "Source: ticket\nId: 7\n\n--- ravi @ 2026-04-10T09:00:00Z (reply)\nI'll order a gauge today.\nPat to calibrate the stand.\nPlease send the quote.\n\n--- ines @ 2026-04-13T14:20:00Z (reply)\nWill clean the bench.\n";

fn decision(needle: &str, kind: &Value, owner: &Value) -> Value {
    let blocks = correspondence_blocks(DOC, &Value::Null);
    let b = DOC.find(needle).unwrap_or(0);
    let s = DOC[..b].chars().count();
    decide(
        Some((s, s + needle.chars().count())),
        needle,
        kind,
        owner,
        &blocks,
        None,
    )
}

#[test]
fn every_pattern_compiles() {
    assert!(patterns_compile());
}

#[test]
fn first_person_subject_forms_anywhere_bare_forms_at_a_clause_start() {
    assert_eq!(
        first_person("Let me check the terms").as_deref(),
        Some("Let me check")
    );
    assert_eq!(first_person("on it").as_deref(), Some("on it"));
    assert_eq!(
        first_person("and will follow up").as_deref(),
        Some("will follow up")
    );
    assert_eq!(first_person("Dana will follow up"), None);
    assert_eq!(first_person("I won't do it"), None);
    assert_eq!(first_person("I'll not do it"), None);
    assert_eq!(first_person("   "), None);
}

#[test]
fn other_owner_names_the_doer_unless_it_is_the_author() {
    assert_eq!(
        other_owner("@sam will ship it", None, None).as_deref(),
        Some("sam")
    );
    assert_eq!(other_owner("follow up with @sam", None, None), None);
    assert_eq!(other_owner("assigned to Quinn", Some("quinn"), None), None);
    assert_eq!(other_owner("Pat to ship it", Some("Pat Lee"), None), None);
    assert_eq!(
        other_owner("Pat to ship it", Some("Lee"), None).as_deref(),
        Some("Pat")
    );
    // a capitalised sentence opener before `will` reads as a name (pinned quirk)
    assert_eq!(
        other_owner("Deploy will take ten minutes", Some("Lee"), None).as_deref(),
        Some("Deploy")
    );
}

#[test]
fn placeholders_are_not_owners() {
    for s in [
        "TBD",
        "tbd.",
        "(n/a)",
        "To Be Assigned",
        "?",
        "---",
        "  unassigned ",
        "OPEN",
        "una\u{17f}\u{17f}igned",
    ] {
        assert!(is_placeholder(s), "{s:?}");
    }
    // the zero-width space is not white space for `\s`
    for s in ["Dana", "", "tbd tbd", "\u{200b}tbd", "to be"] {
        assert!(!is_placeholder(s), "{s:?}");
    }
}

#[test]
fn decide_reports_the_first_rule_that_says_no() {
    let action = json!("action");
    let none = Value::Null;
    let yes = decision("I'll order a gauge today.", &action, &none);
    assert_eq!(
        (
            yes["infer"].clone(),
            yes["author"].clone(),
            yes["wording"].clone()
        ),
        (json!(true), json!("ravi"), json!("I'll"))
    );
    assert_eq!(yes["block_date"], "2026-04-10");
    assert_eq!(
        decision("Will clean the bench.", &action, &none)["author"],
        "ines"
    );
    assert_eq!(
        decision("Pat to calibrate the stand.", &action, &none)["reason"],
        "no_wording"
    );
    assert_eq!(
        decision("I'll order a gauge today.", &json!("decision"), &none)["reason"],
        "kind"
    );
    assert_eq!(
        decision("I'll order a gauge today.", &action, &json!("Dana"))["reason"],
        "owner_present"
    );
    assert_eq!(
        decision("I'll order a gauge today.", &action, &json!("  "))["infer"],
        true
    );
    let blocks = correspondence_blocks(DOC, &Value::Null);
    assert_eq!(
        decide(None, "x", &action, &none, &blocks, None)["reason"],
        "no_span"
    );
    assert_eq!(
        decide(Some((900, 910)), "x", &action, &none, &blocks, None)["reason"],
        "no_block"
    );
}

#[test]
fn coverage_counts_action_records_only() {
    let records = [
        json!({"kind": "action", "owner": "Dana"}),
        json!({"kind": "action", "owner": null}),
        json!({"kind": "action", "owner": "n/a"}),
        json!({"kind": "action", "owner": "Pat", "owner_inferred_author": true}),
        json!({"kind": "decision", "owner": null}),
        json!(5),
    ];
    assert_eq!(
        coverage(&records),
        json!({"action_records": 4, "explicit": 1, "inferred_author": 1, "tbd": 1, "absent": 1})
    );
}
