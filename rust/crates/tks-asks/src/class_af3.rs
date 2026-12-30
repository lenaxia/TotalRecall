//! Class tests of asks-fix-a3 (DECISIONS AF3-1..AF3-5): `my_asks` rules from the A3 item review, read through `commitments.asks` as the
//! product does. Synthetic worlds: invented people, products and channels, years 2029-2031.
//!
//! - `class_xc_crossposted_message_reads_every_copy` (AF3-1, XC-1): a promise whose message was posted in two or three conversations
//!   (chats of other channels, a mail thread) is closed by the reader's later completion or the counterpart's release in any copy; not when the
//!   "copy" has another author, a timestamp a second off, or the completion comes before the message.
//! - `class_xc_counterpart_release_closes_promise` (AF3-3, XC-3): the counterpart's later message in the promise's thread that releases
//!   it (`we should be good until <date>`, `no need`, `not needed anymore`, `don't worry about it`, `never mind`) settles the reader's
//!   promise (`done`, basis `released`); a conditional, the reader's own words, a third person, a release of another item or a
//!   question do not.
//! - `class_xc_informing_promise_kept_by_later_message` (AF3-2, XC-2): the reader's promise to tell someone (or everyone) about a topic is
//!   kept by the reader's later message, within 3 days, in a conversation that includes them (DM title, group DM, To/Cc; a mail to 3+
//!   people for everyone) sharing two topic words; not by a message on another topic, to another person, before the promise, after 3
//!   days, or only asking them.
//! - `class_decision_with_reader_promise_is_own_ask` (AF3-4): a stored `decision` (planned / open) whose text has the reader alone as
//!   subject of `will <verb>`, or whose quote is the reader's own `let me <verb>` / `I'll <verb>`, is an own action in `my_asks`;
//!   another subject, a thing, a joint subject, a conditional branch, `let me know`, someone else's `I'll`, a done decision are not.
//! - `class_short_ack_quote_no_cross_doc_merge` (AF3-5): the same short acknowledgment said to two different people in two chat
//!   conversations is two asks; the same quote in one document, one channel, a forward, one cross-posted message, a mail and its
//!   ticket, or a long quote is still one.

#![allow(clippy::too_many_lines)] // tables of synthetic variants

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use super::xd_cases::{CR, ME, YS, chat, mail, ticket, with_growth};
use super::{D, R, World, asks_at, r};

const EF: &str = "Fyfe, Elowen <efyfe@example.com>";
const TG: &str = "Gale, Tamsin <tgale@example.com>";

/// Every listed ask of the widest view: rec id -> its copies.
pub(super) fn listed(w: &World, as_of: &str) -> BTreeMap<String, BTreeSet<String>> {
    let v = asks_at(
        &w.root,
        as_of,
        &json!({"include_waiting": true, "include_done": true, "include_lapsed": true, "include_stale": true,
                "include_involved": true, "limit": 200, "max_bytes": 28000}),
    );
    v["asks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            (
                x["rec_id"].as_str().unwrap().to_string(),
                x["copies"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect(),
            )
        })
        .collect()
}

/// The reader's own promise `id` in `doc`.
fn own(id: &'static str, doc: &'static str, text: &str, quote: &str) -> R {
    R {
        stated_by: Some("Tull, Brannoc"),
        ..r(id, doc, text, quote)
    }
}

#[test]
pub(super) fn class_short_ack_quote_no_cross_doc_merge() {
    // (variant, docs, records, the two records are one ask)
    type Case = (&'static str, Vec<D>, Vec<R>, bool);
    let two_dms = |q: &'static str,
                   d1: &'static str,
                   d2: &'static str,
                   who1: &'static str,
                   who2: &'static str,
                   c1: &'static str,
                   c2: &'static str,
                   t1: &str,
                   t2: &str|
     -> (Vec<D>, Vec<R>) {
        (
            vec![
                chat(
                    "p1",
                    d1,
                    &format!("DM with {who1}"),
                    c1,
                    &[
                        (
                            if who1 == "Ysolde Marr" { YS } else { CR },
                            "10:00",
                            "here is the Kestrel tuning writeup",
                        ),
                        (ME, "10:05", q),
                    ],
                ),
                chat(
                    "p2",
                    d2,
                    &format!("DM with {who2}"),
                    c2,
                    &[
                        (
                            if who2 == "Elowen Fyfe" { EF } else { TG },
                            "14:00",
                            "dropped the Sorrel cost model in the channel",
                        ),
                        (ME, "14:02", q),
                    ],
                ),
            ],
            vec![own("a", "p1", t1, q), own("b", "p2", t2, q)],
        )
    };
    let mut cases: Vec<Case> = Vec::new();
    // two asks: one short acknowledgment said to two people
    for (i, (q, d1, d2)) in [
        ("awesome, thanks will take a look", "2030-03-04", "2030-03-09"),
        ("thanks! will review", "2031-01-14", "2031-01-20"),
        ("on it", "2029-11-02", "2029-11-03"),
        ("ok will check it out tomorrow", "2030-07-21", "2030-08-02"),
    ]
    .into_iter()
    .enumerate()
    {
        let (who1, who2) = if i % 2 == 0 {
            ("Ysolde Marr", "Elowen Fyfe")
        } else {
            ("Caspian Rook", "Tamsin Gale")
        };
        let (docs, recs) = two_dms(
            q,
            d1,
            d2,
            who1,
            who2,
            ["D01KESTREL", "D03KESTREL", "D05KESTREL", "D07KESTREL"][i],
            ["D02SORREL", "D04SORREL", "D06SORREL", "D08SORREL"][i],
            &format!("Brannoc Tull will look at the Kestrel tuning writeup {who1} shared."),
            &format!("Brannoc Tull will look at the Sorrel cost model {who2} shared."),
        );
        cases.push((
            Box::leak(format!("two DMs, {q}").into_boxed_str()),
            docs,
            recs,
            false,
        ));
    }
    // two asks: a group DM and a DM with other people, the ack in the middle of the thread
    cases.push((
        "group DM and DM, middle of the thread",
        vec![
            chat(
                "p1",
                "2030-05-06",
                "Group DM with Caspian Rook, Tamsin Gale",
                "C11WREN",
                &[
                    (CR, "09:00", "Wrenfield draft is up"),
                    (ME, "09:02", "nice, will read it tonight"),
                    (TG, "09:03", "ty"),
                ],
            ),
            chat(
                "p2",
                "2030-05-07",
                "DM with Ysolde Marr",
                "D12PELLOW",
                &[
                    (YS, "11:00", "Pellow budget sheet attached"),
                    (ME, "11:01", "nice, will read it tonight"),
                    (YS, "11:02", "thanks"),
                ],
            ),
        ],
        vec![
            own(
                "a",
                "p1",
                "Brannoc Tull will read the Wrenfield draft tonight.",
                "nice, will read it tonight",
            ),
            own(
                "b",
                "p2",
                "Brannoc Tull will read the Pellow budget sheet tonight.",
                "nice, will read it tonight",
            ),
        ],
        false,
    ));
    // one ask: the same channel on two days
    cases.push((
        "same channel, next day",
        vec![
            chat(
                "p1",
                "2030-02-10",
                "DM with Ysolde Marr",
                "D21MARR",
                &[
                    (YS, "10:00", "the Tern intake form"),
                    (ME, "10:05", "thanks will take a look"),
                ],
            ),
            chat(
                "p2",
                "2030-02-11",
                "DM with Ysolde Marr",
                "D21MARR",
                &[
                    (YS, "10:00", "any thoughts on the Tern intake form?"),
                    (ME, "10:05", "thanks will take a look"),
                ],
            ),
        ],
        vec![
            own(
                "a",
                "p1",
                "Brannoc Tull will look at the Tern intake form.",
                "thanks will take a look",
            ),
            own(
                "b",
                "p2",
                "Brannoc Tull will look at the Tern intake form Ysolde sent.",
                "thanks will take a look",
            ),
        ],
        true,
    ));
    // one ask: two records of one document
    cases.push((
        "same document",
        vec![chat(
            "p1",
            "2031-03-02",
            "DM with Caspian Rook",
            "D31ROOK",
            &[
                (CR, "10:00", "Marrow runbook and the Marrow alarm list"),
                (ME, "10:05", "will take a look"),
            ],
        )],
        vec![
            own(
                "a",
                "p1",
                "Brannoc Tull will look at the Marrow runbook.",
                "will take a look",
            ),
            own(
                "b",
                "p1",
                "Brannoc Tull will look at the Marrow alarm list.",
                "will take a look",
            ),
        ],
        true,
    ));
    // one ask: a forward (the copy's conversation has only the reader in it)
    cases.push((
        "forward into a DM of the reader alone",
        vec![
            chat(
                "p1",
                "2030-09-01",
                "DM with Tamsin Gale",
                "D41GALE",
                &[
                    (TG, "10:00", "can you approve the Quillon access request?"),
                    (ME, "10:05", "yes will do"),
                ],
            ),
            chat(
                "p2",
                "2030-09-02",
                "DM",
                "D42NOTE",
                &[(
                    ME,
                    "08:00",
                    "> can you approve the Quillon access request?\nyes will do",
                )],
            ),
        ],
        vec![
            own(
                "a",
                "p1",
                "Brannoc Tull will approve the Quillon access request.",
                "yes will do",
            ),
            own(
                "b",
                "p2",
                "Brannoc Tull will approve the Quillon access request for Tamsin.",
                "yes will do",
            ),
        ],
        true,
    ));
    // one ask: one message cross-posted into two channels with different people
    cases.push((
        "cross-posted message",
        vec![
            chat(
                "p1",
                "2030-10-12",
                "Group DM with Ysolde Marr",
                "C51HALY",
                &[
                    (YS, "15:00", "status of the Halyard rollout?"),
                    (ME, "15:10", "two regions left, will keep digging"),
                ],
            ),
            chat(
                "p2",
                "2030-10-12",
                "Group DM with Caspian Rook",
                "C52HALY",
                &[
                    (CR, "15:02", "is Halyard done?"),
                    (ME, "15:10", "two regions left, will keep digging"),
                ],
            ),
        ],
        vec![
            own(
                "a",
                "p1",
                "Brannoc Tull will keep investigating the two Halyard regions left.",
                "two regions left, will keep digging",
            ),
            own(
                "b",
                "p2",
                "Brannoc Tull will keep investigating the Halyard rollout.",
                "two regions left, will keep digging",
            ),
        ],
        true,
    ));
    // one ask: a long quote
    let long =
        "I will send the Lindqvist migration plan with the rollback steps and the owner list by Friday";
    cases.push((
        "long quote",
        vec![
            chat(
                "p1",
                "2029-12-01",
                "DM with Ysolde Marr",
                "D61MARR",
                &[(YS, "10:00", "need the plan"), (ME, "10:05", long)],
            ),
            chat(
                "p2",
                "2029-12-03",
                "DM with Elowen Fyfe",
                "D62FYFE",
                &[(EF, "10:00", "plan?"), (ME, "10:05", long)],
            ),
        ],
        vec![
            own(
                "a",
                "p1",
                "Brannoc Tull will send the Lindqvist migration plan by Friday.",
                long,
            ),
            own(
                "b",
                "p2",
                "Brannoc Tull will send Elowen the Lindqvist migration plan by Friday.",
                long,
            ),
        ],
        true,
    ));
    // one ask: a mail and the ticket it notifies of
    cases.push((
        "mail and ticket",
        vec![
            mail(
                "p1",
                "2031-02-05",
                "Ticket TK-88: Fennick quota",
                &[(YS, "2031-02-05T10:00:00Z", "@btull what is the status of this?")],
            ),
            ticket(
                "p2",
                "2031-02-05",
                "Fennick quota",
                "Fennick quota raise",
                &[(
                    "ymarr",
                    "2031-02-05T10:00:00Z",
                    "@btull what is the status of this?",
                )],
            ),
        ],
        vec![
            R {
                stated_by: Some("Marr, Ysolde"),
                ..r(
                    "a",
                    "p1",
                    "Ysolde asked Brannoc for the status of the Fennick quota.",
                    "@btull what is the status of this?",
                )
            },
            R {
                stated_by: Some("ymarr"),
                ..r(
                    "b",
                    "p2",
                    "Ysolde asked Brannoc for the status of the Fennick quota raise.",
                    "@btull what is the status of this?",
                )
            },
        ],
        true,
    ));
    for (name, docs, recs, one) in &cases {
        for grow in [0usize, 5, 30] {
            let w = with_growth(docs, recs, grow);
            let as_of = "2031-06-30";
            let l = listed(&w, as_of);
            let merged = (l.contains_key("a") && l["a"].contains("b") && !l.contains_key("b"))
                || (l.contains_key("b") && l["b"].contains("a") && !l.contains_key("a"));
            let apart = l.contains_key("a") && l.contains_key("b");
            assert!(merged || apart, "{name} (+{grow}): neither listed: {l:?}");
            assert_eq!(merged, *one, "{name} (+{grow}): {l:?}");
        }
    }
}

#[test]
pub(super) fn class_decision_with_reader_promise_is_own_ask() {
    use crate::promise::{first_person_promise, reader_will};
    let me = |w: &str| w.contains("Brannoc");
    for (t, want) in [
        (
            "Brannoc Tull will create the Quillon goal himself so that pushback comes to him.",
            true,
        ),
        ("Brannoc will draft the Tern rollout plan.", true),
        ("Tull, Brannoc is going to own the Sorrel cutover.", true),
        ("Ysolde Marr will move to Brannoc's team.", false),
        ("A Planned Comm will be sent to the Fennick accounts.", false),
        ("Brannoc Tull and Ysolde Marr will meet at 5pm Wednesday.", false),
        (
            "If Oriel returns before the review, Brannoc will hand things over.",
            false,
        ),
        ("Brannoc Tull will be the point of contact.", false),
        ("Caspian Rook will own the Marrow runbook.", false),
    ] {
        assert_eq!(reader_will(t, &me), want, "{t}");
    }
    for (q, want) in [
        (
            "anyone could file it, but let me file it myself so any pushback lands with me",
            true,
        ),
        ("I'll take it", true),
        ("ok I will write the Pellow summary", true),
        ("let me know if that works", false),
        (
            "If the vendor replies then I will hand it over, if not then I will keep it",
            false,
        ),
    ] {
        assert_eq!(first_person_promise(q), want, "{q}");
    }

    // (variant, docs, the decision record, an own ask)
    type Case = (&'static str, Vec<D>, R, bool);
    let dec = |doc: &'static str, status: &'static str, text: &str, quote: &str| R {
        kind: "decision",
        status,
        stated_by: Some("Tull, Brannoc"),
        ..r("d", doc, text, quote)
    };
    let cases: Vec<Case> = vec![
        (
            "reader subject, DM, middle of thread",
            vec![chat("k1", "2030-04-02", "DM with Ysolde Marr", "D71MARR", &[(YS, "10:00", "who sets up the Quillon goal?"), (ME, "10:05", "anyone could file it, but let me file it myself so any pushback lands with me"), (YS, "10:06", "ok")])],
            dec("k1", "planned", "Brannoc Tull will file the Quillon goal himself so that pushback lands with him.", "anyone could file it, but let me file it myself so any pushback lands with me"),
            true,
        ),
        (
            "quote I'll by the reader, channel, last message",
            vec![chat("k2", "2031-01-08", "#tern-ops", "C72TERN", &[(CR, "09:00", "someone has to own the Tern rollback drill"), (ME, "09:04", "I'll take it")])],
            dec("k2", "open", "The Tern rollback drill goes to the platform side.", "I'll take it"),
            true,
        ),
        (
            "reader subject, meeting record",
            vec![D { key: "k3", date: "2029-10-15", body: "Source: meeting-summary\nSubject: Meeting summary: Sorrel planning\nDate: 2029-10-15\n\nAttendees: Brannoc Tull, Caspian Rook.\nDecided: Brannoc will draft the Sorrel cutover plan.\n".into() }],
            dec("k3", "planned", "Brannoc will draft the Sorrel cutover plan.", "Decided: Brannoc will draft the Sorrel cutover plan."),
            true,
        ),
        (
            "reader subject, mail, first message",
            vec![mail("k4", "2030-11-20", "Pellow summary", &[(ME, "2030-11-20T10:00:00Z", "ok I will write the Pellow summary for the review"), (YS, "2030-11-20T11:00:00Z", "thanks")])],
            dec("k4", "planned", "Tull, Brannoc is going to write the Pellow summary for the review.", "ok I will write the Pellow summary for the review"),
            true,
        ),
        (
            "near-miss: another person moves",
            vec![chat("n1", "2030-04-02", "DM with Ysolde Marr", "D81MARR", &[(YS, "10:00", "I am moving to Brannoc's team next month")])],
            dec("n1", "planned", "Ysolde Marr will move to Brannoc's team.", "I am moving to Brannoc's team next month"),
            false,
        ),
        (
            "near-miss: a thing will be sent",
            vec![chat("n2", "2030-06-11", "#fennick-ops", "C82FEN", &[(CR, "10:00", "the planned comm goes out Monday")])],
            dec("n2", "planned", "A Planned Comm will be sent to the Fennick accounts.", "the planned comm goes out Monday"),
            false,
        ),
        (
            "near-miss: a joint meeting",
            vec![chat("n3", "2031-02-02", "DM with Ysolde Marr", "D83MARR", &[(YS, "10:00", "5pm Wednesday works for the Marrow sync")])],
            dec("n3", "planned", "Brannoc Tull and Ysolde Marr will meet at 5pm Wednesday about Marrow.", "5pm Wednesday works for the Marrow sync"),
            false,
        ),
        (
            "near-miss: a conditional plan",
            vec![mail("n4", "2030-12-01", "Lindqvist review", &[(ME, "2030-12-01T10:00:00Z", "If the vendor replies then I will hand it over, if not then I will keep it")])],
            dec("n4", "planned", "If the vendor replies, Brannoc will hand the Lindqvist review over; otherwise he keeps it.", "If the vendor replies then I will hand it over, if not then I will keep it"),
            false,
        ),
        (
            "near-miss: someone else's I'll",
            vec![chat("n5", "2030-03-03", "#tern-ops", "C85TERN", &[(ME, "09:00", "who can own the Tern drill?"), (CR, "09:04", "I'll take it")])],
            dec("n5", "open", "Caspian Rook will own the Tern drill.", "I'll take it"),
            false,
        ),
        (
            "near-miss: a done decision",
            vec![chat("n6", "2030-08-08", "DM with Ysolde Marr", "D86MARR", &[(ME, "10:00", "I'll take the Wrenfield export")])],
            dec("n6", "done", "Brannoc Tull will take the Wrenfield export.", "I'll take the Wrenfield export"),
            false,
        ),
        (
            "near-miss: let me know",
            vec![chat("n7", "2031-05-05", "DM with Ysolde Marr", "D87MARR", &[(ME, "10:00", "let me know if the Quillon numbers look off")])],
            dec("n7", "planned", "The Quillon numbers are to be checked.", "let me know if the Quillon numbers look off"),
            false,
        ),
    ];
    for (name, docs, rec, want) in &cases {
        for grow in [0usize, 5, 30] {
            let w = with_growth(docs, std::slice::from_ref(rec), grow);
            let v = asks_at(
                &w.root,
                "2031-06-30",
                &json!({"include_done": true, "include_stale": true, "include_involved": true,
                                                           "include_lapsed": true, "limit": 200, "max_bytes": 28000}),
            );
            let row = v["asks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["rec_id"] == "d")
                .cloned();
            assert_eq!(row.is_some(), *want, "{name} (+{grow}): {row:?}");
            if let Some(x) = row {
                assert_eq!(x["role"], json!("own"), "{name}");
                assert_eq!(x["kind"], json!("action"), "{name}");
            }
        }
    }
}

#[test]
pub(super) fn class_xc_counterpart_release_closes_promise() {
    use crate::release::releases;
    for (x, want) in [
        (
            "With the weekly digest going out, it's all good until April.",
            true,
        ),
        ("no need, we already have it covered", true),
        ("no need, thanks", true),
        ("Not needed anymore, thanks!", true),
        ("Don't worry about it, Oriel sorted it out.", true),
        ("never mind, found it", true),
        ("we're fine until the next quarter", true),
        ("we should be good if you send it by Friday", false),
        ("once you push the fix we're all set", false),
        ("are we good?", false),
        ("we are not good yet, still need it", false),
        // debt7-fix REL-1: acceptances, instructions and patience release nothing; an acceptance with a scope does
        ("that's fine", false),
        ("Sounds good, that's fine by me.", false),
        ("it's okay, thanks", false),
        ("I'm good with that plan", false),
        ("all good, thanks!", false),
        ("It's all good, see you then", false),
        ("no need to rush, whenever works", false),
        ("there's no need to hurry on this", false),
        ("No need to apologize!", false),
        ("that's covered in the Thursday agenda", false),
        ("you can drop it off at the front desk", false),
        ("you can drop it off by noon", false),
        ("feel free to drop it at reception", false),
        ("we're fine for now, thanks", true),
        ("all good until the cutover", true),
        ("I'm good till Monday", true),
        ("you can skip it this week", true),
        ("no need to send it anymore", true),
        ("there's no need, we got it", true),
    ] {
        assert_eq!(releases(x), want, "{x}");
    }

    // (variant, docs, the promise record, released)
    type Case = (&'static str, Vec<D>, R, bool);
    let p = |doc: &'static str, text: &str, quote: &str| R {
        stated_by: Some("Tull, Brannoc"),
        ..r("a", doc, text, quote)
    };
    let standups = "I will make sure someone from my team joins the Kestrel standups from now on.";
    let cases: Vec<Case> = vec![
        (
            "DM, next message, standing condition",
            vec![chat(
                "c1",
                "2030-12-17",
                "DM with Ysolde Marr",
                "D95MARR",
                &[
                    (
                        ME,
                        "09:30",
                        "Hey Ysolde, sorry about the gap.\n\nI will make sure someone from my team joins the Kestrel standups from now on.",
                    ),
                    (
                        YS,
                        "09:52",
                        "Sorry, this fell off my list. While the vendor keeps posting status in the ticket, we're fine through February.",
                    ),
                ],
            )],
            p(
                "c1",
                "Brannoc Tull will make sure someone from his team joins Ysolde Marr's Kestrel standups.",
                standups,
            ),
            true,
        ),
        (
            "group thread, asker releases later with the item words",
            vec![chat(
                "c2",
                "2031-02-03",
                "#sorrel-ops",
                "C96SOR",
                &[
                    (CR, "10:00", "can someone pull the Sorrel quota report?"),
                    (ME, "10:05", "I'll pull the Sorrel quota report after lunch"),
                    (TG, "10:20", "lunch?"),
                    (
                        CR,
                        "11:00",
                        "no need for the Sorrel quota report, finance sent it",
                    ),
                ],
            )],
            p(
                "c2",
                "Brannoc Tull will pull the Sorrel quota report after lunch.",
                "I'll pull the Sorrel quota report after lunch",
            ),
            true,
        ),
        (
            "mail thread, not needed anymore",
            vec![mail(
                "c3",
                "2029-10-09",
                "Quillon export",
                &[
                    (
                        YS,
                        "2029-10-08T10:00:00Z",
                        "Could you send me the Quillon export?",
                    ),
                    (
                        ME,
                        "2029-10-08T11:00:00Z",
                        "Sure, I will send the Quillon export tomorrow.",
                    ),
                    (YS, "2029-10-09T08:00:00Z", "Not needed anymore, thanks!"),
                ],
            )],
            p(
                "c3",
                "Brannoc Tull will send Ysolde Marr the Quillon export tomorrow.",
                "Sure, I will send the Quillon export tomorrow.",
            ),
            true,
        ),
        (
            "DM, never mind",
            vec![chat(
                "c4",
                "2030-06-06",
                "DM with Caspian Rook",
                "D97ROOK",
                &[
                    (CR, "14:00", "where is the Marrow alarm runbook?"),
                    (ME, "14:02", "will dig up the Marrow runbook link"),
                    (CR, "14:05", "never mind, found it"),
                ],
            )],
            p(
                "c4",
                "Brannoc Tull will find the Marrow runbook link for Caspian Rook.",
                "will dig up the Marrow runbook link",
            ),
            true,
        ),
        (
            "REL-1 first reply, acceptance with a scope",
            vec![chat(
                "r1",
                "2030-12-17",
                "DM with Ysolde Marr",
                "D95MARR",
                &[
                    (ME, "09:30", standups),
                    (YS, "09:52", "thanks, we're fine for now"),
                ],
            )],
            p(
                "r1",
                "Brannoc Tull will make sure someone from his team joins Ysolde Marr's Kestrel standups.",
                standups,
            ),
            true,
        ),
        (
            "REL-1 near-miss: first reply accepts (that's fine)",
            vec![chat(
                "m1",
                "2030-12-17",
                "DM with Ysolde Marr",
                "D95MARR",
                &[(ME, "09:30", standups), (YS, "09:52", "that's fine, thank you!")],
            )],
            p(
                "m1",
                "Brannoc Tull will make sure someone from his team joins Ysolde Marr's Kestrel standups.",
                standups,
            ),
            false,
        ),
        (
            "REL-1 near-miss: first reply accepts (all good)",
            vec![chat(
                "m2",
                "2030-12-17",
                "DM with Ysolde Marr",
                "D95MARR",
                &[(ME, "09:30", standups), (YS, "09:52", "all good, thanks")],
            )],
            p(
                "m2",
                "Brannoc Tull will make sure someone from his team joins Ysolde Marr's Kestrel standups.",
                standups,
            ),
            false,
        ),
        (
            "REL-1 near-miss: first reply accepts (I'm good)",
            vec![chat(
                "m3",
                "2030-12-17",
                "DM with Ysolde Marr",
                "D95MARR",
                &[(ME, "09:30", standups), (YS, "09:52", "I'm good with that")],
            )],
            p(
                "m3",
                "Brannoc Tull will make sure someone from his team joins Ysolde Marr's Kestrel standups.",
                standups,
            ),
            false,
        ),
        (
            "REL-1 near-miss: first reply is patience",
            vec![chat(
                "m4",
                "2030-12-17",
                "DM with Ysolde Marr",
                "D95MARR",
                &[
                    (ME, "09:30", standups),
                    (YS, "09:52", "no need to rush, whenever you can"),
                ],
            )],
            p(
                "m4",
                "Brannoc Tull will make sure someone from his team joins Ysolde Marr's Kestrel standups.",
                standups,
            ),
            false,
        ),
        (
            "REL-1 near-miss: first reply is an instruction",
            vec![chat(
                "m5",
                "2030-12-17",
                "DM with Ysolde Marr",
                "D95MARR",
                &[
                    (ME, "09:30", standups),
                    (YS, "09:52", "you can drop it off at the front desk"),
                ],
            )],
            p(
                "m5",
                "Brannoc Tull will make sure someone from his team joins Ysolde Marr's Kestrel standups.",
                standups,
            ),
            false,
        ),
        (
            "REL-1 near-miss: first reply says the agenda covers it",
            vec![chat(
                "m6",
                "2030-12-17",
                "DM with Ysolde Marr",
                "D95MARR",
                &[
                    (ME, "09:30", standups),
                    (YS, "09:52", "that's covered in the Thursday agenda"),
                ],
            )],
            p(
                "m6",
                "Brannoc Tull will make sure someone from his team joins Ysolde Marr's Kestrel standups.",
                standups,
            ),
            false,
        ),
        (
            "near-miss: a conditional release",
            vec![chat(
                "n1",
                "2030-12-17",
                "DM with Ysolde Marr",
                "D95MARR",
                &[
                    (ME, "09:30", standups),
                    (
                        YS,
                        "09:52",
                        "we should be good if you send me the notes each week",
                    ),
                ],
            )],
            p(
                "n1",
                "Brannoc Tull will make sure someone from his team joins Ysolde Marr's Kestrel standups.",
                standups,
            ),
            false,
        ),
        (
            "near-miss: the reader's own words",
            vec![chat(
                "n2",
                "2030-12-17",
                "DM with Ysolde Marr",
                "D95MARR",
                &[
                    (YS, "09:00", "the Kestrel standups need someone from your side"),
                    (ME, "09:30", standups),
                    (ME, "09:31", "we should be good until the new year anyway"),
                ],
            )],
            p(
                "n2",
                "Brannoc Tull will make sure someone from his team joins Ysolde Marr's Kestrel standups.",
                standups,
            ),
            false,
        ),
        (
            "near-miss: a third person releases",
            vec![chat(
                "n3",
                "2031-02-03",
                "#sorrel-ops",
                "C96SOR",
                &[
                    (CR, "10:00", "can someone pull the Sorrel quota report?"),
                    (ME, "10:05", "I'll pull the Sorrel quota report after lunch"),
                    (TG, "10:20", "no need, we're fine"),
                ],
            )],
            p(
                "n3",
                "Brannoc Tull will pull the Sorrel quota report after lunch.",
                "I'll pull the Sorrel quota report after lunch",
            ),
            false,
        ),
        (
            "near-miss: the release of another item",
            vec![chat(
                "n4",
                "2030-06-06",
                "DM with Caspian Rook",
                "D97ROOK",
                &[
                    (CR, "14:00", "where is the Marrow alarm runbook?"),
                    (ME, "14:02", "will dig up the Marrow runbook link"),
                    (ME, "14:03", "also want me to book the Tern review room?"),
                    (CR, "14:05", "no need for the Tern room, we'll do it online"),
                ],
            )],
            p(
                "n4",
                "Brannoc Tull will find the Marrow runbook link for Caspian Rook.",
                "will dig up the Marrow runbook link",
            ),
            false,
        ),
        (
            "near-miss: a question",
            vec![chat(
                "n5",
                "2030-06-06",
                "DM with Caspian Rook",
                "D97ROOK",
                &[
                    (CR, "14:00", "where is the Marrow alarm runbook?"),
                    (ME, "14:02", "will dig up the Marrow runbook link"),
                    (CR, "14:05", "are we good on the Marrow runbook link?"),
                ],
            )],
            p(
                "n5",
                "Brannoc Tull will find the Marrow runbook link for Caspian Rook.",
                "will dig up the Marrow runbook link",
            ),
            false,
        ),
    ];
    for (name, docs, rec, want) in &cases {
        for grow in [0usize, 5, 30] {
            let w = with_growth(docs, std::slice::from_ref(rec), grow);
            let as_of = super::xd_cases::three_days_after_newest(docs);
            let (band, basis) = super::xd_cases::band_basis(&w, &as_of, "a");
            assert!(!band.starts_with("missing"), "{name} (+{grow}): {band}");
            assert_eq!(
                band == "done" && basis == "released",
                *want,
                "{name} (+{grow}): {band} / {basis}"
            );
        }
    }
}

#[test]
pub(super) fn class_xc_crossposted_message_reads_every_copy() {
    const MSG: &str =
        "Two Halyard regions still show the old build; I will keep investigating the Halyard parser rollout.";
    const TS: &str = "2030-09-14T16:11:22Z";
    let ts_chat = |key: &'static str, chan: &str, id: &str, msgs: &[(&str, &str, &str)]| -> D {
        let body: Vec<String> = msgs
            .iter()
            .map(|(a, t, x)| format!("--- {a} @ {t}\n{x}\n"))
            .collect();
        D {
            key,
            date: "2030-09-14",
            body: format!(
                "Source: slack\nId: sl-{id}-20300914\nSubject: {chan}: conversation\nFrom: {ME}\nDate: 2030-09-14\nChannel: {chan}\n\n{}\n",
                body.join("\n")
            ),
        }
    };
    let ask_doc = || {
        ts_chat(
            "p",
            "Group DM with Ysolde Marr",
            "C31HALY",
            &[
                (
                    YS,
                    "2030-09-14T15:47:43Z",
                    "status of the Halyard parser rollout?",
                ),
                (ME, TS, MSG),
            ],
        )
    };
    let done = "Done, the Halyard parser rollout is finished in every region.";
    let rec = R {
        stated_by: Some("Tull, Brannoc"),
        ..r(
            "a",
            "p",
            "Brannoc Tull will keep investigating the Halyard parser rollout.",
            MSG,
        )
    };
    // (variant, the other documents, closed)
    type Case = (&'static str, Vec<D>, bool);
    let cases: Vec<Case> = vec![
        (
            "chat copy in another channel, completion there",
            vec![ts_chat(
                "c",
                "Group DM with Caspian Rook",
                "C32HALY",
                &[
                    (CR, "2030-09-14T16:02:38Z", "is the Halyard rollout out?"),
                    (ME, TS, MSG),
                    (ME, "2030-09-14T16:46:55Z", done),
                ],
            )],
            true,
        ),
        (
            "three copies, completion in the third",
            vec![
                ts_chat("c", "#halyard-ops", "C33HALY", &[(ME, TS, MSG)]),
                ts_chat(
                    "e",
                    "Group DM with Tamsin Gale",
                    "C34HALY",
                    &[
                        (TG, "2030-09-14T16:00:00Z", "halyard?"),
                        (ME, TS, MSG),
                        (ME, "2030-09-14T17:30:00Z", done),
                    ],
                ),
            ],
            true,
        ),
        (
            "mail thread copy, completion in the mail",
            vec![mail(
                "c",
                "2030-09-15",
                "Halyard rollout",
                &[(ME, TS, MSG), (ME, "2030-09-15T09:00:00Z", done)],
            )],
            true,
        ),
        (
            "chat copy, the counterpart releases it there",
            vec![ts_chat(
                "c",
                "Group DM with Caspian Rook",
                "C32HALY",
                &[
                    (CR, "2030-09-14T16:02:38Z", "is the Halyard rollout out?"),
                    (ME, TS, MSG),
                    (CR, "2030-09-14T16:20:00Z", "no need, we rolled it back already"),
                ],
            )],
            true,
        ),
        (
            "near-miss: the same words by another author",
            vec![ts_chat(
                "c",
                "Group DM with Caspian Rook",
                "C32HALY",
                &[(CR, TS, MSG), (ME, "2030-09-14T16:46:55Z", done)],
            )],
            false,
        ),
        (
            "near-miss: a timestamp one second off",
            vec![ts_chat(
                "c",
                "Group DM with Caspian Rook",
                "C32HALY",
                &[
                    (ME, "2030-09-14T16:11:23Z", MSG),
                    (ME, "2030-09-14T16:46:55Z", done),
                ],
            )],
            false,
        ),
        (
            "near-miss: the completion before the message",
            vec![ts_chat(
                "c",
                "Group DM with Caspian Rook",
                "C32HALY",
                &[(ME, "2030-09-14T15:00:00Z", done), (ME, TS, MSG)],
            )],
            false,
        ),
    ];
    for (name, others, want) in &cases {
        let mut docs = vec![ask_doc()];
        docs.extend(others.iter().cloned());
        for grow in [0usize, 5, 30] {
            let w = with_growth(&docs, std::slice::from_ref(&rec), grow);
            let (band, basis) = super::xd_cases::band_basis(&w, "2030-09-20", "a");
            assert!(!band.starts_with("missing"), "{name} (+{grow}): {band}");
            assert_eq!(band == "done", *want, "{name} (+{grow}): {band} / {basis}");
        }
    }
}

#[test]
pub(super) fn class_xc_informing_promise_kept_by_later_message() {
    use crate::followthrough::{Recipient, informing};
    let (r1, t1) =
        informing("Brannoc Tull will tell Caspian Rook the Kestrel launch moves to Friday.").unwrap();
    assert_eq!(r1, Recipient::Person("Caspian Rook".into()));
    assert!(t1.contains("kestrel") && t1.contains("launch"), "{t1:?}");
    let (r2, _) = informing("Brannoc is about to send out a note to everyone on the Sorrel budget.").unwrap();
    assert_eq!(r2, Recipient::Group);
    assert!(informing("Brannoc will review the Sorrel budget.").is_none());

    // the promise: in a DM with Ysolde, the reader says he will tell Caspian
    let promise_doc = |date: &'static str| {
        chat(
            "p",
            date,
            "DM with Ysolde Marr",
            "D91MARR",
            &[
                (
                    YS,
                    "09:00",
                    "the Kestrel launch has to move to Friday, can Caspian hear it from you?",
                ),
                (ME, "09:02", "yes, I'll let him know"),
            ],
        )
    };
    let promise = |text: &str| R {
        stated_by: Some("Tull, Brannoc"),
        ..r("a", "p", text, "yes, I'll let him know")
    };
    // (variant, the keeping document's date, the keeping document, the promise's text, kept)
    type Case = (&'static str, &'static str, D, String, bool);
    let tell = "Brannoc Tull will tell Caspian Rook the Kestrel launch moves to Friday.".to_string();
    let cases: Vec<Case> = vec![
        (
            "DM title names the person, 40 s later",
            "2030-04-02",
            chat("k", "2030-04-02", "DM with Caspian Rook", "D92ROOK", &[(ME, "09:03", "Hi Caspian, heads up the Kestrel launch moves to Friday."), (CR, "09:10", "thanks")]),
            tell.clone(),
            true,
        ),
        (
            "group DM with the person, next day, second message",
            "2030-04-03",
            chat("k", "2030-04-03", "Group DM with Caspian Rook, Tamsin Gale", "C93ROOK", &[(TG, "08:00", "morning"), (ME, "08:05", "fyi both: we are moving the Kestrel launch to Friday")]),
            tell.clone(),
            true,
        ),
        (
            "mail To the person, two days later",
            "2030-04-04",
            D {
                key: "k",
                date: "2030-04-04",
                body: "Source: email\nSubject: Kestrel schedule\nFrom: Tull, Brannoc <btull@example.com>\nTo: Rook, Caspian <crook@example.com>\nDate: 2030-04-04\n\n--- Tull, Brannoc <btull@example.com> @ 2030-04-04T10:00:00Z\nCaspian, the Kestrel launch is now on Friday.\n".into(),
            },
            tell.clone(),
            true,
        ),
        (
            "everyone: a mail to the team with a group greeting",
            "2030-04-02",
            mail("k", "2030-04-02", "Upcoming Sorrel budget inputs", &[(ME, "2030-04-02T18:00:00Z", "Hi all, please send me your Sorrel budget inputs by Monday.")]),
            "Brannoc Tull is about to send out a note to everyone on the Sorrel budget.".to_string(),
            true,
        ),
        (
            "near-miss: same person, another topic",
            "2030-04-02",
            chat("k", "2030-04-02", "DM with Caspian Rook", "D92ROOK", &[(ME, "09:03", "Hi Caspian, the Marrow dashboard is back up.")]),
            tell.clone(),
            false,
        ),
        (
            "near-miss: another person, same topic",
            "2030-04-02",
            chat("k", "2030-04-02", "DM with Elowen Fyfe", "D94FYFE", &[(ME, "09:03", "Hi Elowen, the Kestrel launch moves to Friday.")]),
            tell.clone(),
            false,
        ),
        (
            "debt7-fix CW-AF3: a first name of the one registry person, DM with their full name",
            "2030-04-02",
            chat("k", "2030-04-02", "DM with Caspian Rook", "D92ROOK", &[(ME, "09:03", "Hi, heads up the Kestrel launch moves to Friday.")]),
            "Brannoc Tull will tell Caspian the Kestrel launch moves to Friday.".to_string(),
            true,
        ),
        (
            "near-miss (debt7-fix CW-AF3): the later message is another promise",
            "2030-04-02",
            chat("k", "2030-04-02", "DM with Caspian Rook", "D92ROOK", &[(ME, "09:03", "Hi Caspian, I'll fill you in on the Kestrel launch move tomorrow.")]),
            tell.clone(),
            false,
        ),
        (
            "near-miss (debt7-fix CW-AF3): another promise, chat shorthand",
            "2030-04-03",
            chat("k", "2030-04-03", "Group DM with Caspian Rook, Tamsin Gale", "C93ROOK", &[(ME, "08:05", "ill update you both on the Kestrel launch friday move after the sync")]),
            tell.clone(),
            false,
        ),
        (
            "near-miss (debt7-fix CW-AF3): a first name alone, the DM is with another person of that first name",
            "2030-04-02",
            chat("k", "2030-04-02", "DM with Caspian Vale", "D95VALE", &[(ME, "09:03", "Hi Caspian, the Kestrel launch moves to Friday.")]),
            "Brannoc Tull will tell Caspian the Kestrel launch moves to Friday.".to_string(),
            false,
        ),
        (
            "near-miss (debt7-fix CW-AF3): a first name no registry person goes by",
            "2030-04-02",
            chat("k", "2030-04-02", "DM with Corwin Hale", "D96HALE", &[(ME, "09:03", "Hi Corwin, the Kestrel launch moves to Friday.")]),
            "Brannoc Tull will tell Corwin the Kestrel launch moves to Friday.".to_string(),
            false,
        ),
        (
            "near-miss: the message before the promise",
            "2030-04-02",
            chat("k", "2030-04-02", "DM with Caspian Rook", "D92ROOK", &[(ME, "08:30", "Hi Caspian, the Kestrel launch moves to Friday.")]),
            tell.clone(),
            false,
        ),
        (
            "near-miss: four days later",
            "2030-04-06",
            chat("k", "2030-04-06", "DM with Caspian Rook", "D92ROOK", &[(ME, "09:03", "Hi Caspian, the Kestrel launch moves to Friday.")]),
            tell.clone(),
            false,
        ),
        (
            "near-miss: only a question to the person",
            "2030-04-02",
            chat("k", "2030-04-02", "DM with Caspian Rook", "D92ROOK", &[(ME, "09:03", "Caspian, did you hear the Kestrel launch might move to Friday?")]),
            tell.clone(),
            false,
        ),
        (
            "near-miss: everyone, but a mail to one person",
            "2030-04-02",
            mail("k", "2030-04-02", "Sorrel budget", &[(ME, "2030-04-02T18:00:00Z", "Ysolde, here are the Sorrel budget inputs."), (YS, "2030-04-02T19:00:00Z", "thanks")]),
            "Brannoc Tull is about to send out a note to everyone on the Sorrel budget.".to_string(),
            false,
        ),
    ];
    for (name, _, keep, text, want) in &cases {
        let docs = vec![promise_doc("2030-04-02"), keep.clone()];
        let recs = vec![promise(text)];
        for grow in [0usize, 5, 30] {
            let w = with_growth(&docs, &recs, grow);
            let (band, basis) = super::xd_cases::band_basis(&w, "2030-04-20", "a");
            assert!(!band.starts_with("missing"), "{name} (+{grow}): {band}");
            assert_eq!(
                band == "done" && basis == "informed",
                *want,
                "{name} (+{grow}): {band} / {basis}"
            );
        }
    }
}
