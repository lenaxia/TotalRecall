//! Class-level regression test of SM-1 / SM-2 (sib-marks, critic3 C3-1; rust-port-common "CLASS-LEVEL REGRESSION TESTS"): recall's
//! `later` (`[closed by D]`, `[updated by D]`) joined an open row to a row of a SIBLING template ticket (another account's, region
//! build's, zone's, finding's ticket written from the same notice), so a row showed another ticket's notice as its own later state.
//! - SM-1 `class_sibling_ticket_of_another_object_is_no_later_state`: the two rows name different objects (an account, a region
//!   build, a zone, an id with a prefix, a region): the other document's row is not the open row's later state; it is shown under it
//!   as `other item:` and makes no `[closed by D]` / `[updated by D]` mark.
//! - SM-2 (same test): both rows are templated boilerplate (a line of no person in 5+ documents of 4+ threads) of two tickets with
//!   different `Id:`s: not a later state either.
//! - Near misses that keep the mark: the same object in both rows; the object named by one row only; a template line of two
//!   documents of ONE ticket; a templated line a person of the registry wrote (pasted on every ticket); a non-event row whose templated
//!   quote has a digit (DP-2: one rule every document shares); a person's own closing message in another document.
//!
//! Invented names, years 2029-2031, ticket / mail / chat documents, growth 0 / 5 / 30 unrelated documents.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::format_push_string
)] // class tests: a test fails by panicking

use serde_json::{Value, json};
use std::sync::Arc;
use tks_recall::{Backed, recall};
use tks_sdk::{Api, CreateOptions, OpenOptions, Tks};
use tks_store::Store as _;
use tks_workspace::{SettableClock, WorkspacePolicies};

fn workspace(dir: &std::path::Path) -> Tks {
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_930_000_000))),
        require_keys: false,
        ..OpenOptions::default()
    };
    Tks::create(
        dir.join("ws"),
        &CreateOptions {
            policies: Some(WorkspacePolicies::default()),
            ..CreateOptions::default()
        },
        &opts,
    )
    .unwrap()
}

/// A document: its `Source:` kind, its thread key (`Id:` of a ticket, `Subject:` of the others) and its body.
fn put(tks: &Tks, doc: &str, thread: &str, date: &str, kind: &str, body: &str) {
    let text = format!("Source: {kind}\nId: {thread}\nSubject: {thread} notes\nDate: {date}\n\n{body}\n");
    tks.call(
        "documents.put",
        &json!({"external_key": doc, "text": text, "date": date, "doc_id": doc, "fidelity": "RAW_TRANSCRIPT"}),
    )
    .unwrap();
}

fn q(t: &str) -> String {
    t.replace('\'', "''")
}

/// A commitment row of `doc` quoting `quote`.
fn record(n: &str, kind: &str, status: &str, text: &str, quote: &str, doc: &str, day: &str) -> String {
    format!(
        "INSERT INTO commitments (rec_id, kind, text, status, source_doc, observed_at, quote, extractor_ver) VALUES \
         ('{n}', '{kind}', '{t}', '{status}', '{doc}.md', '{day}', '{qu}', 'test');",
        t = q(text),
        qu = q(quote)
    )
}

fn run(tks: &Tks, sql: &str) {
    tks.with_dispatcher(|x| x.tks.store.execute_batch(sql))
        .unwrap()
        .unwrap();
}

/// One world: the open row (kind, status, text) of document `a`, the other row (kind, status, text) of document `b`, how the two
/// documents are written, and whether `b`'s row must stay the open row's `later`.
struct Case {
    name: &'static str,
    /// the documents' `Source:` kind
    source: &'static str,
    /// the open row: record kind, status, text
    open: (&'static str, &'static str, &'static str),
    /// the other document's row: record kind, status, text
    other: (&'static str, &'static str, &'static str),
    /// the two documents' thread keys (`Id:`)
    threads: (&'static str, &'static str),
    /// the line both documents carry as their body (the rows' quote); `{t}` is the document's thread key
    line: &'static str,
    /// a templated notice: the line is also in this many other tickets (each its own `Id:`)
    copies: usize,
    /// the line is a message of this person of the registry (`None`: the document's own body)
    author: Option<&'static str>,
    keep: bool,
    question: &'static str,
}

fn cases() -> Vec<Case> {
    let tmpl = "Saltmere scanner says the finding on the storage bucket of {t} was still open as of the ticket's last update.";
    vec![
        // SM-1: two accounts
        Case {
            name: "account",
            source: "ticket",
            open: (
                "blocker",
                "blocked",
                "Corvane paused the ownership sync from Bindwell for account ACCT-31112222333 until the account moves to a team access group.",
            ),
            other: (
                "event",
                "done",
                "Corvane found that account ACCT-49998888777 sits in a personal access group and paused the ownership sync from Bindwell for it.",
            ),
            threads: ("HX-50101", "HX-50177"),
            line: "Corvane paused the ownership sync from Bindwell ({t}).",
            copies: 0,
            author: None,
            keep: false,
            question: "Corvane ownership sync Bindwell paused account access group",
        },
        // SM-1: two site builds
        Case {
            name: "site build",
            source: "ticket",
            open: (
                "milestone",
                "open",
                "The marrowfin build in SITE481 has its endpoint tasks scheduled to complete within the next two weeks.",
            ),
            other: (
                "event",
                "done",
                "Build Herald opened this tracking ticket because the marrowfin build in SITE517 has endpoint tasks scheduled to complete within two weeks.",
            ),
            threads: ("HX-60210", "HX-60288"),
            line: "Build Herald follows the marrowfin build ({t}).",
            copies: 0,
            author: None,
            keep: false,
            question: "marrowfin build endpoint tasks scheduled complete two weeks",
        },
        // SM-1: two zones, in mail
        Case {
            name: "zone",
            source: "mail",
            open: (
                "action",
                "open",
                "The pellucid team must add zone cell-a9-3 to the pellucid endpoint services as soon as possible.",
            ),
            other: (
                "event",
                "done",
                "Zone Herald reminded the pellucid team again that adding zone cell-a9-5 to the pellucid endpoint services must happen as soon as possible.",
            ),
            threads: ("pellucid endpoint zones", "pellucid endpoint zone reminder"),
            line: "Zone Herald on the pellucid endpoint services ({t}).",
            copies: 0,
            author: None,
            keep: false,
            question: "pellucid endpoint services zone add",
        },
        // SM-1: two ids with a prefix, in chat
        Case {
            name: "prefixed id",
            source: "chat",
            open: (
                "action",
                "open",
                "Trellisway must repoint the ingest endpoint for VELA-40211 to the native gateway endpoint.",
            ),
            other: (
                "event",
                "done",
                "Trellisway repointed the ingest endpoint for VELA-40377 to the native gateway endpoint.",
            ),
            threads: ("#trellis-ops", "#trellis-ops-two"),
            line: "Trellisway ingest endpoint work ({t}).",
            copies: 0,
            author: None,
            keep: false,
            question: "Trellisway repoint ingest endpoint native gateway",
        },
        // SM-1: two regions
        Case {
            name: "region",
            source: "ticket",
            open: (
                "action",
                "open",
                "The quillmark stack in pod-north-1 must be migrated off the legacy broker before the freeze.",
            ),
            other: (
                "event",
                "done",
                "The quillmark stack in pod-south-1 was migrated off the legacy broker before the freeze.",
            ),
            threads: ("HX-70301", "HX-70345"),
            line: "Quillmark broker migration ({t}).",
            copies: 0,
            author: None,
            keep: false,
            question: "quillmark stack migrated legacy broker freeze",
        },
        // SM-2: a templated notice of two tickets
        Case {
            name: "template notice",
            source: "ticket",
            open: (
                "event",
                "open",
                "The Saltmere scanner finding on the storage bucket was still open as of the ticket's last update.",
            ),
            other: (
                "event",
                "done",
                "Saltmere scanner reported the storage bucket finding resolved at the ticket's latest update.",
            ),
            threads: ("HX-80410", "HX-80466"),
            line: tmpl,
            copies: 5,
            author: None,
            keep: false,
            question: "Saltmere scanner finding storage bucket still open",
        },
        // near miss: the same account in both rows
        Case {
            name: "same account",
            source: "ticket",
            open: (
                "blocker",
                "blocked",
                "Corvane paused the ownership sync from Bindwell for account ACCT-31112222333 until the account moves to a team access group.",
            ),
            other: (
                "event",
                "done",
                "Corvane resumed the ownership sync from Bindwell for account ACCT-31112222333 after it moved to a team access group.",
            ),
            threads: ("HX-50101", "HX-50199"),
            line: "Corvane paused the ownership sync from Bindwell ({t}).",
            copies: 0,
            author: None,
            keep: true,
            question: "Corvane ownership sync Bindwell paused account access group",
        },
        // near miss: the object named by one row only
        Case {
            name: "one names the object",
            source: "mail",
            open: (
                "action",
                "open",
                "The pellucid team must add zone cell-a9-3 to the pellucid endpoint services as soon as possible.",
            ),
            other: (
                "event",
                "done",
                "The pellucid team added the zone to the pellucid endpoint services as soon as possible.",
            ),
            threads: ("pellucid endpoint zones", "pellucid endpoint zones done"),
            line: "Pellucid endpoint services ({t}).",
            copies: 0,
            author: None,
            keep: true,
            question: "pellucid endpoint services zone add",
        },
        // near miss: the templated notice in two documents of ONE thread
        Case {
            name: "one thread",
            source: "mail",
            open: (
                "event",
                "open",
                "The Saltmere scanner finding on the storage bucket was still open as of the ticket's last update.",
            ),
            other: (
                "event",
                "done",
                "Saltmere scanner reported the storage bucket finding resolved at the ticket's latest update.",
            ),
            threads: ("saltmere bucket notices", "saltmere bucket notices"),
            line: tmpl,
            copies: 5,
            author: None,
            keep: true,
            question: "Saltmere scanner finding storage bucket still open",
        },
        // near miss: the same line written by a person of the registry, pasted on every ticket
        Case {
            name: "a person's pasted message",
            source: "ticket",
            open: (
                "event",
                "open",
                "The Saltmere scanner finding on the storage bucket was still open as of the ticket's last update.",
            ),
            other: (
                "event",
                "done",
                "Saltmere scanner reported the storage bucket finding resolved at the ticket's latest update.",
            ),
            threads: ("HX-80410", "HX-80466"),
            line: tmpl,
            copies: 5,
            author: Some("Orla Venn <ovenn@example.com>"),
            keep: true,
            question: "Saltmere scanner finding storage bucket still open",
        },
        // near miss: a templated non-event quote with its own date (one rule every document shares)
        Case {
            name: "templated rule with a date",
            source: "ticket",
            open: (
                "action",
                "open",
                "Owners of the Saltmere scanner findings must remediate the storage bucket finding before the 12/15 escalation.",
            ),
            other: (
                "action",
                "done",
                "Owners of the Saltmere scanner findings remediated the storage bucket finding before the 12/15 escalation.",
            ),
            threads: ("HX-80410", "HX-80466"),
            line: "Owners of Saltmere scanner findings must remediate the storage bucket finding before it escalates on 12/15.",
            copies: 5,
            author: None,
            keep: true,
            question: "Saltmere scanner findings remediate storage bucket escalation",
        },
        // near miss: a person's own closing message in another document
        Case {
            name: "a person's closure elsewhere",
            source: "chat",
            open: (
                "action",
                "open",
                "Trellisway must repoint the ingest endpoint to the native gateway endpoint before the cutover.",
            ),
            other: (
                "event",
                "done",
                "Trellisway repointed the ingest endpoint to the native gateway endpoint ahead of the cutover.",
            ),
            threads: ("#trellis-ops", "#trellis-cutover"),
            line: "Trellisway ingest endpoint work ({t}).",
            copies: 0,
            author: Some("Orla Venn <ovenn@example.com>"),
            keep: true,
            question: "Trellisway repoint ingest endpoint native gateway",
        },
    ]
}

/// The `later` rows of the page row whose claim is `text`: (claim, relation).
fn later_of(page: &Value, text: &str) -> Option<Vec<(String, String)>> {
    for g in page["groups"].as_array().into_iter().flatten() {
        for r in g["rows"].as_array().into_iter().flatten() {
            if r["claim"].as_str() == Some(text) {
                return Some(
                    r["later"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|l| {
                            (
                                l["claim"].as_str().unwrap_or("").to_string(),
                                l["relation"].as_str().unwrap_or("").to_string(),
                            )
                        })
                        .collect(),
                );
            }
        }
    }
    None
}

/// `class_sibling_ticket_of_another_object_is_no_later_state`.
#[test]
fn class_sibling_ticket_of_another_object_is_no_later_state() {
    tks_site::with_site(
        tks_site::Site::example(),
        class_sibling_ticket_of_another_object_is_no_later_state_body,
    );
}

fn class_sibling_ticket_of_another_object_is_no_later_state_body() {
    let mut bad: Vec<String> = Vec::new();
    let mut checked = 0;
    for (ci, c) in cases().iter().enumerate() {
        for grow in [0usize, 5, 30] {
            let year = 2029 + (ci + grow) % 3;
            let day = |d: u32| format!("{year}-06-{d:02}");
            let dir = tempfile::tempdir().unwrap();
            let tks = workspace(dir.path());
            let mut sql = String::from(
                "INSERT INTO entities (entity_id, type_id, name) VALUES ('ovenn', 'Person', 'Orla Venn');",
            );
            let body = |t: &str| {
                let l = c.line.replace("{t}", t);
                match c.author {
                    Some(a) => format!("--- {a} @ {year}-06-01T10:00:00Z\n{l}"),
                    None => l,
                }
            };
            let quote = |t: &str| {
                let l = c.line.replace("{t}", t);
                l.trim_end_matches('.').to_string()
            };
            put(&tks, "da", c.threads.0, &day(10), c.source, &body(c.threads.0));
            put(&tks, "db", c.threads.1, &day(12), c.source, &body(c.threads.1));
            for k in 0..c.copies {
                let t = format!("HX-9{k}{ci:02}1");
                put(&tks, &format!("dc{k}"), &t, &day(11), c.source, &body(&t));
            }
            sql += &record(
                "ra",
                c.open.0,
                c.open.1,
                c.open.2,
                &quote(c.threads.0),
                "da",
                &day(10),
            );
            sql += &record(
                "rb",
                c.other.0,
                c.other.1,
                c.other.2,
                &quote(c.threads.1),
                "db",
                &day(12),
            );
            for g in 0..grow {
                let d = format!("u{g:02}");
                let line = format!("The Amber board {g} needs a new chair before the audit.");
                put(&tks, &d, &format!("UX-{g}"), &day(11), "mail", &line);
                sql += &record(&format!("ur{g}"), "risk", "open", &line, &line, &d, &day(11));
            }
            run(&tks, &sql);
            let page = recall(
                &Backed(&tks),
                &json!({"question": c.question, "as_of": format!("{year}-12-31")})
                    .as_object()
                    .cloned()
                    .unwrap(),
            )
            .unwrap();
            let Some(later) = later_of(&page, c.open.2) else {
                bad.push(format!("{} (+{grow}): the open row is not on page 1", c.name));
                continue;
            };
            // the other row is the open row's later state (no relation), or another item's row (`other_item`), or absent
            let state = later.iter().any(|(l, rel)| l == c.other.2 && rel.is_empty());
            let other = later
                .iter()
                .any(|(l, rel)| l == c.other.2 && rel == tks_recall::siblings::OTHER_ITEM);
            let text = tks_recall::render(&page);
            let marked = text.contains("[closed by db ") || text.contains("[updated by db ");
            if state != c.keep || marked != c.keep {
                bad.push(format!(
                    "{} (+{grow}): later {later:?}, marked {marked}, want the other row {}",
                    c.name,
                    if c.keep {
                        "as the later state"
                    } else {
                        "not as the later state"
                    }
                ));
            }
            if !c.keep && !other {
                bad.push(format!(
                    "{} (+{grow}): the other row is not shown as another item: {later:?}",
                    c.name
                ));
            }
            if !text.contains("other item: ") && !c.keep {
                bad.push(format!("{} (+{grow}): no `other item:` line", c.name));
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 36, "{bad:#?}");
    assert!(bad.is_empty(), "{bad:#?}");
}
