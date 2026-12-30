//! Class-level regression test of ND-1 (sib-marks, critic3 C3-4; rust-port-common "CLASS-LEVEL REGRESSION TESTS"): a group's
//! `newest status:` line named a row with no day of its own, which inherits the document's last-update date, so the line called an
//! old instruction or a superseded blocker the newest state. The line is now printed only when the row it names has its own day
//! (`event_date`); otherwise the group prints no line (no other row is named in its place).
//!
//! `class_newest_status_names_only_a_dated_row`: 11 groups (event / action / blocker / risk / decision rows; the undated row second,
//! third or last; ticket / mail / chat / meeting titles), years 2029-2031, each alone and among 5 / 30 unrelated groups. 6 change
//! (each fails without ND-1): the row the line would name has no day of its own, so no line. Near misses that keep what they had:
//! every row dated, the newest not first (the line stays, twice); only undated rows, the first row the newest, a one-row group, a
//! newer dated row without a status (no line, as before).
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // class tests: a test fails by panicking

use serde_json::{Value, json};

/// A row: record kind, status, claim, its own day ("" for none).
fn row(kind: &str, status: &str, claim: &str, day: &str) -> Value {
    let mut r = json!({"kind": "commitment", "record_kind": kind, "claim": claim, "status": status});
    if !day.is_empty() {
        r["event_date"] = json!(day);
    }
    r
}

fn group(doc: &str, title: &str, date: &str, rows: Vec<Value>) -> Value {
    json!({"doc_id": doc, "date": date, "title": title, "summary": "s", "rows": rows})
}

/// (name, title, group date, rows, the line it must print or None)
type Case = (&'static str, &'static str, String, Vec<Value>, Option<String>);

fn cases(y: i32) -> Vec<Case> {
    let d = |m: u32, day: u32| format!("{y}-{m:02}-{day:02}");
    vec![
        // the row the line would name has no day of its own (it inherits the group's newer date): no line
        (
            "undated second row",
            "Ticket: Ravelstone ingest stall",
            d(9, 20),
            vec![
                row(
                    "event",
                    "open",
                    "Ravelstone ingest stalled on the night batch.",
                    &d(3, 2),
                ),
                row(
                    "blocker",
                    "blocked",
                    "The Ravelstone ingest is blocked on the night batch.",
                    "",
                ),
            ],
            None,
        ),
        (
            "undated third row",
            "Mail: Quillmere launch checklist",
            d(10, 4),
            vec![
                row("action", "open", "Confirm the Quillmere launch points.", &d(4, 1)),
                row(
                    "event",
                    "done",
                    "Quillmere launch points were drafted.",
                    &d(3, 15),
                ),
                row(
                    "action",
                    "open",
                    "The team must confirm the listed Quillmere points before launch.",
                    "",
                ),
            ],
            None,
        ),
        (
            "undated last row of four",
            "Meeting summary: Brindle sync",
            d(8, 30),
            vec![
                row("event", "done", "Brindle cutover happened.", &d(5, 5)),
                row("event", "open", "Brindle canary failed once.", &d(4, 20)),
                row(
                    "action",
                    "open",
                    "Brindle owners must re-run the canary.",
                    &d(4, 21),
                ),
                row(
                    "action",
                    "done",
                    "If the assignee is wrong, reroute the Brindle ticket.",
                    "",
                ),
            ],
            None,
        ),
        (
            "undated instruction row",
            "Ticket: Security finding on Marrowgate",
            d(12, 1),
            vec![
                row("risk", "open", "Marrowgate keeps the console API.", &d(6, 9)),
                row(
                    "action",
                    "done",
                    "If you are not the correct owner, reroute this Marrowgate ticket.",
                    "",
                ),
            ],
            None,
        ),
        (
            "undated blocker after older dated rows",
            "Ticket: Fernway pipeline",
            d(7, 7),
            vec![
                row("blocker", "blocked", "Fernway tests failed at beta.", &d(2, 10)),
                row("event", "done", "Fernway beta tests passed.", &d(2, 12)),
                row(
                    "blocker",
                    "blocked",
                    "The Fernway problems block the pipeline at beta.",
                    "",
                ),
            ],
            None,
        ),
        (
            "undated decision among dated rows",
            "Chat: #tansy-ops",
            d(11, 8),
            vec![
                row("risk", "open", "Tansy may slip a week.", &d(10, 1)),
                row("action", "open", "Write the first Tansy draft.", &d(10, 2)),
                row("decision", "planned", "Tansy rollout waits for the freeze.", ""),
            ],
            None,
        ),
        // near misses: every row dated, the newest not first: the line stays
        (
            "all dated, newest second",
            "Mail: Corvane sync",
            d(6, 1),
            vec![
                row("action", "open", "Corvane sync needs an owner.", &d(5, 2)),
                row(
                    "event",
                    "done",
                    "Corvane sync was moved to a team access group.",
                    &d(5, 30),
                ),
            ],
            Some(format!("newest status: event/done on {}", d(5, 30))),
        ),
        (
            "all dated, newest third",
            "Chat: #saltreed",
            d(9, 9),
            vec![
                row("risk", "open", "Saltreed may miss the window.", &d(8, 2)),
                row(
                    "action",
                    "open",
                    "Saltreed owners must file the change.",
                    &d(9, 1),
                ),
                row(
                    "decision",
                    "planned",
                    "Saltreed ships after the freeze.",
                    &d(9, 4),
                ),
            ],
            Some(format!("newest status: decision/planned on {}", d(9, 4))),
        ),
        // near misses with no line, as before
        (
            "only undated rows",
            "Ticket: Pellmont",
            d(3, 3),
            vec![
                row("event", "done", "Pellmont shipped.", ""),
                row("action", "open", "Pellmont needs a review.", ""),
            ],
            None,
        ),
        (
            "first row is the newest",
            "Mail: Ostrand",
            d(4, 4),
            vec![
                row("event", "done", "Ostrand shipped.", &d(4, 4)),
                row("action", "open", "Ostrand needs a review.", &d(3, 1)),
            ],
            None,
        ),
        (
            "a newer dated row without a status",
            "Chat: #velmar",
            d(5, 5),
            vec![
                row("action", "open", "Velmar owners must approve.", &d(1, 2)),
                row("event", "", "Velmar approval was asked for.", &d(5, 1)),
            ],
            None,
        ),
    ]
}

/// `class_newest_status_names_only_a_dated_row`.
#[test]
fn class_newest_status_names_only_a_dated_row() {
    let mut bad: Vec<String> = Vec::new();
    let mut checked = 0;
    for y in [2029, 2030, 2031] {
        for grow in [0usize, 5, 30] {
            for (name, title, date, rows, want) in cases(y) {
                let mut groups: Vec<Value> = vec![group("tk-1", title, &date, rows)];
                for g in 0..grow {
                    groups.push(group(
                        &format!("u{g}"),
                        "Mail: Amber board",
                        &format!("{y}-01-15"),
                        vec![
                            row(
                                "risk",
                                "open",
                                &format!("Amber board {g} needs a chair."),
                                &format!("{y}-01-10"),
                            ),
                            row(
                                "event",
                                "done",
                                &format!("Amber board {g} met."),
                                &format!("{y}-01-12"),
                            ),
                        ],
                    ));
                }
                let page = json!({"question": "q", "page": {"rows": 2}, "answer": [], "groups": groups});
                let text = tks_recall::render(&page);
                // the first group's block: from its header to the next group's header
                let at = text.find("== tk-1 ").unwrap();
                let rest = &text[at + 3..];
                let block = rest.find("\n== ").map_or(rest, |e| &rest[..e]);
                let line = block
                    .lines()
                    .find(|l| l.contains("newest status:"))
                    .map(|l| l.trim().to_string());
                let ok = match (&want, &line) {
                    (None, None) => true,
                    (Some(w), Some(l)) => l.starts_with(w.as_str()),
                    _ => false,
                };
                if !ok {
                    bad.push(format!("{name} ({y}, +{grow}): line {line:?}, want {want:?}"));
                }
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 99);
    assert!(bad.is_empty(), "{bad:#?}");
}
