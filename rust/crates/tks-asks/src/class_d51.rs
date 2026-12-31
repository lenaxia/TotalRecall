//! D51 / D49 class tests, read through `commitments.asks` as the product does. Synthetic worlds: invented people, systems, tickets
//! and identities, years 2029-2031.
//!
//! - `class_resolved_item_closes_its_asks` (D51): an ask extracted from an item (a ticket, a mail, a chat thread) whose current status
//!   is closed (the header's `Status: Resolved / Closed / Done / Completed`, set after the ask and by `as_of`) is `done`, basis
//!   `item_resolved`, its `closure.at` (`done_at`) the resolution time and its `closure.status` the item's status. Resolved by the
//!   reader (by display name, `Last, First` or login), or by the reader's own ticket comment (`..., resolving it.`): every ask of the
//!   item, an escalated one too. Resolved by another person or by nobody named: only an ask about the item (its id, `this
//!   ticket`, `the attestation`). Near misses that stay open: `Pending`, `Investigating`, `Assigned`, `Reopened` (even after a message
//!   that said resolved), a resolving comment reopened later, a comment that only promises to resolve, a resolution after `as_of`,
//!   and the reader's own follow-up that is not about an item someone else resolved. Corpus growth: 0 and 30 unrelated documents.
//! - `class_asked_by_is_never_a_machine_identity` (D49): `asked_by` never shows a cloud resource name (`arn:...`), a bare UUID or
//!   hex token, a principal or chat-platform id or a service account: it shows the item's readable requester (the `From:` line, the
//!   group or queue, a display name kept from `Name <machine id>`), else "an automated system", never the ticket's assignee (a
//!   person or queue it was routed to). Near misses kept as written: a person's display name, a mail address, a login, a queue
//!   name, a name with digits.

#![allow(clippy::too_many_lines)] // tables of synthetic variants

use serde_json::{Map, Value};

use super::{D, R, all_asks, growth, r, world};

/// A ticket document: `head` are extra header lines (`Status: ...`), `comments` `(author, ts, text)` in time order.
fn tk(
    key: &'static str,
    date: &'static str,
    from: &str,
    subject: &str,
    head: &[&str],
    desc: &str,
    comments: &[(&str, &str, &str)],
) -> D {
    let c: Vec<String> = comments
        .iter()
        .map(|(a, ts, t)| format!("--- {a} @ {ts} (correspondence)\n{t}\n"))
        .collect();
    let h: String = head.iter().flat_map(|l| [*l, "\n"]).collect();
    D {
        key,
        date,
        body: format!(
            "Source: ticket\nId: {key}\nSubject: {subject}\nFrom: {from}\nDate: {date}\nAssignee: review-queue\n{h}\n{desc}\n\n{}\n",
            c.join("\n")
        ),
    }
}

fn mail(
    key: &'static str,
    date: &'static str,
    from: &str,
    subject: &str,
    head: &[&str],
    msgs: &[(&str, &str, &str)],
) -> D {
    let mut m: Vec<&(&str, &str, &str)> = msgs.iter().collect();
    m.sort_by(|a, b| b.1.cmp(a.1));
    let b: Vec<String> = m
        .iter()
        .map(|(a, ts, t)| format!("--- {a} @ {ts}\n{t}\n"))
        .collect();
    let h: String = head.iter().flat_map(|l| [*l, "\n"]).collect();
    D {
        key,
        date,
        body: format!(
            "Source: email\nSubject: {subject}\nFrom: {from}\nDate: {date}\n{h}\n{}\n",
            b.join("\n")
        ),
    }
}

fn chat(key: &'static str, date: &'static str, from: &str, head: &[&str], msgs: &[(&str, &str, &str)]) -> D {
    let b: Vec<String> = msgs
        .iter()
        .map(|(a, ts, t)| format!("--- {a} @ {ts}\n{t}\n"))
        .collect();
    let h: String = head.iter().flat_map(|l| [*l, "\n"]).collect();
    D {
        key,
        date,
        body: format!(
            "Source: slack\nId: {key}\nSubject: support thread\nFrom: {from}\nDate: {date}\nChannel: support-desk\n{h}\n{}\n",
            b.join("\n")
        ),
    }
}

/// One variant: documents, records, the record checked, the read date, and the expected closure (`Some((at, status))`: done
/// with basis `item_resolved`; `None`: not done).
struct Case {
    name: &'static str,
    docs: Vec<D>,
    recs: Vec<R>,
    id: &'static str,
    as_of: &'static str,
    want: Option<(&'static str, &'static str)>,
}

const OWNER_C: &str = "Tull, Brannoc <btull@example.com>";

fn cases() -> Vec<Case> {
    vec![
        Case {
            name: "ticket resolved by the reader (Last, First): an ask not about the item closes too",
            docs: vec![tk(
                "tk-wr5521",
                "2030-05-03",
                "Wrenfield Intake System",
                "WR-5521 transfer review",
                &[
                    "Status: Resolved",
                    "Resolved by: Tull, Brannoc",
                    "Resolved at: 2030-05-03T18:20:00Z",
                ],
                "Brannoc Tull: you are the approving manager for WR-5521. Please review the listed transfers and keep the details confidential.",
                &[],
            )],
            recs: vec![r(
                "a1",
                "tk-wr5521",
                "Brannoc to keep the details confidential.",
                "keep the details confidential",
            )],
            id: "a1",
            as_of: "2030-05-06",
            want: Some(("2030-05-03T18:20:00Z", "Resolved")),
        },
        Case {
            name: "ticket closed by the reader's login; the ask had escalated",
            docs: vec![tk(
                "tk-hx7731",
                "2031-02-12",
                "Halyard Compliance Bot",
                "HX-7731 attestation",
                &[
                    "Status: Closed",
                    "Resolved by: btull",
                    "Resolved at: 2031-02-12T21:05:00Z",
                ],
                "Brannoc Tull, please approve the attestation within 5 business days, or it will be reassigned to Oriel Vance.",
                &[(
                    "Halyard Compliance Bot",
                    "2031-02-10T09:00:00Z",
                    "HX-7731 has been reassigned to Oriel Vance.",
                )],
            )],
            recs: vec![r(
                "a2",
                "tk-hx7731",
                "Brannoc to approve the attestation.",
                "please approve the attestation within 5 business days",
            )],
            id: "a2",
            as_of: "2031-02-14",
            want: Some(("2031-02-12T21:05:00Z", "Closed")),
        },
        Case {
            name: "ticket with no status: the reader's own comment resolves it",
            docs: vec![tk(
                "tk-qt60218",
                "2029-11-20",
                "Access Review System",
                "QT-60218 access review",
                &[],
                "Brannoc Tull: review the group memberships in QT-60218.",
                &[(
                    OWNER_C,
                    "2029-11-20T22:40:00Z",
                    "Went through every membership with Elowen; resolving it.",
                )],
            )],
            recs: vec![r(
                "a3",
                "tk-qt60218",
                "Brannoc to review the group memberships.",
                "review the group memberships in QT-60218",
            )],
            id: "a3",
            as_of: "2029-11-25",
            want: Some(("2029-11-20T22:40:00", "resolved by comment")),
        },
        Case {
            name: "mail from a request tracker, Status Done by the reader's display name",
            docs: vec![mail(
                "em-rq3303",
                "2030-09-09",
                "Request Desk <desk@tracker.example.org>",
                "RQ-3303 badge renewal",
                &[
                    "Status: Done",
                    "Resolved by: Brannoc Tull",
                    "Resolved at: 2030-09-09T16:00:00Z",
                ],
                &[(
                    "Request Desk <desk@tracker.example.org>",
                    "2030-09-08T15:00:00Z",
                    "Brannoc Tull, please renew the badge for Tamsin Gale.",
                )],
            )],
            recs: vec![r(
                "a4",
                "em-rq3303",
                "Brannoc to renew the badge for Tamsin.",
                "please renew the badge for Tamsin Gale",
            )],
            id: "a4",
            as_of: "2030-09-12",
            want: Some(("2030-09-09T16:00:00Z", "Done")),
        },
        Case {
            name: "chat support thread resolved by another person; the ask names the request",
            docs: vec![chat(
                "sl-sup-71",
                "2031-06-02",
                "Vance, Oriel <ovance@example.com>",
                &[
                    "Status: Resolved",
                    "Resolved by: Vance, Oriel",
                    "Resolved at: 2031-06-02T19:30:00Z",
                ],
                &[(
                    "Vance, Oriel <ovance@example.com>",
                    "2031-06-02T17:00:00Z",
                    "Brannoc, can you confirm this request is fixed on your side?",
                )],
            )],
            recs: vec![r(
                "a5",
                "sl-sup-71",
                "Brannoc to confirm the request is fixed.",
                "can you confirm this request is fixed on your side?",
            )],
            id: "a5",
            as_of: "2031-06-04",
            want: Some(("2031-06-02T19:30:00Z", "Resolved")),
        },
        Case {
            name: "ticket done by another person; the ask names the ticket key",
            docs: vec![tk(
                "tk-pn4410",
                "2030-02-27",
                "Pennant Change Board",
                "PN-4410 schema change",
                &[
                    "Status: Done",
                    "Resolved by: Marr, Ysolde",
                    "Resolved at: 2030-02-27T01:15:00Z",
                ],
                "Brannoc Tull: sign off PN-4410 before the change window.",
                &[],
            )],
            recs: vec![r(
                "a6",
                "tk-pn4410",
                "Brannoc to sign off PN-4410.",
                "sign off PN-4410 before the change window",
            )],
            id: "a6",
            as_of: "2030-03-02",
            want: Some(("2030-02-27T01:15:00Z", "Done")),
        },
        Case {
            name: "ticket completed with no resolver named; the ask refers to the attestation",
            docs: vec![tk(
                "tk-ox0912",
                "2029-04-18",
                "Ossory Audit Robot",
                "OX-0912 yearly attestation",
                &["Status: Completed"],
                "Brannoc Tull: complete the attestation for the Ossory backups.",
                &[("Ossory Audit Robot", "2029-04-18T12:00:00Z", "Reminder sent.")],
            )],
            recs: vec![r(
                "a7",
                "tk-ox0912",
                "Brannoc to complete the attestation.",
                "complete the attestation for the Ossory backups",
            )],
            id: "a7",
            as_of: "2029-04-20",
            want: Some(("2029-04-18T12:00:00", "Completed")),
        },
        Case {
            name: "ticket updated after it was resolved (its date is the later update); the ask is in the description",
            docs: vec![tk(
                "tk-qt61007",
                "2030-11-14",
                "Access Review System",
                "QT-61007 access review",
                &[
                    "Created: 2030-11-02T17:00:00Z",
                    "Status: Resolved",
                    "Resolved by: Tull, Brannoc",
                    "Resolved at: 2030-11-12T19:10:00Z",
                ],
                "Brannoc Tull: acknowledge QT-61007 and review the listed memberships.",
                &[(
                    "Access Review System",
                    "2030-11-14T08:00:00Z",
                    "Survey sent to the approver.",
                )],
            )],
            recs: vec![r(
                "a8",
                "tk-qt61007",
                "Brannoc to review the listed memberships.",
                "review the listed memberships",
            )],
            id: "a8",
            as_of: "2030-11-16",
            want: Some(("2030-11-12T19:10:00Z", "Resolved")),
        },
        Case {
            name: "the reader's resolving comment, a later system comment dates the document",
            docs: vec![tk(
                "tk-hx9120",
                "2031-05-21",
                "Halyard Compliance Bot",
                "HX-9120 attestation",
                &["Created: 2031-05-11T16:00:00Z"],
                "Brannoc Tull: complete the HX-9120 attestation.",
                &[
                    (
                        OWNER_C,
                        "2031-05-19T20:15:00Z",
                        "Attestation filed with Oriel, nothing else is needed - resolving it.",
                    ),
                    (
                        "Halyard Compliance Bot",
                        "2031-05-21T08:00:00Z",
                        "Feedback survey sent.",
                    ),
                ],
            )],
            recs: vec![r(
                "a9",
                "tk-hx9120",
                "Brannoc to complete the attestation.",
                "complete the HX-9120 attestation",
            )],
            id: "a9",
            as_of: "2031-05-23",
            want: Some(("2031-05-19T20:15:00", "resolved by comment")),
        },
        Case {
            name: "near miss: resolved before the ask was made (a new ask in a later comment)",
            docs: vec![tk(
                "tk-pn4620",
                "2030-08-20",
                "Pennant Change Board",
                "PN-4620 schema change",
                &[
                    "Created: 2030-08-01T16:00:00Z",
                    "Status: Done",
                    "Resolved by: Tull, Brannoc",
                    "Resolved at: 2030-08-10T16:00:00Z",
                ],
                "Pennant schema change PN-4620.",
                &[(
                    "Marr, Ysolde <ymarr@example.com>",
                    "2030-08-19T16:00:00Z",
                    "Brannoc, could you send me the rollback notes for PN-4620?",
                )],
            )],
            recs: vec![r(
                "n9",
                "tk-pn4620",
                "Brannoc to send Ysolde the rollback notes for PN-4620.",
                "could you send me the rollback notes for PN-4620?",
            )],
            id: "n9",
            as_of: "2030-08-22",
            want: None,
        },
        // near misses
        Case {
            name: "near miss: Pending",
            docs: vec![tk(
                "tk-wr5602",
                "2030-05-08",
                "Wrenfield Intake System",
                "WR-5602 transfer review",
                &["Status: Pending", "Resolved by: Tull, Brannoc"],
                "Brannoc Tull: please review WR-5602.",
                &[],
            )],
            recs: vec![r(
                "n1",
                "tk-wr5602",
                "Brannoc to review WR-5602.",
                "please review WR-5602",
            )],
            id: "n1",
            as_of: "2030-05-10",
            want: None,
        },
        Case {
            name: "near miss: Investigating",
            docs: vec![tk(
                "tk-hx7790",
                "2031-03-01",
                "Halyard Compliance Bot",
                "HX-7790 attestation",
                &["Status: Investigating"],
                "Brannoc Tull, approve this attestation.",
                &[],
            )],
            recs: vec![r(
                "n2",
                "tk-hx7790",
                "Brannoc to approve the attestation.",
                "approve this attestation",
            )],
            id: "n2",
            as_of: "2031-03-03",
            want: None,
        },
        Case {
            name: "near miss: Assigned",
            docs: vec![mail(
                "em-rq3390",
                "2030-10-01",
                "Request Desk <desk@tracker.example.org>",
                "RQ-3390 laptop refresh",
                &["Status: Assigned"],
                &[(
                    "Request Desk <desk@tracker.example.org>",
                    "2030-10-01T15:00:00Z",
                    "Brannoc Tull, please approve the laptop refresh for this request.",
                )],
            )],
            recs: vec![r(
                "n3",
                "em-rq3390",
                "Brannoc to approve the laptop refresh.",
                "please approve the laptop refresh for this request",
            )],
            id: "n3",
            as_of: "2030-10-03",
            want: None,
        },
        Case {
            name: "near miss: Reopened after a message that said it was resolved",
            docs: vec![tk(
                "tk-qt60301",
                "2029-12-04",
                "Access Review System",
                "QT-60301 access review",
                &["Status: Reopened"],
                "Brannoc Tull: confirm the access review QT-60301.",
                &[
                    (
                        "Access Review System",
                        "2029-12-02T10:00:00Z",
                        "The access review was completed and we resolved the ticket.",
                    ),
                    (
                        "Access Review System",
                        "2029-12-04T10:00:00Z",
                        "New members were found.",
                    ),
                ],
            )],
            recs: vec![r(
                "n4",
                "tk-qt60301",
                "Brannoc to confirm the access review.",
                "confirm the access review QT-60301",
            )],
            id: "n4",
            as_of: "2029-12-06",
            want: None,
        },
        Case {
            name: "near miss: the reader's resolving comment, reopened later",
            docs: vec![tk(
                "tk-qt60455",
                "2030-01-15",
                "Access Review System",
                "QT-60455 access review",
                &[],
                "Brannoc Tull: review QT-60455.",
                &[
                    (
                        OWNER_C,
                        "2030-01-13T18:00:00Z",
                        "Checked with Tamsin, resolving it.",
                    ),
                    (
                        "Access Review System",
                        "2030-01-15T09:00:00Z",
                        "Reopened: two members changed.",
                    ),
                ],
            )],
            recs: vec![r(
                "n5",
                "tk-qt60455",
                "Brannoc to review QT-60455.",
                "review QT-60455",
            )],
            id: "n5",
            as_of: "2030-01-16",
            want: None,
        },
        Case {
            name: "near miss: a comment that only promises to resolve",
            docs: vec![tk(
                "tk-pn4499",
                "2030-03-20",
                "Pennant Change Board",
                "PN-4499 schema change",
                &[],
                "Brannoc Tull: sign off PN-4499.",
                &[(
                    OWNER_C,
                    "2030-03-20T17:00:00Z",
                    "I will close this ticket once Oriel confirms the window.",
                )],
            )],
            recs: vec![r(
                "n6",
                "tk-pn4499",
                "Brannoc to sign off PN-4499.",
                "sign off PN-4499",
            )],
            id: "n6",
            as_of: "2030-03-22",
            want: None,
        },
        Case {
            name: "near miss: resolved after as_of",
            docs: vec![tk(
                "tk-wr5700",
                "2030-06-01",
                "Wrenfield Intake System",
                "WR-5700 transfer review",
                &[
                    "Status: Resolved",
                    "Resolved by: Tull, Brannoc",
                    "Resolved at: 2030-06-10T18:00:00Z",
                ],
                "Brannoc Tull: review WR-5700.",
                &[],
            )],
            recs: vec![r(
                "n7",
                "tk-wr5700",
                "Brannoc to review WR-5700.",
                "review WR-5700",
            )],
            id: "n7",
            as_of: "2030-06-05",
            want: None,
        },
        Case {
            name: "near miss: resolved by another person, the reader's follow-up is about something else",
            docs: vec![tk(
                "tk-ox0988",
                "2029-08-08",
                "Ossory Audit Robot",
                "OX-0988 backup rotation audit",
                &[
                    "Status: Resolved",
                    "Resolved by: Rook, Caspian",
                    "Resolved at: 2029-08-08T20:00:00Z",
                ],
                "Caspian Rook closes the audit. Brannoc Tull: send Elowen the Saltreed onboarding checklist.",
                &[],
            )],
            recs: vec![r(
                "n8",
                "tk-ox0988",
                "Brannoc to send Elowen the Saltreed onboarding checklist.",
                "send Elowen the Saltreed onboarding checklist",
            )],
            id: "n8",
            as_of: "2029-08-10",
            want: None,
        },
    ]
}

#[test]
pub(super) fn class_resolved_item_closes_its_asks() {
    let mut bad: Vec<String> = Vec::new();
    for c in cases() {
        for n in [0usize, 30] {
            let (gd, gr) = growth(n);
            let mut docs = c.docs.clone();
            docs.extend(gd);
            let mut recs = c.recs.clone();
            recs.extend(gr);
            let w = world(&docs, &recs);
            let all: Map<String, Value> = all_asks(&w, c.as_of);
            let Some(x) = all.get(c.id) else {
                bad.push(format!("{} (+{n}): ask {} not listed", c.name, c.id));
                continue;
            };
            let got_band = x["band"].as_str().unwrap_or("");
            let cl = &x["closure"];
            let s = |k: &str| cl.get(k).and_then(Value::as_str);
            match c.want {
                Some((at, status)) => {
                    // the escalated variant: the ask had escalated before it was resolved
                    if c.id == "a2" && !x.get("escalated").is_some_and(Value::is_object) {
                        bad.push(format!("{} (+{n}): not escalated: {x}", c.name));
                    }
                    if got_band != "done"
                        || s("basis") != Some("item_resolved")
                        || s("at") != Some(at)
                        || s("status") != Some(status)
                    {
                        bad.push(format!(
                            "{} (+{n}): band {got_band}, closure {cl}; want done item_resolved at {at} status {status}",
                            c.name
                        ));
                    }
                }
                None => {
                    if got_band == "done" {
                        bad.push(format!("{} (+{n}): done, closure {cl}; want open", c.name));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
pub(super) fn class_asked_by_is_never_a_machine_identity() {
    // every shape, as the `From:` of a ticket a system opened (no requester, no group, assigned to the reader)
    const AUTOMATED_SYSTEM: &str = "an automated system";
    let machine = [
        "arn:cloudco:session::4471:assumed-role/IntakeRunner/9f3c2a71b04e4d1e8a55c0ffee12ab34",
        "arn:example:iam::0099:role/ReviewRobot",
        "arn:cloudco-gov:queue:north-9:4471:intake",
        "3f9b2c4e-1a7d-4e2b-9c61-0d5a8e7f1b23",
        "3f9b2c4e1a7d4e2b9c610d5a8e7f1b23",
        "principal/3f9b2c4e-1a7d-4e2b-9c61-0d5a8e7f1b23",
        "AROAZQ7K2M4N6P8R0T2V",
        "B07Q4LX9ZK",
        "system:serviceaccount:intake:review-runner",
        "3f9b2c4e-1a7d-4e2b-9c61-0d5a8e7f1b23@robots.example.org",
    ];
    let readable_shapes = [
        ("Pike, Dana <dpike@example.com>", "Pike, Dana <dpike@example.com>"),
        (
            "Brisklane Notices <noreply@brisklane.example.org>",
            "Brisklane Notices <noreply@brisklane.example.org>",
        ),
        ("dokwelu", "dokwelu"),
        ("access-review-queue", "access-review-queue"),
        ("Elowen Fyfe", "Elowen Fyfe"),
        ("ovance@example.com", "ovance@example.com"),
        ("Desk 7 Support", "Desk 7 Support"),
        (
            "Review Robot <3f9b2c4e-1a7d-4e2b-9c61-0d5a8e7f1b23@robots.example.org>",
            "Review Robot",
        ),
    ];
    let mut bad: Vec<String> = Vec::new();
    let shapes: Vec<(&str, &str)> = machine
        .iter()
        .map(|m| (*m, AUTOMATED_SYSTEM))
        .chain(readable_shapes.iter().copied())
        .collect();
    let keys: [&'static str; 18] = [
        "tk-sh-00", "tk-sh-01", "tk-sh-02", "tk-sh-03", "tk-sh-04", "tk-sh-05", "tk-sh-06", "tk-sh-07",
        "tk-sh-08", "tk-sh-09", "tk-sh-10", "tk-sh-11", "tk-sh-12", "tk-sh-13", "tk-sh-14", "tk-sh-15",
        "tk-sh-16", "tk-sh-17",
    ];
    let dates = ["2029-02-11", "2030-06-17", "2031-09-23"];
    let mut docs = Vec::new();
    let mut recs = Vec::new();
    for (i, (from, _)) in shapes.iter().enumerate() {
        let id = format!("SH-{}", 1200 + i * 7);
        let mut d = tk(
            keys[i],
            dates[i % 3],
            from,
            &format!("{id} access check"),
            &[],
            &format!("Brannoc Tull: acknowledge access check {id}."),
            &[],
        );
        d.body = d.body.replace("Assignee: review-queue\n", "Assignee: btull\n");
        docs.push(d);
        recs.push(r(
            keys[i],
            keys[i],
            &format!("Brannoc to acknowledge access check {id}."),
            &format!("acknowledge access check {id}"),
        ));
    }
    let w = world(&docs, &recs);
    let all = all_asks(&w, "2031-10-01");
    for (i, (from, want)) in shapes.iter().enumerate() {
        let got = all
            .get(keys[i])
            .and_then(|x| x.get("asked_by"))
            .and_then(Value::as_str);
        if got != Some(*want) {
            bad.push(format!("From: {from}: asked_by {got:?}, want {want:?}"));
        }
    }
    // through the view: (variant, doc, record, as_of, asked_by expected)
    let arn = "arn:cloudco:session::4471:assumed-role/IntakeRunner/9f3c2a71b04e4d1e8a55c0ffee12ab34";
    let tkd = |key: &'static str, date: &'static str, from: &str, head: &[&str]| {
        tk(
            key,
            date,
            from,
            "WR-8810 transfer review",
            head,
            "Brannoc Tull: acknowledge WR-8810 and review the listed transfers.",
            &[],
        )
    };
    let views: Vec<(&str, D, R, &str, Option<&str>)> = vec![
        (
            "ticket from a role name, its group as written",
            tkd("tk-wr8810", "2030-07-01", arn, &["Group: transfer-review-queue"]),
            r(
                "q1",
                "tk-wr8810",
                "Brannoc to acknowledge WR-8810.",
                "acknowledge WR-8810",
            ),
            "2030-07-02",
            Some("transfer-review-queue"),
        ),
        (
            "ticket from a role name, requester a role name, no group: an automated system",
            {
                let mut d = tkd("tk-wr8811", "2031-01-05", arn, &[]);
                d.body = d
                    .body
                    .replace(
                        &format!("From: {arn}\n"),
                        &format!("From: {arn} (requester: {arn})\n"),
                    )
                    .replace("Assignee: review-queue\n", "Assignee: btull\n");
                d
            },
            r(
                "q2",
                "tk-wr8811",
                "Brannoc to acknowledge WR-8810.",
                "acknowledge WR-8810",
            ),
            "2031-01-06",
            Some(AUTOMATED_SYSTEM),
        ),
        (
            "near miss: ticket from a UUID principal, assigned to a queue or person: never the assignee",
            tkd(
                "tk-wr8812",
                "2029-03-03",
                "3f9b2c4e-1a7d-4e2b-9c61-0d5a8e7f1b23",
                &[],
            ),
            r(
                "q3",
                "tk-wr8812",
                "Brannoc to acknowledge WR-8810.",
                "acknowledge WR-8810",
            ),
            "2029-03-04",
            Some(AUTOMATED_SYSTEM),
        ),
        (
            "mail from a display name with a machine address",
            mail(
                "em-rb-1",
                "2030-08-08",
                "Review Robot <3f9b2c4e-1a7d-4e2b-9c61-0d5a8e7f1b23@robots.example.org>",
                "Renewal",
                &[],
                &[(
                    "Review Robot <3f9b2c4e-1a7d-4e2b-9c61-0d5a8e7f1b23@robots.example.org>",
                    "2030-08-08T10:00:00Z",
                    "Brannoc Tull: please confirm the renewal.",
                )],
            ),
            r(
                "q4",
                "em-rb-1",
                "Brannoc to confirm the renewal.",
                "please confirm the renewal",
            ),
            "2030-08-09",
            Some("Review Robot"),
        ),
        (
            "stored stated_by is a role name: the ticket's From: (a system name)",
            tk(
                "tk-hx8900",
                "2031-04-04",
                "Halyard Compliance Bot",
                "HX-8900 attestation",
                &[],
                "Brannoc Tull, approve the attestation.",
                &[],
            ),
            R {
                stated_by: Some(arn),
                ..r(
                    "q5",
                    "tk-hx8900",
                    "Brannoc to approve the attestation.",
                    "approve the attestation",
                )
            },
            "2031-04-05",
            Some("Halyard Compliance Bot"),
        ),
        (
            "chat message from a bot id, the conversation's From: the bot's display name",
            chat(
                "sl-bot-4",
                "2029-10-10",
                "Pipeline Helper",
                &[],
                &[(
                    "B07Q4LX9ZK",
                    "2029-10-10T08:00:00Z",
                    "Brannoc Tull, please approve the Tidewell deployment.",
                )],
            ),
            r(
                "q6",
                "sl-bot-4",
                "Brannoc to approve the Tidewell deployment.",
                "please approve the Tidewell deployment",
            ),
            "2029-10-11",
            Some("Pipeline Helper"),
        ),
        (
            "near miss: a person's stated_by is kept",
            tk(
                "tk-hx8901",
                "2030-12-12",
                "Halyard Compliance Bot",
                "HX-8901 attestation",
                &[],
                "Brannoc Tull, approve the attestation.",
                &[],
            ),
            R {
                stated_by: Some("Vance, Oriel"),
                ..r(
                    "q7",
                    "tk-hx8901",
                    "Brannoc to approve the attestation.",
                    "approve the attestation",
                )
            },
            "2030-12-13",
            Some("Vance, Oriel"),
        ),
        (
            "near miss: a mail sender's name and address are kept",
            mail(
                "em-ls-2",
                "2030-07-07",
                "Lockbox Notices <noreply@lockbox.example.org>",
                "Renewal",
                &[],
                &[(
                    "Lockbox Notices <noreply@lockbox.example.org>",
                    "2030-07-07T10:00:00Z",
                    "Brannoc Tull: please confirm the renewal.",
                )],
            ),
            r(
                "q8",
                "em-ls-2",
                "Brannoc to confirm the renewal.",
                "please confirm the renewal",
            ),
            "2030-07-08",
            Some("Lockbox Notices <noreply@lockbox.example.org>"),
        ),
    ];
    for (name, d, rec, as_of, want) in views {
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
    assert!(bad.is_empty(), "{bad:#?}");
}
