//! Class-level regression tests of XT-1 and XT-2 (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; blind audit #5 N4-09's class).
//!
//! XT-1: a question that writes part of a hyphenated name (`the resource-change failure` for a step named
//! `beta-qa-east-1-svc-resource-change`) is matched by the rows that write the whole name: the question's hyphenated word is held by
//! a run of whole parts of a row's hyphenated word. Not by the parts written apart, not by a part that only starts the same.
//!
//! XT-2: `who's handling X` asks for an owner as `who owns X` does; `handling` in a question that asks no `who` (`how did we decide on
//! handling X`) does not. Invented names, years 2029-2031.
#![allow(clippy::unwrap_used, clippy::panic, clippy::format_push_string)] // a test fails by panicking
use super::class_xc::{Store, ask, page_rows};
use super::*;

fn stems(t: &str) -> HashSet<String> {
    toks(t).iter().map(|w| stem(w)).collect()
}

/// The six names: (the step or job, the part a question writes).
const NAMES: [(&str, &str); 6] = [
    ("beta-qa-east-1-orbit-resource-change", "resource-change"),
    ("gamma-qb-west-2-quill-replay-sync", "replay-sync"),
    ("prod-qc-south-1-sorrel-ingest-fanout", "sorrel-ingest"),
    ("alpha-larch-export-canary", "export-canary"),
    ("qpx-canary-pool-7-drain", "canary-pool"),
    ("marrow-nightly-dedupe-v2", "nightly-dedupe"),
];

/// `class_a_hyphenated_name_is_matched_by_its_words` (the read rule): each question part is held by the whole name; near misses:
/// the parts written apart, a part that only starts the same, the name with the parts in another order.
#[test]
fn class_a_hyphenated_name_is_matched_by_its_words() {
    let mut bad = Vec::new();
    for (name, part) in NAMES {
        let term = stem(part);
        if !holds(&stems(&format!("The {name} step failed.")), &term) {
            bad.push(format!("{part:?} not held by {name:?}"));
        }
        let (a, b) = part.split_once('-').unwrap();
        for miss in [
            format!("the {a} and the {b} steps"),
            format!("{a}x-{b}y-job"),
            format!("{b}-{a}-job"),
        ] {
            if holds(&stems(&miss), &term) {
                bad.push(format!("{part:?} held by near miss {miss:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// `class_a_question_naming_part_of_a_step_finds_its_rows`: a question that writes part of a hyphenated step name ranks the step's
/// row (who was asked to look at it) first, though `failure` crowds 0 / 40 other rows written before it; a row that writes the parts
/// apart is no match for the name and never ranks first.
#[test]
fn class_a_question_naming_part_of_a_step_finds_its_rows() {
    let mut bad = Vec::new();
    for (v, (name, part)) in NAMES.iter().enumerate() {
        for filler in [0usize, 40] {
            let year = 2029 + (v % 3);
            let day = |d: u32| format!("{year}-03-{d:02}");
            let mut st = Store::default();
            // the crowd first: on a tie of what the rows say, the store's order decides
            for g in 0..filler {
                st.add(
                    &format!("xt{v}-g{g}"),
                    &format!("C{g:02}XTG{v}Q"),
                    &day(9),
                    "#noise",
                    &[("Lind, Maren <malin@example.com>", "note")],
                    &[&format!(
                        "A failure in batch {g} of the weekly report was retried."
                    )],
                );
            }
            let ask_row =
                format!("Vera Quill is asked to look at the {name} failure caused by a recent commit.");
            st.add(
                &format!("xt{v}-a"),
                &format!("C{v}XTQQQ"),
                &day(4),
                "#orbit-devs",
                &[(
                    "Holm, Ilse <ilsho@example.com>",
                    &format!("{name} failed, @Vera Quill can you take a look"),
                )],
                &[
                    &ask_row,
                    &format!("The {name} step failed with an invalid parameter error."),
                ],
            );
            let (a, b) = part.split_once('-').unwrap();
            let apart = format!("The {a} work and the {b} review had a failure last month.");
            st.add(
                &format!("xt{v}-apart"),
                &format!("C{v}XTRQQ"),
                &day(5),
                "#orbit-devs",
                &[("Pell, Quentin <quenp@example.com>", "old note")],
                &[&apart],
            );
            let rows = page_rows(&ask(
                &st,
                &format!("Who's handling the {part} failure?"),
                &day(28),
            ));
            let top: Vec<&String> = rows.iter().map(|(t, _)| t).take(4).collect();
            if top.first() != Some(&&ask_row) {
                bad.push(format!(
                    "v{v} g{filler}: {ask_row:?} is not the first row: {top:?}"
                ));
            }
            if rows.first().is_some_and(|(t, _)| *t == apart) {
                bad.push(format!("v{v} g{filler}: the near miss {apart:?} ranks first"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// `class_who_is_handling_asks_for_an_owner`: six wordings of `who handles X` ask for an owner; near misses that write `handle` with
/// no `who` do not.
#[test]
fn class_who_is_handling_asks_for_an_owner() {
    for q in [
        "Who's handling the orbit resource-change failure?",
        "Who is handling the quill replay backlog now?",
        "who handles the sorrel ingest pages",
        "Who will handle the larch export canary?",
        "Who has been handling the marrow dedupe tickets?",
        "Who's going to handle the fjord digest rollout in 2030?",
    ] {
        assert!(intent_of(q).owner, "{q:?} asks for an owner");
    }
    for q in [
        "How did we decide on handling the orbit retries?",
        "What's the plan for handling the quill backlog?",
        "Why was the sorrel ingest handled this way?",
        "What changed in the error handling of the larch export?",
    ] {
        assert!(!intent_of(q).owner, "{q:?} asks for no owner");
    }
}
