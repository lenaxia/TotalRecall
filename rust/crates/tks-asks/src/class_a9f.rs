//! Class tests of a9-fix A9F-1..A9F-3 (blind audit #9 `my_asks` S001-S003 are DEV): an ask kept by a later item that no earlier rule
//! read. Synthetic worlds (invented people and products, years 2029-2031) read through `commitments.asks` as the product does;
//! near-misses for each class; corpus-growth variants x 0 / 30 unrelated documents.
//!
//! - `class_a9f_arrival_ask_settles_with_its_appointment` (A9F-1): `let me know when you are here`, `ping me when you come down`,
//!   `text me on arrival`, the reader's own `I'll ping you when I'm downstairs`, in a DM, a group chat and a mail, settled by the
//!   appointment of the same document stored done or of a past day. Near-misses: no appointment, an appointment still ahead, an
//!   appointment of another day, a non-arrival `when you are done`, `when you get a chance`.
//! - `class_a9f_time_promise_kept_by_a_named_time` (A9F-2): `Will let you know when I'll be by`, `I'll tell you what time works`,
//!   `will confirm which day I can come`, kept by the reader's later message with a clock time, a day or a time from now, in the same
//!   document or the next day's document of the DM. Near-misses: a promise of news (`when it's merged`), a deferral (`I'll know more
//!   tomorrow`), the time named by the other person, a channel of several people, a finished report with a time, a time before the
//!   promise.
//! - `class_a9f_promised_document_sent_closes_promise` (A9F-3): a promise to send or get a document kept by a later mail of the
//!   reader whose subject carries a document of the same kind and names the person (login, full name or `To:`), an empty body
//!   included, or by a DM message that hands it over; also a stored-done promise XD-2 would reopen. Near-misses: another kind, other
//!   qualifier words, another person, a mail from the person, a mail before the promise, a title that asks for it, a progress note.

#![allow(clippy::too_many_lines)] // tables of synthetic variants

use super::xd_cases::{CR, ME, YS, band_basis, chat, mail, with_growth};
use super::{D, R, r};
use crate::followthrough::{DocKind, arrival_ask, carries, delivery, informs_time, states_time};

const OV: &str = "Vance, Oriel <ovance@example.com>";

/// A mail the reader wrote (`To:` optional), messages `(author, timestamp, text)`.
fn rmail(
    key: &'static str,
    date: &'static str,
    subject: &str,
    to: Option<&str>,
    msgs: &[(&str, &str, &str)],
) -> D {
    let body: Vec<String> = msgs
        .iter()
        .map(|(a, ts, t)| format!("--- {a} @ {ts}\n{t}\n"))
        .collect();
    let to = to.map(|t| format!("To: {t}\n")).unwrap_or_default();
    D {
        key,
        date,
        body: format!(
            "Source: email\nSubject: {subject}\nFrom: {ME}\n{to}Date: {date}\n\n{}\n",
            body.join("\n")
        ),
    }
}

fn dm(key: &'static str, date: &'static str, msgs: &[(&str, &str, &str)]) -> D {
    chat(key, date, "DM with Ysolde Marr", "D08YSOLDE", msgs)
}

#[test]
pub(super) fn class_a9f_arrival_ask_settles_with_its_appointment() {
    for (s, want) in [
        (
            "Please ping me when you are here. Im at the 4th floor desks and i can walk over.",
            true,
        ),
        ("Please ping me when you come down to the lobby.", true),
        ("Text me on arrival and I'll meet you at the door.", true),
        ("I'll ping you when I'm downstairs.", true),
        ("Let us know once you get in, we're at the back table.", true),
        ("call me as soon as you arrive at the lobby", true),
        ("Please let me know when you are done with the review.", false),
        ("ping me when you get a chance", false),
        ("let me know when you are back from leave", false),
        ("Let me know when you're free to chat.", false),
        ("I'll be there at 3.", false),
    ] {
        assert_eq!(arrival_ask(s), want, "{s}");
    }
    let ys = |x: R| R {
        stated_by: Some("Marr, Ysolde"),
        ..x
    };
    let meet =
        |id: &'static str, key: &'static str, status: &'static str, due: &'static str, kind: &'static str| {
            R {
                kind,
                status,
                due: Some(due),
                ..r(
                    id,
                    key,
                    &format!("Brannoc Tull and Ysolde Marr agreed to meet in the office at 2:00 on {due}."),
                    "Let's meet at 2:00 then.",
                )
            }
        };
    let ask = |key: &'static str, quote: &str| {
        ys(r(
            "a",
            key,
            &format!("Ysolde Marr asked Brannoc Tull: {quote}"),
            quote,
        ))
    };
    let here = "Please let me know when you are here. I'm on the 3rd floor and will come down.";
    let conv = |key: &'static str, date: &'static str, line: &str| {
        dm(
            key,
            date,
            &[
                (ME, "17:10", "Can you meet in the office today?"),
                (YS, "17:12", "Yes"),
                (ME, "17:13", "Let's meet at 2:00 then."),
                (YS, "18:40", line),
            ],
        )
    };
    // (variant, documents, records, as_of, expected band, expected basis)
    type Case = (
        &'static str,
        Vec<D>,
        Vec<R>,
        &'static str,
        &'static str,
        &'static str,
    );
    let mut cases: Vec<Case> = vec![
        (
            "DM, the meeting stored done",
            vec![conv("c1", "2030-05-14", here)],
            vec![
                ask("c1", here),
                meet("m", "c1", "done", "2030-05-14", "milestone"),
            ],
            "2030-05-14",
            "done",
            "appointment_done",
        ),
        (
            "DM, the meeting's day is past",
            vec![conv("c1", "2030-05-14", here)],
            vec![
                ask("c1", here),
                meet("m", "c1", "planned", "2030-05-14", "milestone"),
            ],
            "2030-05-16",
            "done",
            "appointment_past",
        ),
        (
            "come down, an event of the meeting",
            vec![conv(
                "c2",
                "2029-11-07",
                "Please ping me when you come down to the lobby.",
            )],
            vec![
                ask("c2", "Please ping me when you come down to the lobby."),
                meet("m", "c2", "done", "2029-11-07", "event"),
            ],
            "2029-11-07",
            "done",
            "appointment_done",
        ),
        (
            "on arrival, the meeting as an action, past",
            vec![conv(
                "c3",
                "2031-02-03",
                "Text me on arrival and I'll meet you at the door.",
            )],
            vec![
                ask("c3", "Text me on arrival and I'll meet you at the door."),
                meet("m", "c3", "open", "2031-02-03", "action"),
            ],
            "2031-02-05",
            "done",
            "appointment_past",
        ),
    ];
    // the reader's own arrival promise in a group chat
    let own = "I'll ping you when I'm downstairs.";
    cases.push((
        "the reader's own, group chat",
        vec![chat(
            "g1",
            "2030-08-21",
            "#pennant-offsite",
            "C08PENNANT",
            &[
                (
                    YS,
                    "16:00",
                    "Let's meet in the lobby at noon for the Pennant offsite.",
                ),
                (CR, "16:02", "works"),
                (ME, "16:05", own),
            ],
        )],
        vec![
            r(
                "a",
                "g1",
                "Brannoc Tull will ping the group when he is downstairs.",
                own,
            ),
            R {
                stated_by: Some("Marr, Ysolde"),
                ..meet("m", "g1", "done", "2030-08-21", "milestone")
            },
        ],
        "2030-08-21",
        "done",
        "appointment_done",
    ));
    // a mail
    let mail_line = "Please let me know once you arrive at reception.";
    cases.push((
        "a mail",
        vec![mail(
            "e1",
            "2030-03-11",
            "Saltreed onsite",
            &[
                (
                    ME,
                    "2030-03-11T15:00:00Z",
                    "Can we meet at your office at 3pm today?",
                ),
                (
                    YS,
                    "2030-03-11T15:20:00Z",
                    &format!("Sure, 3pm works. {mail_line}"),
                ),
            ],
        )],
        vec![
            ask("e1", mail_line),
            meet("m", "e1", "done", "2030-03-11", "milestone"),
        ],
        "2030-03-12",
        "done",
        "appointment_done",
    ));
    // near-misses
    cases.push((
        "no appointment record",
        vec![conv("c1", "2030-05-14", here)],
        vec![ask("c1", here)],
        "2030-05-16",
        "undated",
        "",
    ));
    cases.push((
        "the appointment still ahead today",
        vec![conv("c1", "2030-05-14", here)],
        vec![
            ask("c1", here),
            meet("m", "c1", "planned", "2030-05-14", "milestone"),
        ],
        "2030-05-14",
        "undated",
        "",
    ));
    cases.push((
        "an appointment of another day",
        vec![conv("c1", "2030-05-14", here)],
        vec![
            ask("c1", here),
            meet("m", "c1", "done", "2030-05-12", "milestone"),
        ],
        "2030-05-16",
        "undated",
        "",
    ));
    let not_arrival = "Please let me know when you are done with the Pennant review.";
    cases.push((
        "not an arrival",
        vec![conv("c1", "2030-05-14", not_arrival)],
        vec![
            ask("c1", not_arrival),
            meet("m", "c1", "done", "2030-05-14", "milestone"),
        ],
        "2030-05-16",
        "undated",
        "",
    ));
    let chance = "ping me when you get a chance about the Pennant notes";
    cases.push((
        "when you get a chance",
        vec![conv("c1", "2030-05-14", chance)],
        vec![
            ask("c1", chance),
            meet("m", "c1", "done", "2030-05-14", "milestone"),
        ],
        "2030-05-16",
        "undated",
        "",
    ));
    let mut checked = 0;
    for (name, docs, recs, as_of, band, basis) in cases {
        for grow in [0usize, 30] {
            let w = with_growth(&docs, &recs, grow);
            let got = band_basis(&w, as_of, "a");
            assert_eq!(
                (got.0.as_str(), got.1.as_str()),
                (band, basis),
                "{name} (+{grow})"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 22);
}

#[test]
pub(super) fn class_a9f_time_promise_kept_by_a_named_time() {
    for (s, want) in [
        ("Will let you know when I'll be by.", true),
        ("I'll tell you what time works tomorrow", true),
        ("will confirm which day I can come", true),
        ("I'll let you know when we can meet", true),
        ("I'll let you know what time I'll land", true),
        ("I'll let you know when it's merged", false),
        ("I'll let you know if anything changes", false),
        ("Will let you know.", false),
    ] {
        assert_eq!(informs_time(s), want, "{s}");
    }
    for (s, want) in [
        ("Can you be in the office by 3:15?", true),
        ("I meant 1:30.", true),
        ("Let's do 10am", true),
        ("Thursday works for me", true),
        ("how about in 30 minutes?", true),
        ("Landing at 6:40 pm", true),
        ("I'll know more tomorrow", false),
        ("The deploy finished at 3:30", false),
        ("ok sounds good", false),
        ("not sure yet, maybe later", false),
    ] {
        assert_eq!(states_time(s), want, "{s}");
    }
    let own = |key: &'static str, quote: &str| r("a", key, &format!("Brannoc Tull promised: {quote}"), quote);
    let conv = |key: &'static str, date: &'static str, promise: &str, later: &[(&str, &str, &str)]| {
        let mut m: Vec<(&str, &str, &str)> = vec![
            (YS, "16:00", "Hi, any news on the Quillfeather handover?"),
            (ME, "16:10", promise),
            (YS, "16:12", "Thank you, yes please let me know."),
        ];
        m.extend_from_slice(later);
        dm(key, date, &m)
    };
    type Case = (&'static str, Vec<D>, Vec<R>, &'static str, &'static str);
    let p1 = "keys picked up. the room is booked. Will let you know when I'll be by.";
    let mut cases: Vec<Case> = vec![
        (
            "a clock time in a question",
            vec![conv(
                "c1",
                "2030-05-14",
                p1,
                &[
                    (ME, "19:56", "Hi. Can you be in the office by 3:15?"),
                    (YS, "19:57", "Yes"),
                ],
            )],
            vec![own("c1", p1)],
            "done",
            "told_time",
        ),
        (
            "the corrected time after other talk",
            vec![conv(
                "c1",
                "2030-05-14",
                p1,
                &[
                    (YS, "18:00", "Thanks for taking the time."),
                    (ME, "19:58", "Oh sorry, I meant 1:30."),
                    (YS, "19:59", "Yes sure"),
                ],
            )],
            vec![own("c1", p1)],
            "done",
            "told_time",
        ),
    ];
    let p2 = "I'll tell you what time works tomorrow";
    cases.push((
        "the next day's DM, a clock time",
        vec![
            conv("c2", "2029-10-02", p2, &[]),
            dm(
                "c3",
                "2029-10-03",
                &[(ME, "15:00", "Let's do 10am at the Marrowgate desk")],
            ),
        ],
        vec![own("c2", p2)],
        "done",
        "told_time",
    ));
    let p3 = "will confirm which day I can come";
    cases.push((
        "a weekday",
        vec![conv(
            "c4",
            "2031-01-20",
            p3,
            &[(ME, "20:00", "Thursday works for me")],
        )],
        vec![own("c4", p3)],
        "done",
        "told_time",
    ));
    let p4 = "I'll let you know when we can meet";
    cases.push((
        "a time from now",
        vec![conv(
            "c5",
            "2030-07-09",
            p4,
            &[(ME, "21:30", "how about in 30 minutes?")],
        )],
        vec![own("c5", p4)],
        "done",
        "told_time",
    ));
    let p5 = "I'll let you know what time I'll land";
    cases.push((
        "am / pm",
        vec![conv(
            "c6",
            "2030-12-01",
            p5,
            &[(ME, "22:00", "Landing at 6:40 pm, see you at arrivals")],
        )],
        vec![own("c6", p5)],
        "done",
        "told_time",
    ));
    // near-misses
    let n1 = "I'll let you know when it's merged";
    cases.push((
        "news of an event, not a time",
        vec![conv(
            "c7",
            "2030-05-14",
            n1,
            &[(ME, "19:00", "merging at 3:30 after the review")],
        )],
        vec![own("c7", n1)],
        "undated",
        "",
    ));
    cases.push((
        "a deferral",
        vec![conv(
            "c1",
            "2030-05-14",
            p1,
            &[(ME, "19:00", "I'll know more tomorrow")],
        )],
        vec![own("c1", p1)],
        "undated",
        "",
    ));
    cases.push((
        "the other person names the time",
        vec![conv(
            "c1",
            "2030-05-14",
            p1,
            &[(YS, "19:00", "I can be there at 3:15")],
        )],
        vec![own("c1", p1)],
        "undated",
        "",
    ));
    cases.push((
        "a channel of several people",
        vec![chat(
            "g1",
            "2030-05-14",
            "#quillfeather",
            "C08QUILL",
            &[
                (YS, "16:00", "any news on the Quillfeather handover?"),
                (ME, "16:10", p1),
                (CR, "16:30", "I'll be around too"),
                (ME, "19:56", "Caspian, can you be in by 3:15?"),
            ],
        )],
        vec![own("g1", p1)],
        "undated",
        "",
    ));
    cases.push((
        "a finished report with a time",
        vec![conv(
            "c1",
            "2030-05-14",
            p1,
            &[(ME, "19:00", "The deploy finished at 3:30")],
        )],
        vec![own("c1", p1)],
        "undated",
        "",
    ));
    cases.push((
        "a time before the promise",
        vec![dm(
            "c1",
            "2030-05-14",
            &[
                (ME, "15:00", "the review is at 11:00"),
                (YS, "16:00", "any news?"),
                (ME, "16:10", p1),
            ],
        )],
        vec![own("c1", p1)],
        "undated",
        "",
    ));
    let mut checked = 0;
    for (name, docs, recs, band, basis) in cases {
        for grow in [0usize, 30] {
            let w = with_growth(&docs, &recs, grow);
            let as_of = docs.iter().map(|d| d.date).max().unwrap_or("2030-01-01");
            let got = band_basis(&w, as_of, "a");
            assert_eq!(
                (got.0.as_str(), got.1.as_str()),
                (band, basis),
                "{name} (+{grow})"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 24);
}

#[test]
pub(super) fn class_a9f_promised_document_sent_closes_promise() {
    let none = std::collections::BTreeSet::new;
    assert_eq!(
        delivery("I will be able to get the doc over to you today or tomorrow I think."),
        Some((DocKind::Doc, none()))
    );
    assert_eq!(
        delivery("I'll send you the budget deck by Friday").map(|d| d.0),
        Some(DocKind::Deck)
    );
    assert_eq!(delivery("I'll send you a note when it's done"), None);
    assert_eq!(delivery("will review the Pennant doc"), None);
    let quals = |q: &str| delivery(q).unwrap().1;
    assert!(carries(
        "Budget deck - Q2 2030",
        DocKind::Deck,
        &quals("send you the budget deck")
    ));
    assert!(!carries(
        "Roadmap deck - Q2 2030",
        DocKind::Deck,
        &quals("send you the budget deck")
    ));
    assert!(!carries(
        "Budget spreadsheet",
        DocKind::Deck,
        &quals("send you the budget deck")
    ));
    assert!(!carries(
        "Reminder: budget deck",
        DocKind::Deck,
        &quals("send you the budget deck")
    ));
    assert!(!carries(
        "Need the budget deck?",
        DocKind::Deck,
        &quals("send you the budget deck")
    ));
    assert!(carries(
        "Performance review decision doc for ymarr",
        DocKind::Doc,
        &none()
    ));

    let p1 = "I will be able to get the doc over to you today or tomorrow I think.";
    let promise = |key: &'static str, date: &'static str, quote: &str, later: &[(&str, &str, &str)]| {
        let mut m: Vec<(&str, &str, &str)> = vec![
            (
                YS,
                "17:45",
                "Hi, sorry to bother you. Is there any update for me?",
            ),
            (ME, "18:33", quote),
        ];
        m.extend_from_slice(later);
        dm(key, date, &m)
    };
    let own = |key: &'static str, quote: &str, status: &'static str| R {
        status,
        due: Some("2030-09-15"),
        ..r("a", key, &format!("Brannoc Tull committed: {quote}"), quote)
    };
    let empty = "(no body text)";
    type Case = (&'static str, Vec<D>, Vec<R>, &'static str, &'static str);
    let mut cases: Vec<Case> = vec![(
        "an empty-body mail naming the login",
        vec![
            promise("c1", "2030-09-14", p1, &[]),
            rmail(
                "e1",
                "2030-09-15",
                "Performance review decision doc for ymarr",
                None,
                &[(ME, "2030-09-15T21:47:23Z", empty)],
            ),
        ],
        vec![own("c1", p1, "open")],
        "done",
        "doc_sent",
    )];
    let p2 = "I'll send you the budget deck by Friday";
    cases.push((
        "To: the person, a qualified deck",
        vec![
            promise("c2", "2030-09-14", p2, &[]),
            rmail(
                "e2",
                "2030-09-15",
                "Budget deck - Q3 2030",
                Some("Marr, Ysolde <ymarr@example.com>"),
                &[(ME, "2030-09-15T22:00:00Z", "Attached, comments welcome.")],
            ),
        ],
        vec![own("c2", p2, "open")],
        "done",
        "doc_sent",
    ));
    let p3 = "will share the onboarding spreadsheet tomorrow";
    cases.push((
        "the next day's DM hands it over",
        vec![
            promise("c3", "2030-09-14", p3, &[]),
            dm(
                "c4",
                "2030-09-15",
                &[(
                    ME,
                    "15:00",
                    "here's the onboarding sheet: https://sheets.example.com/abc123",
                )],
            ),
        ],
        vec![own("c3", p3, "open")],
        "done",
        "doc_sent",
    ));
    let p4 = "I'll get you the signed form today";
    cases.push((
        "the full name in the subject, a mail promise",
        vec![
            rmail(
                "e3",
                "2029-04-02",
                "Re: Ossory access",
                None,
                &[
                    (YS, "2029-04-02T09:00:00Z", "Can you send the access form?"),
                    (ME, "2029-04-02T09:30:00Z", p4),
                ],
            ),
            rmail(
                "e4",
                "2029-04-02",
                "Signed access form for Ysolde Marr",
                None,
                &[(ME, "2029-04-02T16:00:00Z", empty)],
            ),
        ],
        vec![R {
            due: Some("2029-04-02"),
            ..own("e3", p4, "open")
        }],
        "done",
        "doc_sent",
    ));
    let p5 = "I'll forward the incident report to you this afternoon";
    cases.push((
        "a forwarded report",
        vec![
            promise("c5", "2031-06-10", p5, &[]),
            rmail(
                "e5",
                "2031-06-10",
                "Fwd: Pennant incident report",
                Some("ymarr@example.com"),
                &[(ME, "2031-06-10T23:00:00Z", "fyi")],
            ),
        ],
        vec![R {
            due: Some("2031-06-10"),
            ..own("c5", p5, "open")
        }],
        "done",
        "doc_sent",
    ));
    cases.push((
        "stored done, a wait reported, then the mail",
        vec![
            promise(
                "c1",
                "2030-09-14",
                p1,
                &[(
                    ME,
                    "19:06",
                    "ok the doc is submitted and now waiting on 2 sign-offs",
                )],
            ),
            rmail(
                "e1",
                "2030-09-15",
                "Performance review decision doc for ymarr",
                None,
                &[(ME, "2030-09-15T21:47:23Z", empty)],
            ),
        ],
        vec![own("c1", p1, "done")],
        "done",
        "",
    ));
    // near-misses
    let later_mail = |key: &'static str, date: &'static str, subject: &str, to: Option<&str>| {
        rmail(
            key,
            date,
            subject,
            to,
            &[(ME, &*format!("{date}T21:00:00Z"), empty)],
        )
    };
    for (name, docs) in [
        (
            "another kind",
            vec![
                promise("c2", "2030-09-14", p2, &[]),
                later_mail(
                    "e2",
                    "2030-09-15",
                    "Budget spreadsheet - Q3 2030",
                    Some("ymarr@example.com"),
                ),
            ],
        ),
        (
            "other qualifier words",
            vec![
                promise("c2", "2030-09-14", p2, &[]),
                later_mail(
                    "e2",
                    "2030-09-15",
                    "Roadmap deck - Q3 2030",
                    Some("ymarr@example.com"),
                ),
            ],
        ),
        (
            "another person",
            vec![
                promise("c2", "2030-09-14", p2, &[]),
                later_mail(
                    "e2",
                    "2030-09-15",
                    "Budget deck for crook",
                    Some("Rook, Caspian <crook@example.com>"),
                ),
            ],
        ),
        (
            "a title that asks for it",
            vec![
                promise("c2", "2030-09-14", p2, &[]),
                later_mail("e2", "2030-09-15", "Reminder: budget deck for ymarr", None),
            ],
        ),
        (
            "a mail before the promise",
            vec![
                promise("c2", "2030-09-14", p2, &[]),
                later_mail("e2", "2030-09-13", "Budget deck for ymarr", None),
            ],
        ),
        (
            "a progress note in the DM",
            vec![
                promise("c2", "2030-09-14", p2, &[]),
                dm(
                    "c4",
                    "2030-09-15",
                    &[(ME, "15:00", "still working on the budget deck, almost there")],
                ),
            ],
        ),
    ] {
        // a progress note about the item is the reader's follow-up (AC-8 `answered`), as before
        let (band, basis) = if name == "a progress note in the DM" {
            ("answered", "reader_message")
        } else {
            ("due_soon", "")
        };
        cases.push((name, docs, vec![own("c2", p2, "open")], band, basis));
    }
    cases.push((
        "a mail from the person",
        vec![promise("c2", "2030-09-14", p2, &[]), {
            let mut d = later_mail("e2", "2030-09-15", "Budget deck for btull", None);
            d.body = d.body.replace(&format!("--- {ME}"), &format!("--- {YS}"));
            d
        }],
        vec![own("c2", p2, "open")],
        "due_soon",
        "",
    ));
    // the same person's other chat (Oriel) is no conversation with Ysolde
    cases.push((
        "handed over to someone else",
        vec![
            promise("c2", "2030-09-14", p2, &[]),
            chat(
                "c9",
                "2030-09-15",
                "DM with Oriel Vance",
                "D08ORIEL",
                &[
                    (OV, "14:00", "hi"),
                    (ME, "15:00", "here's the budget deck: https://x.example.com/d"),
                ],
            ),
        ],
        vec![own("c2", p2, "open")],
        "due_soon",
        "",
    ));
    let mut checked = 0;
    for (name, docs, recs, band, basis) in cases {
        for grow in [0usize, 30] {
            let w = with_growth(&docs, &recs, grow);
            // the day after the promise's own documents (the 2029 and 2031 variants have their own days)
            let as_of = match name {
                "the full name in the subject, a mail promise" => "2029-04-03",
                "a forwarded report" => "2031-06-11",
                _ => "2030-09-15",
            };
            let got = band_basis(&w, as_of, "a");
            assert_eq!(
                (got.0.as_str(), got.1.as_str()),
                (band, basis),
                "{name} (+{grow})"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 28);
}
