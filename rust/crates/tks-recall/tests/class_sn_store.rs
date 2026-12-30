//! Class-level regression test of SN-1 (critic3 C3-11, rust-port-common "CLASS-LEVEL REGRESSION TESTS"): recall's answer block (the
//! slot rows and the named entities' owner / date histories) is for what the question asks, not for a cue word inside a relative
//! clause that only qualifies a thing it names (`the services they own`, `the milestones that are due`) or in a subordinate clause
//! (`get updated when a runbook changes`). A REAL workspace
//! (`tks_sdk::Tks` through `Backed`); invented names, 2029-2031; mail, meeting, plan and ticket documents; 0 / 10 / 40 unrelated
//! documents that share the question's words.
#![allow(clippy::unwrap_used, clippy::panic, clippy::too_many_lines)] // class tests: a test fails by panicking

use serde_json::{Map, Value, json};
use std::sync::Arc;
use tks_recall::{Backed, recall};
use tks_sdk::{Api, CreateOptions, OpenOptions, Tks};
use tks_workspace::SettableClock;

fn workspace(dir: &std::path::Path) -> Tks {
    workspace_with(dir, false)
}

/// The workspace, with a second team (`Tamsin crew`) when `crew`.
fn workspace_with(dir: &std::path::Path, crew: bool) -> Tks {
    let mut seed = json!({
        "projects": {"halvard": {"type": "Project", "name": "Halvard cutover", "aliases": ["Halvard cutover", "Halvard"]}},
        "teams": {"larkspur": {"type": "Team", "name": "Larkspur squad", "aliases": ["Larkspur squad", "Larkspur"]}},
        "persons": {"ivo": {"type": "Person", "name": "Ivo Brandt", "aliases": ["Ivo Brandt", "Ivo"]}}});
    if crew {
        seed["teams"]["tamsin"] = json!({"type": "Team", "name": "Tamsin crew", "aliases": ["Tamsin crew"]});
    }
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_925_000_000))),
        require_keys: false,
        ..OpenOptions::default()
    };
    Tks::create(
        dir.join("ws"),
        &CreateOptions {
            seed: Some(seed),
            ..CreateOptions::default()
        },
        &opts,
    )
    .unwrap()
}

fn put(tks: &Tks, id: &str, date: &str, text: &str, facts: &[Value]) {
    tks.call(
        "poc.ingest_doc",
        &json!({"text": text, "source": format!("{id}.md"), "date": date, "doc_id": id}),
    )
    .unwrap();
    if !facts.is_empty() {
        tks.call(
            "poc.apply_response",
            &json!({"doc_id": id, "response": {"facts": facts}}),
        )
        .unwrap();
    }
}

fn fact(subject: &str, predicate: &str, object: &str, quote: &str, day: &str) -> Value {
    json!({"subject": subject, "predicate": predicate, "object": object, "qualifiers": {}, "quote": quote,
           "assertion_mode": "OBSERVATION", "time_resolution": "EXPLICIT_DATE", "valid_from": day, "supersedes": null})
}

/// Larkspur squad's ownership (three statements) and the Halvard cutover's target date (three), in a mail, meeting notes, a plan and a
/// ticket; then `growth` documents that share the questions' words (services, milestones, runbooks, design notes).
fn corpus(tks: &Tks, growth: usize) {
    let kinds = [
        "Subject: Weekly status\n\nHi all,\n\n",
        "Tamsin sync\nAttendees: Ivo Brandt\n\nDiscussion\n- ",
        "# Plan\n\n## Owners and dates\n\n",
        "Ticket HX-2041: cutover checklist\nStatus: open\n\n",
    ];
    for (i, (day, service, due)) in [
        ("2030-02-03", "Ferrow pipeline", "2030-06-01"),
        ("2030-04-07", "Quillon cache", "2030-07-15"),
        ("2030-06-02", "Marrow gateway", "2030-09-30"),
    ]
    .iter()
    .enumerate()
    {
        let own = format!("Larkspur squad owns the {service}.");
        let date = format!("The Halvard cutover target date is now {due}.");
        let text = format!("{}{own}\n{date}\n", kinds[i]);
        put(
            tks,
            &format!("s{i}"),
            day,
            &text,
            &[
                fact("Larkspur squad", "owns", service, &own, day),
                fact("Halvard cutover", "target_date", due, &date, day),
            ],
        );
    }
    let st = "The Halvard cutover status is on track.";
    put(
        tks,
        "u0",
        "2030-06-05",
        &format!("{}{st}\n", kinds[0]),
        &[fact("Halvard cutover", "status", "on track", st, "2030-06-05")],
    );
    put(
        tks,
        "t0",
        "2030-06-20",
        &format!(
            "{}Larkspur squad shared the design notes and the runbooks for the cutover milestones.\n",
            kinds[3]
        ),
        &[],
    );
    for g in 0..growth {
        let day = format!("2031-{:02}-{:02}", 1 + g % 9, 1 + g % 27);
        put(
            tks,
            &format!("g{g}"),
            &day,
            &format!("Notes {g}\n\nThe design notes for services and milestones item {g} were read again.\n"),
            &[],
        );
    }
}

/// The answer rows of a recall: `(kind, id)` of each.
fn answer(tks: &Tks, q: &str) -> Vec<String> {
    let mut m = Map::new();
    m.insert("question".into(), json!(q));
    let r = recall(&Backed(tks), &m).unwrap();
    r["answer"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| a["kind"].as_str().unwrap_or("").to_string())
        .collect()
}

/// `class_a_cue_in_a_dependent_clause_asks_no_slot`: nine questions whose only owner or date cue is in a dependent clause (a bare
/// pronoun relative, `that` / `which` / `who`, `when` / `if` after the question's own words; a ticket, a meeting, a plan, two parts) get
/// no answer block, nor the status slot a dropped date cue would fall back to (`keep its status history when a milestone slips`); their main-clause twins and four near misses keep it: a copular question's complement (`what is the date that
/// ...`), a clause after a verb (`did Ivo say they ...`), the cue before the clause, and `can you tell me when`. 0 / 10 / 40 unrelated
/// documents.
#[test]
fn class_a_cue_in_a_dependent_clause_asks_no_slot() {
    let none = [
        "What design notes did Larkspur squad share for the services they own?",
        "Which runbooks did Larkspur squad write for the caches that they own?",
        "What did Larkspur squad present in the meeting about the two gateways it owns, and who attended?",
        "Which checklist did Ivo Brandt attach to the Halvard cutover ticket which has a deadline?",
        "What tests did Ivo Brandt add to the Halvard cutover plan for the milestones we scheduled?",
        "What risks did Ivo Brandt raise in the mail about the Halvard cutover tasks that are due?",
        "How does the Halvard cutover checklist get updated when a runbook changes?",
        "What breaks in the Halvard cutover plan if a milestone slips?",
        "Does the Halvard cutover plan keep its status history when a milestone slips?",
    ];
    let some = [
        "What does Larkspur squad own now?",
        "Which services does Larkspur squad own, and what design notes did it share?",
        "When is the Halvard cutover due?",
        "What is the date that the Halvard cutover is due?",
        "What did Ivo Brandt say they set as the Halvard cutover target date?",
        "What is the current target date of the Halvard cutover the squad runs?",
        "Can you tell me when the Halvard cutover is due?",
    ];
    let mut bad = Vec::new();
    for growth in [0, 10, 40] {
        let tmp = tempfile::tempdir().unwrap();
        let tks = workspace(tmp.path());
        corpus(&tks, growth);
        for q in none {
            let a = answer(&tks, q);
            if !a.is_empty() {
                bad.push(format!("growth {growth}: {q:?} has an answer block {a:?}"));
            }
        }
        for q in some {
            let a = answer(&tks, q);
            if !a.iter().any(|k| k == "slot") {
                bad.push(format!("growth {growth}: {q:?} lost its slot row {a:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// `class_a_cue_that_only_qualifies_asks_no_slot` (SN-2): a cue word that only qualifies a thing the question names opens no answer
/// block: a pre-modifier after a determiner or a possessive (`Ivo Brandt's latest Halvard reminder`, `the latest Halvard cutover
/// checklist`, `customers' own budgets`, `Larkspur squad's own runbook`), a gerund after a preposition (`keep two jobs from running`,
/// `a ticket about running`, `notes about driving`), a time adverb of a `how does X work` question (`how does the checklist work now`).
/// Near misses keep their slot row: the cue before a cue noun or a stop word (`the latest on`), `who ... in charge of running`, `how is
/// X going now`, a plain owner and status question. Mail, meeting, plan, ticket documents; 0 / 10 / 40 unrelated documents.
#[test]
fn class_a_cue_that_only_qualifies_asks_no_slot() {
    let none = [
        "What does Ivo Brandt's latest Halvard cutover reminder ask us to do?",
        "What changed in the latest Halvard cutover checklist?",
        "How does Larkspur squad avoid eating into the customers' own design budgets?",
        "What did Larkspur squad's own runbook say about the Halvard cutover?",
        "How does Larkspur squad keep two jobs from running the same migration?",
        "What ticket did Larkspur squad file about running the Marrow gateway migration?",
        "Which design notes did Larkspur squad write about driving the Marrow gateway rollout?",
        "How does the Halvard cutover checklist work now for a new runbook?",
        "How do Larkspur squad meetings currently pick the next Halvard cutover runbook?",
    ];
    let some = [
        "What is the latest on the Halvard cutover?",
        "What is the Halvard cutover's latest status?",
        "How is the Halvard cutover going now?",
        "Who in Larkspur squad is in charge of running the Halvard cutover?",
        "What does Larkspur squad own now?",
        "What does Ivo Brandt's mail say Larkspur squad owns?",
        "When is the Halvard cutover due?",
    ];
    let mut bad = Vec::new();
    for growth in [0, 10, 40] {
        let tmp = tempfile::tempdir().unwrap();
        let tks = workspace(tmp.path());
        corpus(&tks, growth);
        for q in none {
            let a = answer(&tks, q);
            if !a.is_empty() {
                bad.push(format!("growth {growth}: {q:?} has an answer block {a:?}"));
            }
        }
        for q in some {
            let a = answer(&tks, q);
            if !a.iter().any(|k| k == "slot") {
                bad.push(format!("growth {growth}: {q:?} lost its slot row {a:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// `class_a_slot_noun_or_duty_phrase_keeps_its_slot` (SN2-OVERCUT, debt-pass11): SN-2 does not take the answer block from an
/// ordinary owner, date or status question. A cue noun that names the slot itself keeps it although a noun follows (`the owner team`,
/// `the target launch`, `the deadline extension`, `the Halvard cutover's owner team`), a cue keeps it before another cue in its noun
/// phrase (`the latest Halvard cutover status`, `the current deadline`), a gerund after a duty phrase keeps it (`in charge of running`,
/// `accountable for running`), with or without `who`. Each slot row gives the NEWEST value, which differs from the first row's
/// (Larkspur squad -> Tamsin crew, on track -> at risk, 2030-06-01 -> 2030-09-30). Near misses that still lose the block: `the latest
/// update of the ... ticket`, `keep the squad from running`. Mail, meeting, plan, ticket documents; 0 / 10 / 40 unrelated documents.
#[test]
fn class_a_slot_noun_or_duty_phrase_keeps_its_slot() {
    let keep = [
        (
            "What team is in charge of running the Halvard cutover?",
            "Tamsin crew",
        ),
        (
            "Which crew is accountable for running the Halvard cutover?",
            "Tamsin crew",
        ),
        ("What is the owner team for the Halvard cutover?", "Tamsin crew"),
        ("Who is the owner team for the Halvard cutover?", "Tamsin crew"),
        ("Who is the Halvard cutover's owner team?", "Tamsin crew"),
        ("What is the target launch for the Halvard cutover?", "2030-09-30"),
        (
            "What's the deadline extension for the Halvard cutover?",
            "2030-09-30",
        ),
        ("What is the Halvard cutover's current deadline?", "2030-09-30"),
        ("What is the latest Halvard cutover status?", "at risk"),
    ];
    let none = [
        "What changed in the latest update of the Halvard cutover checklist ticket?",
        "What keeps the Larkspur squad from running the Marrow gateway migration twice?",
    ];
    let mut bad = Vec::new();
    for growth in [0, 10, 40] {
        let tmp = tempfile::tempdir().unwrap();
        let tks = workspace_with(tmp.path(), true);
        corpus(&tks, growth);
        let first = "Larkspur squad owns the Halvard cutover.";
        put(
            &tks,
            "p1",
            "2030-05-04",
            &format!("# Plan\n\n## Owners and dates\n\n{first}\n"),
            &[fact(
                "Larkspur squad",
                "owns",
                "Halvard cutover",
                first,
                "2030-05-04",
            )],
        );
        let moved = "Tamsin crew owns the Halvard cutover from August on.";
        put(
            &tks,
            "m1",
            "2030-08-20",
            &format!("Tamsin sync\nAttendees: Ivo Brandt\n\nDiscussion\n- {moved}\n"),
            &[fact(
                "Tamsin crew",
                "owns",
                "Halvard cutover",
                moved,
                "2030-08-20",
            )],
        );
        let risk = "The Halvard cutover status is at risk.";
        put(
            &tks,
            "k1",
            "2030-08-11",
            &format!("Ticket HX-2042: cutover risk\nStatus: open\n\n{risk}\n"),
            &[fact("Halvard cutover", "status", "at risk", risk, "2030-08-11")],
        );
        for (q, newest) in keep {
            let rows = slot_rows(&tks, q);
            if rows.is_empty() {
                bad.push(format!("growth {growth}: {q:?} lost its answer block"));
            } else if !rows[0].contains(newest) {
                bad.push(format!(
                    "growth {growth}: {q:?} answer block does not lead with {newest:?}: {:?}",
                    rows[0]
                ));
            }
        }
        for q in none {
            let a = answer(&tks, q);
            if !a.is_empty() {
                bad.push(format!("growth {growth}: {q:?} has an answer block {a:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The rows of a recall's answer block (slot rows, owner / date histories), each as its JSON text.
fn slot_rows(tks: &Tks, q: &str) -> Vec<String> {
    let mut m = Map::new();
    m.insert("question".into(), json!(q));
    let r = recall(&Backed(tks), &m).unwrap();
    r["answer"]
        .as_array()
        .into_iter()
        .flatten()
        .map(Value::to_string)
        .collect()
}
