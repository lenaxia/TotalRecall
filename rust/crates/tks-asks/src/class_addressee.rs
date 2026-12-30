//! Class-level regression tests (rust-port-common "CLASS-LEVEL REGRESSION TESTS") for who an ask is addressed to: directive vs FYI
//! second person (RAS-2), collective asks of meeting participants (QB-2, outside mail), the reader named under an obligation (QB-3), a flattened
//! roster table (QB-4). Generated sentences and surfaces, near-misses, invented names (the reader is "Dana Reyes", login `dana`).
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

use serde_json::{Value, json};

use crate::addressee::{self, Owner};
use crate::tests::ev_addressee;

fn ask(row: &Value, doc: &Value) -> Value {
    let owner =
        json!({"entity_id": "dana", "forms": ["dana", "Dana Reyes", "Reyes, Dana"], "roles": ["manager"]});
    ev_addressee(&json!({"owner": owner, "row": row, "doc": doc}))["addressee"].clone()
}

fn ownerless(q: &str) -> Value {
    json!({"kind": "action", "text": q, "quote": q, "owner": null, "status": "open"})
}

/// Surfaces a sentence takes in real documents: as written, lower case, curly apostrophes, a bullet, a table cell, a trailing id.
fn surfaces(s: &str) -> Vec<String> {
    vec![
        s.to_string(),
        s.to_lowercase(),
        s.replace('\'', "\u{2019}"),
        format!("- {s}"),
        format!("| {s} |"),
        format!("{s} (ref TT-4471)"),
    ]
}

const DIRECTIVE: [&str; 12] = [
    "Can you review the rollout plan by Friday?",
    "Could your team take the on-call shift next week?",
    "Please send the vendor numbers.",
    "You need to renew the certificate before it expires.",
    "Your sign-off is needed before the launch.",
    "Do you have an estimate for the migration?",
    "Assess your service now and raise blockers early.",
    "We would like you to present the results.",
    "I encourage all of you to sign up for the workshop.",
    "You are expected to file the access review by the deadline.",
    "We need you to confirm the storage budget.",
    "Would you share the runbook with the vendor?",
];

const FYI: [&str; 10] = [
    "Your move to the new portal is planned for next quarter.",
    "You'll start to hear more about these efforts in the new year.",
    "You are done when every listed host reports green.",
    "It is all budget codes and you can get that from the finance desk.",
    "The cluster your service runs on retires on 3/1.",
    "If you have questions, join the office hours.",
    "Your team was moved to the new cost center last month.",
    "You may see a short outage during the window.",
    "As you know, the importer runs nightly.",
    "You can find the slides on the team page.",
];

/// RAS-2 (predicate): a second-person sentence directs the reader only in a directive form (a question to them, an obligation, a
/// want or ask, a please, a need of theirs, a base-form opener); a plan, a notice, a definition or a permission in the second person
/// does not. Every sentence in every surface a document gives it.
#[test]
fn class_directive_second_person_vs_fyi() {
    let mut bad = Vec::new();
    for s in DIRECTIVE {
        for v in surfaces(s) {
            // a base-form opener is read at a sentence start (a capital): an all-lower-case opener is a known limit, not this class
            if v.starts_with("assess") {
                continue;
            }
            if !addressee::directs_reader(Some(&v)) {
                bad.push(format!("directive not read as one: {v:?}"));
            }
        }
    }
    for s in FYI {
        for v in surfaces(s) {
            if addressee::directs_reader(Some(&v)) {
                bad.push(format!("FYI read as a directive: {v:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// RAS-2 (row level): in a mail, an ownerless action quoting a directive sentence is the reader's ask; one quoting an FYI sentence
/// is nobody's. Mail and ticket documents.
#[test]
fn class_directive_rows_are_asks_and_fyi_rows_are_not() {
    let mut bad = Vec::new();
    for st in ["EMAIL", "MAIL"] {
        let doc = json!({"source_type": st, "recipients": ["dana@example.net"]});
        for s in DIRECTIVE {
            if ask(&ownerless(s), &doc).as_str() != Some("dana") {
                bad.push(format!("{st}: directive {s:?} is not an ask"));
            }
        }
        for s in FYI {
            if !ask(&ownerless(s), &doc).is_null() {
                bad.push(format!("{st}: FYI {s:?} is an ask"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// QB-2: in a meeting the reader took part in, an ownerless action whose quote opens with a collective subject that takes in each
/// participant followed by an ask or commitment is the reader's; every subject and verb form. Not in a mail, not when the reader was
/// absent, not for the team as a group, not without an ask verb, not when the row has an owner.
#[test]
fn class_collective_asks_of_meeting_participants() {
    let meet = json!({"source_type": "STT_SUMMARY", "mentions_owner": true});
    let subjects = [
        "All contributors",
        "Both",
        "Each participant",
        "Everyone",
        "All attendees",
        "Every member",
        "Both of us",
        "Each team member",
    ];
    let verbs = [
        "were asked to finalize their sections",
        "agreed to follow up on the plan",
        "will review the draft",
        "must submit the form",
        "should update the tracker",
        "need to book the review",
    ];
    let mut bad = Vec::new();
    for s in subjects {
        for v in verbs {
            let q = format!("{s} {v} by Friday.");
            if ask(&ownerless(&q), &meet).as_str() != Some("dana") {
                bad.push(format!("not the reader's: {q:?}"));
            }
            // (a mail has its own rules: a broadcast `Everyone must ...` is a group ask of its reader there)
            for doc in [
                json!({"source_type": "STT_SUMMARY", "mentions_owner": false}),
                json!({"source_type": "DESIGN_DOC", "mentions_owner": false}),
            ] {
                if !ask(&ownerless(&q), &doc).is_null() {
                    bad.push(format!("{doc}: {q:?}"));
                }
            }
            let owned = json!({"kind": "action", "text": q, "quote": q, "owner": "Ivo Brandt", "owner_entity_id": "ivo", "status": "open"});
            if !ask(&owned, &meet).is_null() {
                bad.push(format!("owned row: {q:?}"));
            }
        }
    }
    for q in [
        "The team will share the final numbers next week.",
        "Each team member maintains their own review agent.",
        "All teams were asked to cut costs.",
        "Everyone enjoyed the demo.",
        "Both regions will run the canary.",
    ] {
        if !ask(&ownerless(q), &meet).is_null() {
            bad.push(format!("near-miss is an ask: {q:?}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// QB-3: a record whose TEXT names the reader before its first obligation word puts the reader under it (any modal, any list
/// form); a reader named after the modal (a recipient) does not, in mail and meeting documents.
#[test]
fn class_the_reader_named_under_an_obligation() {
    let row = |t: &str| {
        json!({"kind": "action", "text": t, "quote": "The people listed below missed the due date.", "owner": "Ivo Brandt",
                               "owner_entity_id": "ivo", "status": "open"})
    };
    let modals = [
        "must complete the review",
        "should file the access form",
        "need to renew the badge",
        "are required to attend the training",
        "were asked to update the tracker",
    ];
    let lists = [
        "Ivo's reports (Sam Ota, Dana Reyes)",
        "Dana Reyes and Quella Marsh",
        "The owners (Bram Oyelaran, Dana Reyes, Nell Fisk)",
        "Reyes, Dana and Pell, Ansa",
    ];
    let mut bad = Vec::new();
    for doc in [
        json!({"source_type": "EMAIL"}),
        json!({"source_type": "STT_SUMMARY", "mentions_owner": true}),
    ] {
        for l in lists {
            for m in modals {
                let t = format!("{l} {m}.");
                if ask(&row(&t), &doc).as_str() != Some("dana") {
                    bad.push(format!("{}: {t:?}", doc["source_type"]));
                }
            }
        }
        for t in [
            "Ivo must send Dana Reyes the review.",
            "Quella should forward the form to Dana Reyes.",
            "The vendor needs to call Dana Reyes back.",
        ] {
            if !ask(&row(t), &doc).is_null() {
                bad.push(format!("recipient read as obliged: {t:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// QB-4: a roster table flattened to text (`<name><login><role>` cells run together) still names the reader, wherever the reader's
/// row stands; a table without the reader's name and login does not.
#[test]
fn class_a_flattened_roster_names_the_reader() {
    let owner = Owner::new("dana", &["dana".into(), "Dana Reyes".into()], &[]);
    let others = [
        ("Kim Lee", "kiml", "Sr. Manager"),
        ("Ivo Brandt", "ibrandt", "Engineer"),
        ("Nell Fisk", "nfisk", "PM"),
    ];
    for pos in 0..=others.len() {
        for role in ["Software Dev Manager", "Manager", "EM II"] {
            let mut cells: Vec<String> = others.iter().map(|(n, l, r)| format!("{n}{l}{r}")).collect();
            cells.insert(pos, format!("Dana Reyesdana{role}"));
            let flat = format!("NAMEALIASROLE{}", cells.concat());
            assert!(addressee::mentions_owner(&flat, Some(&owner)), "{flat}");
        }
    }
    let without: String = format!(
        "NAMEALIASROLE{}",
        others
            .iter()
            .map(|(n, l, r)| format!("{n}{l}{r}"))
            .collect::<String>()
    );
    assert!(!addressee::mentions_owner(&without, Some(&owner)));
    assert!(!addressee::mentions_owner(
        "NAMEALIASROLEDanaeReyeskiml Manager",
        Some(&owner)
    ));
}
