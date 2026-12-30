//! Class-level regression test (rust-port-common "CLASS-LEVEL REGRESSION TESTS") for AG-2: the recall page's near-duplicate filter
//! dropped a newer statement of ANOTHER value of the same fact (blocked -> done, one date -> another) when its sentence shared most
//! words with the older one, so the newest document on the topic was missing from the page (found by `class_answer_reads_newest_doc`,
//! thread 477's "stated absence when a later document says otherwise" misses). A row that states another value is kept; a row that
//! repeats the same value in nearly the same words (a quoted reply, a restatement) is still dropped. Invented names, 2029-2031.
#![allow(
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::needless_pass_by_value,
    clippy::similar_names
)] // class tests: a test fails by panicking; tables and generated text

use serde_json::{Map, Value, json};
use std::sync::Arc;
use tks_recall::{Backed, recall};
use tks_sdk::{Api, CreateOptions, OpenOptions, Tks};
use tks_workspace::SettableClock;

fn workspace(dir: &std::path::Path) -> Tks {
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_930_000_000))),
        require_keys: false,
        ..OpenOptions::default()
    };
    Tks::create(
        dir.join("ws"),
        &CreateOptions {
            seed: Some(json!({"persons": {"ivo": {"type": "Person", "name": "Ivo Brandt", "aliases": ["Ivo Brandt", "Ivo"]}}})),
            ..CreateOptions::default()
        },
        &opts,
    )
    .unwrap()
}

/// A document whose last line is the quote of one fact.
fn put(tks: &Tks, id: &str, date: &str, text: &str, subject: &str, predicate: &str, object: &str) {
    tks.call(
        "poc.ingest_doc",
        &json!({"text": text, "source": format!("{id}.md"), "date": date, "doc_id": id}),
    )
    .unwrap();
    let quote = text
        .trim_end()
        .lines()
        .last()
        .unwrap()
        .trim_start_matches("- ")
        .trim();
    let fact = json!({"subject": subject, "predicate": predicate, "object": object, "qualifiers": {}, "quote": quote,
                      "assertion_mode": "OBSERVATION", "time_resolution": "EXPLICIT_DATE", "valid_from": date, "supersedes": null});
    tks.call(
        "poc.apply_response",
        &json!({"doc_id": id, "response": {"facts": [fact]}}),
    )
    .unwrap();
}

fn req(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

/// The doc ids of every row on the page: the slot answers and their history values, and every group that shows a row.
fn row_docs(page: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in page["answer"].as_array().into_iter().flatten() {
        out.extend(a["doc_id"].as_str().map(str::to_string));
        for h in a["history"].as_array().into_iter().flatten() {
            out.extend(h["doc_id"].as_str().map(str::to_string));
        }
    }
    out.extend(
        page["groups"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|g| g["rows"].as_array().is_some_and(|r| !r.is_empty()))
            .filter_map(|g| g["doc_id"].as_str().map(str::to_string)),
    );
    out.sort();
    out.dedup();
    out
}

/// (name, subject, predicate, question, first (date, text, value), follow-up (date, text, value)); each pair of sentences shares at
/// least 85% of the shorter one's content words.
type Case = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    (&'static str, String, &'static str),
    (&'static str, String, &'static str),
);

fn cases() -> Vec<Case> {
    let line = |s: &str, v: &str| {
        format!("Ivo Brandt says the {s} for the north region is {v} this week per the vendor tracker")
    };
    vec![
        (
            "mail, blocked -> done",
            "Halvard cutover",
            "status",
            "What is the status of the Halvard cutover for the north region?",
            ("2030-03-02", format!("Subject: Halvard cutover\n\n{}\n", line("Halvard cutover", "blocked")), "blocked"),
            ("2030-03-20", format!("Subject: Re: Halvard cutover\n\n{}\n", line("Halvard cutover", "done")), "done"),
        ),
        (
            "chat, paused -> ga",
            "Marlow ingest",
            "status",
            "Is the Marlow ingest still paused in the north region?",
            ("2029-11-03", format!("DM with Ivo Brandt\n\n{}\n", line("Marlow ingest", "paused")), "paused"),
            ("2029-11-28", format!("DM with Ivo Brandt\n\n{}\n", line("Marlow ingest", "ga")), "ga"),
        ),
        (
            "ticket, in development -> done",
            "Corvid-7 importer",
            "status",
            "Where is the Corvid-7 importer fix for the north region?",
            ("2029-08-11", format!("Ticket TT-4417: Corvid-7 importer\n\n{}\n", line("Corvid-7 importer", "in development")), "in development"),
            ("2029-09-02", format!("Ticket TT-4417 comment\n\n{}\n", line("Corvid-7 importer", "done")), "done"),
        ),
        (
            "design table, at risk -> on track",
            "Brindle export",
            "status",
            "Is the Brindle export at risk in the north region?",
            ("2030-06-04", format!("# Brindle export design\n\n| row |\n|---|\n| {} |\n", line("Brindle export", "at risk")), "at risk"),
            ("2030-07-19", format!("Subject: Brindle weekly status\n\n{}\n", line("Brindle export", "on track")), "on track"),
        ),
        (
            "plan, one date -> another",
            "Tessaly beta",
            "target_date",
            "When is the Tessaly beta for the north region planned?",
            ("2030-08-14", "# Tessaly plan\n\n## Dates\n\nIvo Brandt says the Tessaly beta for the north region lands on 2030-10-10 per the vendor tracker\n".to_string(), "2030-10-10"),
            ("2030-09-30", "# Tessaly plan (rev 2)\n\n## Dates\n\nIvo Brandt says the Tessaly beta for the north region lands on 2030-12-01 per the vendor tracker\n".to_string(), "2030-12-01"),
        ),
        (
            "meeting, planned -> paused",
            "Quillon migration",
            "status",
            "What happened to the Quillon migration for the north region?",
            ("2030-11-04", format!("Quillon sync\nAttendees: Ivo Brandt\n\n- {}\n", line("Quillon migration", "planned")), "planned"),
            ("2030-12-09", format!("Quillon sync\nAttendees: Ivo Brandt\n\n- {}\n", line("Quillon migration", "paused")), "paused"),
        ),
    ]
}

/// AG-2: both the older and the newer value stay on the page (the newer document's row is shown) in either ingestion order and as
/// unrelated documents are added; a newer document that repeats the SAME value in the same words is still one row.
#[test]
fn class_a_new_value_is_not_a_near_duplicate() {
    let mut bad = Vec::new();
    for growth in [0usize, 20] {
        for (k, (name, subject, predicate, question, first, follow)) in cases().into_iter().enumerate() {
            for follow_first in [false, true] {
                let tmp = tempfile::tempdir().unwrap();
                let tks = workspace(tmp.path());
                let a = ("a1", first.0, first.1.as_str(), first.2);
                let b = ("b2", follow.0, follow.1.as_str(), follow.2);
                let order = if follow_first { [b, a] } else { [a, b] };
                for (id, date, text, value) in order {
                    put(&tks, id, date, text, subject, predicate, value);
                }
                for g in 0..growth {
                    let d = format!("2030-{:02}-{:02}", 1 + g % 12, 1 + g % 27);
                    put(
                        &tks,
                        &format!("g{g}"),
                        &d,
                        &format!("Heater log {g}\n\nThe heater unit {g} cycled twice.\n"),
                        &format!("heater unit {g}"),
                        "status",
                        "on track",
                    );
                }
                let page = recall(&Backed(&tks), &req(json!({"question": question}))).unwrap();
                let docs = row_docs(&page);
                if !(docs.contains(&"a1".to_string()) && docs.contains(&"b2".to_string())) {
                    bad.push(format!(
                        "growth {growth} {name} follow_first {follow_first}: rows from {docs:?}"
                    ));
                }
                // near-miss: a quoted reply repeating the newer value in the same words adds no second row of that value
                if k == 0 && growth == 0 {
                    put(
                        &tks,
                        "c3",
                        "2030-03-21",
                        &format!(
                            "Subject: Re: Re: Halvard cutover\n\n> {}\n",
                            follow.1.lines().nth(2).unwrap()
                        ),
                        subject,
                        predicate,
                        follow.2,
                    );
                    let page = recall(&Backed(&tks), &req(json!({"question": question}))).unwrap();
                    let docs = row_docs(&page);
                    let same_value = docs.iter().filter(|d| *d == "b2" || *d == "c3").count();
                    if same_value != 1 || !docs.contains(&"a1".to_string()) {
                        bad.push(format!(
                            "{name}: the repeated value is not deduplicated: rows from {docs:?}"
                        ));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
