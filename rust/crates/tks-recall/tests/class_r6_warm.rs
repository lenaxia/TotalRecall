//! Class-level regression test (rust-port-common "CLASS-LEVEL REGRESSION TESTS") for R6-2: a recall counts every question word
//! (R5-5), each count decodes the matching rows of the search index, and a new process read them row by row from disk (about a second
//! on a cold page cache). `Backed` now reads the index file through once per process before the first search. The class: reading the
//! index ahead changes only the page cache, never a page; a workspace whose index is not built yet
//! answers the same. Invented names, 2029-2031, mail / ticket / meeting / design / chat documents, growth.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::needless_pass_by_value
)] // class tests: a test fails by panicking; generated text

use serde_json::{Map, Value, json};
use std::sync::Arc;
use tks_recall::{Backed, SUBJECTS_OP, TERMS_OP, recall, subjects, terms};
use tks_sdk::{Api, CreateOptions, OpenOptions, Tks, TksError};
use tks_workspace::SettableClock;

fn workspace(dir: &std::path::Path) -> Tks {
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_930_000_000))),
        require_keys: false,
        ..OpenOptions::default()
    };
    Tks::create(dir.join("ws"), &CreateOptions::default(), &opts).unwrap()
}

/// The backend of a recall without the read-ahead: what `Backed` was before R6-2.
struct Plain<'a>(&'a Tks);

impl Api for Plain<'_> {
    fn call(&self, operation: &str, request: &Value) -> Result<Value, TksError> {
        if operation == TERMS_OP {
            return terms(self.0, request);
        }
        if operation == SUBJECTS_OP {
            return subjects(self.0, request);
        }
        self.0.call(operation, request)
    }
}

fn put(tks: &Tks, id: &str, date: &str, text: &str, subject: &str, object: &str) {
    tks.call(
        "poc.ingest_doc",
        &json!({"text": text, "source": format!("{id}.md"), "date": date, "doc_id": id}),
    )
    .unwrap();
    let quote = text.trim_end().lines().last().unwrap().trim();
    let fact = json!({"subject": subject, "predicate": "status", "object": object, "qualifiers": {}, "quote": quote,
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

const DOCS: [(&str, &str, &str, &str, &str); 6] = [
    (
        "em-2029-01",
        "2029-04-02",
        "Subject: Halvard cutover\n\nThe Halvard cutover is blocked on the vendor quota\n",
        "Halvard cutover",
        "blocked",
    ),
    (
        "tk-2029-02",
        "2029-06-11",
        "Ticket TT-5521: Corvid importer\n\nThe Corvid importer fix is in development\n",
        "Corvid importer",
        "in development",
    ),
    (
        "ms-2030-03",
        "2030-02-17",
        "Meeting summary: Tessaly sync\n\nThe Tessaly beta is on track for the north region\n",
        "Tessaly beta",
        "on track",
    ),
    (
        "dd-2030-04",
        "2030-08-05",
        "# Brindle export design\n\n| row |\n|---|\n| The Brindle export is at risk |\n",
        "Brindle export",
        "at risk",
    ),
    (
        "sl-2031-05",
        "2031-01-09",
        "DM with Ivo Brandt\n\nThe Halvard cutover is done since Monday\n",
        "Halvard cutover",
        "done",
    ),
    (
        "em-2031-06",
        "2031-03-22",
        "Subject: Re: Corvid importer\n\nThe Corvid importer fix shipped to every region\n",
        "Corvid importer",
        "done",
    ),
];

const QUESTIONS: [&str; 6] = [
    "Is the Halvard cutover still blocked?",
    "What is the status of the Corvid importer fix?",
    "Is the Tessaly beta on track?",
    "Is the Brindle export at risk?",
    "What happened to the vendor quota?",
    "Which fixes shipped to every region?",
];

/// R6-2 `class_reading_the_index_ahead_changes_no_page`: the page of six questions over mail, ticket, meeting, design and chat
/// documents is the same with the read-ahead (`Backed`) as without it, before the index is built (the first search builds it) and
/// after, and as 20 unrelated documents are added; asking again gives the same page.
#[test]
fn class_reading_the_index_ahead_changes_no_page() {
    let dir = tempfile::tempdir().unwrap();
    let tks = workspace(dir.path());
    for (id, date, text, subject, object) in DOCS {
        put(&tks, id, date, text, subject, object);
    }
    for grow in [0usize, 20] {
        for i in 0..grow {
            put(
                &tks,
                &format!("em-2031-u{i}"),
                "2031-05-01",
                &format!("Subject: lunch roster {i}\n\nThe Pellucid lunch roster for week {i} is posted\n"),
                "Pellucid lunch roster",
                "done",
            );
        }
        for q in QUESTIONS {
            // the read-ahead first, on an index not built yet (the first question) and on a built one
            let warm = recall(&Backed(&tks), &req(json!({"question": q}))).unwrap();
            let plain = recall(&Plain(&tks), &req(json!({"question": q}))).unwrap();
            let again = recall(&Backed(&tks), &req(json!({"question": q}))).unwrap();
            assert_eq!(warm, plain, "+{grow} {q}");
            assert_eq!(warm, again, "+{grow} {q}");
        }
    }
}
