//! D47 / D46 class tests, read through `commitments.asks` as the product does. Synthetic worlds: invented people, systems and
//! tickets, years 2029-2031.
//!
//! - `class_escalation_deadline_becomes_a_due_ask` (D47): an open ask whose item says "... within N days (business days, weeks) /
//!   by DATE ... or it will be escalated / referred / reassigned to <whom>" (also in the present tense or as a move after a
//!   condition: "unanswered reviews are passed to", "after which it is reassigned to", "or the item goes to") gets `due` = the stated deadline (a relative one counted
//!   from the item's creation, its `Created:` line, else the message that states it, never the day it was read) and `escalates`
//!   `{to (as written), at, doc_id}`; a later message (the same thread, or another document naming the item's id) that says it HAS
//!   been referred (handed over, reassigned) marks it `escalated` with that day, still open. Near misses: `escalate if you need
//!   help`, a consequence with no deadline, a deadline with no consequence, a report about another ticket, `or go to the portal`, a
//!   routing with no condition, a condition with no deadline. Corpus growth: 0 and 30 unrelated documents.
//! - `class_asked_by_defaults_to_sender` (D46): an ask with no `stated_by` names who asked: the author of the chat message that
//!   holds it, a ticket's `From:` when it has no requester (an automated system, as written), a mail's sender; near misses: the
//!   reader's own chat message (none) and a meeting summary (none).

#![allow(clippy::too_many_lines)] // tables of synthetic variants

use serde_json::{Map, Value, json};

use super::{D, R, World, all_asks, growth, r, world};

fn tk(
    key: &'static str,
    date: &'static str,
    created: Option<&str>,
    from: &str,
    subject: &str,
    desc: &str,
    comments: &[(&str, &str, &str)],
) -> D {
    let c: Vec<String> = comments
        .iter()
        .map(|(a, ts, t)| format!("--- {a} @ {ts} (correspondence)\n{t}\n"))
        .collect();
    let cr = created.map_or_else(String::new, |c| format!("Created: {c}\n"));
    D {
        key,
        date,
        body: format!(
            "Source: ticket\nId: {key}\nSubject: {subject}\nFrom: {from}\nDate: {date}\nAssignee: review-queue\n{cr}\n{desc}\n\n{}\n",
            c.join("\n")
        ),
    }
}

fn chat_doc(key: &'static str, date: &'static str, msgs: &[(&str, &str, &str)]) -> D {
    let b: Vec<String> = msgs
        .iter()
        .map(|(a, ts, t)| format!("--- {a} @ {ts}\n{t}\n"))
        .collect();
    D {
        key,
        date,
        body: format!(
            "Source: slack\nId: {key}\nSubject: direct message\nFrom: Tull, Brannoc <btull@example.com>\nDate: {date}\nChannel: D0TULL\n\n{}\n",
            b.join("\n")
        ),
    }
}

fn mail_doc(key: &'static str, date: &'static str, subject: &str, msgs: &[(&str, &str, &str)]) -> D {
    let mut m: Vec<&(&str, &str, &str)> = msgs.iter().collect();
    m.sort_by(|a, b| b.1.cmp(a.1));
    let b: Vec<String> = m
        .iter()
        .map(|(a, ts, t)| format!("--- {a} @ {ts}\n{t}\n"))
        .collect();
    D {
        key,
        date,
        body: format!(
            "Source: email\nSubject: {subject}\nFrom: {}\nDate: {date}\n\n{}\n",
            msgs.first().map_or("unknown", |x| x.0),
            b.join("\n")
        ),
    }
}

/// One variant: documents, records, the record checked, its expected `due`, `escalates.to`, `escalates.at` and `escalated.at`.
struct Case {
    name: &'static str,
    docs: Vec<D>,
    recs: Vec<R>,
    id: &'static str,
    as_of: &'static str,
    due: Option<&'static str>,
    to: Option<&'static str>,
    at: Option<&'static str>,
    escalated: Option<&'static str>,
}

fn cases() -> Vec<Case> {
    let ack = "Please confirm the review within 7 days";
    vec![
        // the case shape: created late in the evening (Pacific), stored the next day; 7 days from creation
        Case {
            name: "relative 7 days from Created, unanswered reviews are passed on",
            docs: vec![tk(
                "tk-qt40417",
                "2030-04-02",
                Some("2030-04-02T05:26:00Z"),
                "Access Review System",
                "QT-40417 access review: action required",
                "Brannoc Tull: access review QT-40417 lists you as its approving owner. Please confirm the review within 7 days; unanswered reviews are passed to the skip-level manager.",
                &[],
            )],
            recs: vec![r(
                "a1",
                "tk-qt40417",
                "Brannoc to confirm the access review.",
                ack,
            )],
            id: "a1",
            as_of: "2030-04-04",
            due: Some("2030-04-08"),
            to: Some("the skip-level manager"),
            at: Some("2030-04-08"),
            escalated: None,
        },
        Case {
            name: "business days, reassigned to a name",
            docs: vec![tk(
                "tk-hx2291",
                "2031-01-10",
                Some("2031-01-10T18:00:00Z"),
                "Halyard Compliance Bot",
                "HX-2291 certificate attestation",
                "Brannoc Tull, please approve the attestation within 5 business days, or it will be reassigned to Oriel Vance.",
                &[],
            )],
            recs: vec![r(
                "b1",
                "tk-hx2291",
                "Brannoc to approve the certificate attestation.",
                "please approve the attestation within 5 business days",
            )],
            id: "b1",
            as_of: "2031-01-12",
            due: Some("2031-01-17"),
            to: Some("Oriel Vance"),
            at: Some("2031-01-17"),
            escalated: None,
        },
        Case {
            name: "absolute month name date",
            docs: vec![mail_doc(
                "em-lockbox",
                "2029-03-01",
                "Lockbox renewal",
                &[(
                    "Lockbox Notices <noreply@lockbox.example.org>",
                    "2029-03-01T15:00:00Z",
                    "Brannoc Tull: confirm the vault owners by March 11, 2029. Otherwise the vault will be escalated to the program office.",
                )],
            )],
            recs: vec![r(
                "c1",
                "em-lockbox",
                "Brannoc to confirm the vault owners.",
                "confirm the vault owners by March 11, 2029",
            )],
            id: "c1",
            as_of: "2029-03-05",
            due: Some("2029-03-11"),
            to: Some("the program office"),
            at: Some("2029-03-11"),
            escalated: None,
        },
        Case {
            name: "ISO date, your director",
            docs: vec![tk(
                "tk-gr7710",
                "2030-06-01",
                None,
                "Grant Desk",
                "GR-7710 access recertification",
                "Recertify the access list no later than 2030-06-30; failing that the access will be referred to your director.",
                &[],
            )],
            recs: vec![r(
                "d1",
                "tk-gr7710",
                "Brannoc to recertify the access list.",
                "Recertify the access list no later than 2030-06-30",
            )],
            id: "d1",
            as_of: "2030-06-10",
            due: Some("2030-06-30"),
            to: Some("your director"),
            at: Some("2030-06-30"),
            escalated: None,
        },
        // time zones: the creation instant is a day earlier in Pacific time; a +05:30 offset is converted too
        Case {
            name: "UTC instant on the previous Pacific day",
            docs: vec![tk(
                "tk-ws1203",
                "2030-02-04",
                Some("2030-02-04T06:30:00Z"),
                "Wexmoor Security Desk",
                "WS-1203 key rotation",
                "Brannoc Tull: acknowledge the key rotation within 7 days or it will be escalated to the security council.",
                &[],
            )],
            recs: vec![r(
                "e1",
                "tk-ws1203",
                "Brannoc to acknowledge the key rotation.",
                "acknowledge the key rotation within 7 days",
            )],
            id: "e1",
            as_of: "2030-02-05",
            due: Some("2030-02-10"),
            to: Some("the security council"),
            at: Some("2030-02-10"),
            escalated: None,
        },
        Case {
            name: "offset +05:30",
            docs: vec![tk(
                "tk-ws1204",
                "2030-02-03",
                Some("2030-02-04T01:00:00+05:30"),
                "Wexmoor Security Desk",
                "WS-1204 key rotation",
                "Brannoc Tull: acknowledge within one week or it will be referred to the security council.",
                &[],
            )],
            recs: vec![r(
                "e2",
                "tk-ws1204",
                "Brannoc to acknowledge the second key rotation.",
                "acknowledge within one week",
            )],
            id: "e2",
            as_of: "2030-02-05",
            due: Some("2030-02-10"),
            to: Some("the security council"),
            at: Some("2030-02-10"),
            escalated: None,
        },
        // no Created: line: the message that states it anchors the relative deadline
        Case {
            name: "message time anchors a mail",
            docs: vec![mail_doc(
                "em-board",
                "2031-05-03",
                "Review board packet",
                &[(
                    "Saltreed Review Robot <robot@saltreed.example.com>",
                    "2031-05-02T16:00:00Z",
                    "Brannoc Tull, submit the packet within two weeks or it will be escalated to the review board.",
                )],
            )],
            recs: vec![r(
                "f1",
                "em-board",
                "Brannoc to submit the review packet.",
                "submit the packet within two weeks",
            )],
            id: "f1",
            as_of: "2031-05-04",
            due: Some("2031-05-16"),
            to: Some("the review board"),
            at: Some("2031-05-16"),
            escalated: None,
        },
        // a later comment of the same ticket reports it
        Case {
            name: "escalated by a later comment",
            docs: vec![tk(
                "tk-qt50001",
                "2030-09-01",
                Some("2030-09-01T17:00:00Z"),
                "Access Review System",
                "QT-50001 access review",
                "Brannoc Tull, owner action needed: sign off within 3 days or the item goes to your director.",
                &[(
                    "Access Review System",
                    "2030-09-05T10:00:00Z",
                    "The sign-off window closed. QT-50001 was handed over to your director.",
                )],
            )],
            recs: vec![r(
                "g1",
                "tk-qt50001",
                "Brannoc to sign off the access review.",
                "sign off within 3 days",
            )],
            id: "g1",
            as_of: "2030-09-06",
            due: Some("2030-09-04"),
            to: Some("your director"),
            at: Some("2030-09-04"),
            escalated: Some("2030-09-05"),
        },
        // another document names the ticket and reports it (a manager's message)
        Case {
            name: "escalated by the manager's later message",
            docs: vec![
                tk(
                    "tk-qt60002",
                    "2030-11-02",
                    Some("2030-11-02T17:00:00Z"),
                    "Access Review System",
                    "QT-60002 access review",
                    "Brannoc Tull: reply within 7 days, after which this request is reassigned to Dana Pike.",
                    &[],
                ),
                chat_doc(
                    "sl-dm-pike",
                    "2030-11-10",
                    &[(
                        "Pike, Dana <dpike@example.com>",
                        "2030-11-10T15:30:00Z",
                        "QT-60002 was reassigned to me this morning; can you look at it today?",
                    )],
                ),
            ],
            recs: vec![
                r(
                    "h1",
                    "tk-qt60002",
                    "Brannoc to reply on the access review.",
                    "reply within 7 days",
                ),
                r(
                    "h2",
                    "sl-dm-pike",
                    "Brannoc to look at QT-60002 today.",
                    "can you look at it today?",
                ),
            ],
            id: "h1",
            as_of: "2030-11-10",
            due: Some("2030-11-09"),
            to: Some("Dana Pike"),
            at: Some("2030-11-09"),
            escalated: Some("2030-11-10"),
        },
        // present tense after an `un-...ed` condition, an absolute date
        Case {
            name: "unconfirmed audits are routed, ISO date",
            docs: vec![mail_doc(
                "em-badge",
                "2031-03-02",
                "Badge audit",
                &[(
                    "Halyard Compliance <audit@halyard.example.net>",
                    "2031-03-02T16:00:00Z",
                    "Halyard notice for Brannoc Tull: please confirm the badge audit by 2031-03-14. Unconfirmed audits are routed to the facilities lead.",
                )],
            )],
            recs: vec![r(
                "j1",
                "em-badge",
                "Brannoc to confirm the badge audit.",
                "please confirm the badge audit by 2031-03-14",
            )],
            id: "j1",
            as_of: "2031-03-05",
            due: Some("2031-03-14"),
            to: Some("the facilities lead"),
            at: Some("2031-03-14"),
            escalated: None,
        },
        // a move (`will move up to`) after `otherwise`, two weeks from Created
        Case {
            name: "otherwise it will move up, weeks",
            docs: vec![tk(
                "tk-px3001",
                "2029-10-01",
                Some("2029-10-01T16:00:00Z"),
                "Pennant Exceptions",
                "PX-3001 exception",
                "Brannoc Tull: the Pennant exception needs your sign-off within two weeks, otherwise it will move up to the Ossory steering group.",
                &[],
            )],
            recs: vec![r(
                "k1",
                "tk-px3001",
                "Brannoc to sign off the Pennant exception.",
                "needs your sign-off within two weeks",
            )],
            id: "k1",
            as_of: "2029-10-03",
            due: Some("2029-10-15"),
            to: Some("the Ossory steering group"),
            at: Some("2029-10-15"),
            escalated: None,
        },
        // near misses
        Case {
            name: "near miss: or go to the portal",
            docs: vec![tk(
                "tk-nd300",
                "2030-06-20",
                Some("2030-06-20T15:00:00Z"),
                "Grant Desk",
                "ND-3000 badge list",
                "Brannoc Tull: confirm the badge list by 2030-07-01 or go to the portal to decline it.",
                &[],
            )],
            recs: vec![r(
                "n6",
                "tk-nd300",
                "Brannoc to confirm the badge list.",
                "confirm the badge list by 2030-07-01",
            )],
            id: "n6",
            as_of: "2030-06-21",
            due: None,
            to: None,
            at: None,
            escalated: None,
        },
        Case {
            name: "near miss: a routing with no condition",
            docs: vec![mail_doc(
                "em-form",
                "2030-06-20",
                "Signed form",
                &[(
                    "Wrenfield Payroll <payroll@wrenfield.example.org>",
                    "2030-06-20T15:00:00Z",
                    "Brannoc Tull: return the signed form by 2030-07-01. Signed forms are passed to payroll for filing.",
                )],
            )],
            recs: vec![r(
                "n7",
                "em-form",
                "Brannoc to return the signed form.",
                "return the signed form by 2030-07-01",
            )],
            id: "n7",
            as_of: "2030-06-21",
            due: None,
            to: None,
            at: None,
            escalated: None,
        },
        Case {
            name: "near miss: a condition with no deadline",
            docs: vec![mail_doc(
                "em-survey",
                "2030-06-20",
                "Survey",
                &[(
                    "Tidewell Research <survey@tidewell.example.org>",
                    "2030-06-20T15:00:00Z",
                    "Brannoc Tull, please complete the survey. Unanswered surveys are passed to the research team.",
                )],
            )],
            recs: vec![r(
                "n8",
                "em-survey",
                "Brannoc to complete the survey.",
                "please complete the survey",
            )],
            id: "n8",
            as_of: "2030-06-21",
            due: None,
            to: None,
            at: None,
            escalated: None,
        },
        Case {
            name: "near miss: escalate if you need help",
            docs: vec![chat_doc(
                "sl-help",
                "2030-05-05",
                &[(
                    "Pike, Dana <dpike@example.com>",
                    "2030-05-05T15:00:00Z",
                    "Brannoc, can you rerun the export? Escalate if you need help.",
                )],
            )],
            recs: vec![r(
                "n1",
                "sl-help",
                "Brannoc to rerun the export.",
                "can you rerun the export?",
            )],
            id: "n1",
            as_of: "2030-05-06",
            due: None,
            to: None,
            at: None,
            escalated: None,
        },
        Case {
            name: "near miss: a consequence with no deadline",
            docs: vec![tk(
                "tk-nd100",
                "2030-05-05",
                Some("2030-05-05T15:00:00Z"),
                "Grant Desk",
                "ND-1000 stale grant",
                "Brannoc Tull: review the stale grant; unresolved grants will be escalated to the lead.",
                &[],
            )],
            recs: vec![r(
                "n2",
                "tk-nd100",
                "Brannoc to review the stale grant.",
                "review the stale grant",
            )],
            id: "n2",
            as_of: "2030-05-06",
            due: None,
            to: None,
            at: None,
            escalated: None,
        },
        Case {
            name: "near miss: a deadline with no consequence",
            docs: vec![tk(
                "tk-nd200",
                "2030-05-05",
                Some("2030-05-05T15:00:00Z"),
                "Grant Desk",
                "ND-2000 grant",
                "Brannoc Tull: please confirm the grant within 7 days.",
                &[],
            )],
            recs: vec![r(
                "n3",
                "tk-nd200",
                "Brannoc to confirm the grant.",
                "please confirm the grant within 7 days",
            )],
            id: "n3",
            as_of: "2030-05-06",
            due: None,
            to: None,
            at: None,
            escalated: None,
        },
        Case {
            name: "near miss: a report about another ticket",
            docs: vec![
                tk(
                    "tk-qt70003",
                    "2030-12-01",
                    Some("2030-12-01T17:00:00Z"),
                    "Access Review System",
                    "QT-70003 access review",
                    "Brannoc Tull: confirm the QT-70003 review by 2030-12-08; otherwise it is escalated to the skip-level manager.",
                    &[],
                ),
                chat_doc(
                    "sl-other",
                    "2030-12-03",
                    &[(
                        "Pike, Dana <dpike@example.com>",
                        "2030-12-03T15:30:00Z",
                        "QT-70999 has been referred to me; nothing for you.",
                    )],
                ),
            ],
            recs: vec![
                r(
                    "n4",
                    "tk-qt70003",
                    "Brannoc to confirm the access review.",
                    "confirm the QT-70003 review by 2030-12-08",
                ),
                r("n5", "sl-other", "Dana to handle QT-70999.", "nothing for you"),
            ],
            id: "n4",
            as_of: "2030-12-04",
            due: Some("2030-12-08"),
            to: Some("the skip-level manager"),
            at: Some("2030-12-08"),
            escalated: None,
        },
    ]
}

fn get<'a>(x: &'a Value, path: &[&str]) -> Option<&'a str> {
    let mut v = x;
    for p in path {
        v = v.get(*p)?;
    }
    v.as_str()
}

#[test]
pub(super) fn class_escalation_deadline_becomes_a_due_ask() {
    let mut bad: Vec<String> = Vec::new();
    for c in cases() {
        for n in [0usize, 30] {
            let (gd, gr) = growth(n);
            let mut docs = c.docs.clone();
            docs.extend(gd);
            let mut recs = c.recs.clone();
            recs.extend(gr);
            let w: World = world(&docs, &recs);
            let all: Map<String, Value> = all_asks(&w, c.as_of);
            let Some(x) = all.get(c.id) else {
                bad.push(format!("{} (+{n}): ask {} not listed", c.name, c.id));
                continue;
            };
            let got = (
                get(x, &["due"]),
                get(x, &["escalates", "to"]),
                get(x, &["escalates", "at"]),
                get(x, &["escalated", "at"]),
            );
            if got != (c.due, c.to, c.at, c.escalated) {
                bad.push(format!(
                    "{} (+{n}): got due/to/at/escalated {got:?}, want {:?}",
                    c.name,
                    (c.due, c.to, c.at, c.escalated)
                ));
            }
            if x.get("status").and_then(Value::as_str) != Some("open") {
                bad.push(format!("{} (+{n}): not open: {}", c.name, x["status"]));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
pub(super) fn class_asked_by_defaults_to_sender() {
    // (variant, doc, record, as_of, asked_by expected)
    let cases: Vec<(&str, D, R, &str, Option<&str>)> = vec![
        (
            "chat DM from the manager",
            chat_doc("sl-dm-1", "2030-12-29", &[("Pike, Dana <dpike@example.com>", "2030-12-29T15:30:00Z", "Brannoc, can you take care of QT-40417 today?")]),
            r("p1", "sl-dm-1", "Brannoc to take care of QT-40417.", "can you take care of QT-40417 today?"),
            "2030-12-30",
            Some("Pike, Dana"),
        ),
        (
            "chat: the second speaker of a thread asks",
            chat_doc(
                "sl-dm-2",
                "2029-08-14",
                &[
                    ("Tull, Brannoc <btull@example.com>", "2029-08-14T15:00:00Z", "Morning."),
                    ("Vance, Oriel <ovance@example.com>", "2029-08-14T15:05:00Z", "Could you send me the Tidewell numbers?"),
                ],
            ),
            r("p2", "sl-dm-2", "Brannoc to send Oriel the Tidewell numbers.", "Could you send me the Tidewell numbers?"),
            "2029-08-15",
            Some("Vance, Oriel"),
        ),
        (
            "ticket a system opened, no requester",
            tk("tk-sys-1", "2031-02-02", None, "Access Review System", "QT-81000 review", "Brannoc Tull: acknowledge this review.", &[]),
            r("p3", "tk-sys-1", "Brannoc to acknowledge the review.", "acknowledge this review"),
            "2031-02-03",
            Some("Access Review System"),
        ),
        (
            "automated mail",
            mail_doc("em-sys-1", "2030-07-07", "Renewal", &[("Lockbox Notices <noreply@lockbox.example.org>", "2030-07-07T10:00:00Z", "Brannoc Tull: please confirm the renewal.")]),
            r("p4", "em-sys-1", "Brannoc to confirm the renewal.", "please confirm the renewal"),
            "2030-07-08",
            Some("Lockbox Notices <noreply@lockbox.example.org>"),
        ),
        (
            "near miss: the reader's own chat message",
            chat_doc("sl-own", "2030-03-03", &[("Tull, Brannoc <btull@example.com>", "2030-03-03T10:00:00Z", "I will draft the Pennant plan tomorrow.")]),
            r("p5", "sl-own", "Brannoc to draft the Pennant plan.", "I will draft the Pennant plan tomorrow."),
            "2030-03-04",
            None,
        ),
        (
            "near miss: a meeting summary",
            D {
                key: "ms-sync",
                date: "2030-03-03",
                body: "Source: meeting-summary\nSubject: Weekly sync\nFrom: Meeting Summary\nDate: 2030-03-03\n\nBrannoc to update the Ossory runbook.\n".into(),
            },
            r("p6", "ms-sync", "Brannoc to update the Ossory runbook.", "Brannoc to update the Ossory runbook."),
            "2030-03-04",
            None,
        ),
    ];
    let mut bad = Vec::new();
    for (name, d, rec, as_of, want) in cases {
        let id = rec.id;
        let w = world(&[d], &[rec]);
        let all = all_asks(&w, as_of);
        match all.get(id) {
            None => bad.push(format!("{name}: not listed")),
            Some(x) => {
                let got = x.get("asked_by").and_then(Value::as_str);
                if got != want {
                    bad.push(format!("{name}: asked_by {got:?}, want {want:?}"));
                }
            }
        }
    }
    let _ = json!(null);
    assert!(bad.is_empty(), "{bad:#?}");
}
