//! Class tests of ax2 (DECISIONS RAS-2, RL-1): read-side `my_asks` rules from the AX-1 re-extraction rehearsal's wrong new items, read
//! through `commitments.asks` as the product does. Synthetic worlds: invented people, products and channels, years 2029-2031, each at
//! 0, 5 and 30 unrelated documents.
//!
//! - `class_off_topic_reply_answers_no_question` (RAS-2): a question to the reader (a `?`, not a request form) is `answered` only by a
//!   reply of the reader that shares an item word with it, or by an explicit answer form (`yes`, `no`, `not yet`, `I think ...`) in the
//!   very next message after it (not a `yup` to the asker's own later question). Near-misses: an on-topic reply far later, a `yes`
//!   right after, an answer after a colon; a request keeps RAS-1's reading (any reply of the reader answers it).
//! - `class_conditional_offer_released_when_another_takes_it` (RL-1): the reader's conditional offer (`if <A> and <B> are out I
//!   can cover it`) is `done`, basis `released`, when the counterpart credits the act to another person the condition names or who wrote
//!   after the offer (`Thank you <A>!`, `Done @<A>`, `<A> will take it`). Near-misses: an unconditional promise, thanks to the
//!   reader, a question (`can <A> take it?`), a third person's credit, the stand-in's own `I can do it` alone.
//! - `class_quoted_question_is_not_the_reply` (debt8-fix RAS-Q): RAS-2 reads a mail reply's own words, not the question it quotes.
//! - `class_courtesy_closer_asks_nothing` (debt8-fix ASK-3): a courtesy closer is no request, for RX-5's `done` and RAS-2's question.
//! - `class_away_message_is_no_answer` (debt8-fix ANS-FORM): an away or wait message is no explicit answer form.
//! - `class_asker_still_open_voids_every_closer` (debt9-fix TG-2): the asker's later still-open voids AC-1 `done` and A6-4 of that
//!   thread too.
//! - `class_item_subject_starts_the_sentence` (debt9-fix TG-SUBJ): TG-1's pronoun subject starts the sentence.
//! - `class_asker_contradicts_done_reply` (a10-resid TG-1): a reply reporting the item finished closes nothing once the asker says it
//!   is still open.

#![allow(clippy::too_many_lines)] // tables of synthetic variants

use super::xd_cases::{CR, ME, YS, band_basis, chat, mail, three_days_after_newest, with_growth};
use super::{D, R, r};

const EF: &str = "Fyfe, Elowen <efyfe@example.com>";
const OV: &str = "Vance, Oriel <ovance@example.com>";
const TG: &str = "Gale, Tamsin <tgale@example.com>";
const NH: &str = "Holt, Nerys <nholt@example.com>";

/// The asker's `stated_by` surface from an author line.
fn who(a: &'static str) -> &'static str {
    match a {
        YS => "Marr, Ysolde",
        CR => "Rook, Caspian",
        EF => "Fyfe, Elowen",
        OV => "Vance, Oriel",
        _ => "Gale, Tamsin",
    }
}

#[test]
pub(super) fn class_off_topic_reply_answers_no_question() {
    // (variant, date, asker, the ask, the messages after it (author, text), answered)
    type Case = (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        Vec<(&'static str, &'static str)>,
        bool,
    );
    let cases: Vec<Case> = vec![
        // the class: a later reply about something else answers no question
        (
            "point of contact, reply about headcount",
            "2030-03-11",
            YS,
            "Will Odalys be a good point of contact for the Lumen handover?",
            vec![
                (ME, "the intake one or the pager one?"),
                (YS, "intake, pager and the export job"),
                (ME, "okay"),
                (
                    ME,
                    "Heads up, finance froze every new purchase order until March.",
                ),
            ],
            false,
        ),
        (
            "owner question, reply about lunch",
            "2029-07-02",
            CR,
            "Do you know who owns the Sorrel quota alarms now?",
            vec![(TG, "morning all"), (ME, "running late, grabbing food first")],
            false,
        ),
        (
            "mail question, reply about another doc",
            "2031-05-20",
            EF,
            "Is the Kestrel freeze still planned for the first week of June?",
            vec![(
                ME,
                "Thanks Elowen, I also attached the Quillon notes from Tuesday.",
            )],
            false,
        ),
        (
            "yes, not right after",
            "2030-09-15",
            OV,
            "Should the Marrow runbook move to the new wiki?",
            vec![
                (TG, "unrelated: who has the projector?"),
                (ME, "yes, the blue one"),
            ],
            false,
        ),
        (
            "yup to the asker's later question",
            "2031-04-21",
            YS,
            "Is Odalys staying on the Pennant team?",
            vec![
                (YS, "Want the Pennant seat sheet from me as well?"),
                (ME, "yeah, around a dozen."),
            ],
            false,
        ),
        // near-misses: these answer
        (
            "on-topic reply later",
            "2030-03-12",
            YS,
            "Will Odalys be a good point of contact for the Lumen handover?",
            vec![
                (ME, "the Lumen intake one?"),
                (YS, "yes"),
                (ME, "then Odalys is the right contact for it"),
            ],
            true,
        ),
        (
            "yes right after",
            "2029-11-04",
            CR,
            "Should the Marrow runbook move to the new wiki?",
            vec![(ME, "yes, this sprint")],
            true,
        ),
        (
            "so probably no, right after",
            "2031-01-08",
            EF,
            "Do the Larch authors still use the old template?",
            vec![(ME, "so probably no, they switched last month")],
            true,
        ),
        (
            "answer after a colon",
            "2030-06-23",
            OV,
            "Is this a direction you want for the Saltreed panel?",
            vec![(ME, "Checking back in: yes, go ahead and publish the CRs.")],
            true,
        ),
        (
            "availability, right after",
            "2030-12-16",
            CR,
            "Brannoc, I'm on site Thursday. Any chance of ten minutes together?",
            vec![(ME, "hi ill be around after 3")],
            true,
        ),
        (
            "not yet, right after",
            "2029-02-14",
            YS,
            "Did the Quarry vendor sign the renewal?",
            vec![(ME, "not yet, chasing them Monday")],
            true,
        ),
        // a request: the reader's next message answers it (ax3 RAS-7: not a bare `will look at it after lunch`)
        (
            "request, a reply",
            "2031-08-05",
            CR,
            "can you send me the Pennant capacity sheet?",
            vec![(ME, "attached, the March tab has the totals")],
            true,
        ),
    ];
    let mut checked = 0;
    for (i, (name, date, asker, ask, after, answered)) in cases.into_iter().enumerate() {
        let times = ["12:10", "12:20", "12:30", "12:40", "12:50"];
        let mut msgs: Vec<(&str, &str, &str)> = vec![(asker, "12:00", ask)];
        for (k, (a, t)) in after.iter().enumerate() {
            msgs.push((a, times[k], t));
        }
        let d: D = if i % 3 == 2 {
            let stamps: Vec<String> = (0..msgs.len())
                .map(|k| format!("{date}T{:02}:00:00Z", 9 + k))
                .collect();
            let m: Vec<(&str, &str, &str)> = msgs
                .iter()
                .enumerate()
                .map(|(k, (a, _, t))| (*a, stamps[k].as_str(), *t))
                .collect();
            mail("q", date, "Question", &m)
        } else {
            let (chan, id) = if i % 2 == 0 {
                ("DM with the asker", "D05ASK")
            } else {
                ("Group DM", "C06GRP")
            };
            chat("q", date, chan, id, &msgs)
        };
        let rec = R {
            stated_by: Some(who(asker)),
            ..r("q", "q", &format!("The reader is asked: {ask}"), ask)
        };
        for grow in [0, 5, 30] {
            let w = with_growth(std::slice::from_ref(&d), std::slice::from_ref(&rec), grow);
            let as_of = three_days_after_newest(std::slice::from_ref(&d));
            let (band, basis) = band_basis(&w, &as_of, "q");
            assert!(!band.starts_with("missing"), "{name} (+{grow}): {band}");
            if answered {
                assert!(
                    band == "answered" || band == "done",
                    "{name} (+{grow}): {band} {basis}"
                );
            } else {
                assert_ne!(band, "answered", "{name} (+{grow}): basis {basis}");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 36);
}

/// debt8-fix RAS-Q: a mail reply carries the question it answers in its quoted history (`On ... wrote:`, `>` lines, `-----Original
/// Message-----`, a `From:` block). RAS-2's item-word test and its answer form read the reply's OWN words ([`crate::chat::own_part`]),
/// so a quoted question no longer makes an off-topic reply about it. Near-misses: an on-topic reply above the same quote, an answer form
/// above it in the next message, and an inline answer between quoted lines.
#[test]
pub(super) fn class_quoted_question_is_not_the_reply() {
    // (variant, date, asker, the ask, the reader's reply (own text, then the quoted history, its lines re-wrapped as a mail client
    // does), a third person between, answered)
    type Case = (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        String,
        bool,
        bool,
    );
    // the quoted history re-wraps the question after `cut` characters, each line behind `>`
    let wrap = |ask: &str, cut: usize, mark: &str| format!("{mark}{}\n{mark}{}", &ask[..cut], &ask[cut..]);
    let cases: Vec<Case> = vec![
        (
            "wrote: header, reply about another deck",
            "2030-03-11",
            YS,
            "Will Odalys be the contact for the Lumen handover next sprint?",
            format!(
                "Thanks, I also attached the Quillon notes from Tuesday.\n\nOn Mon, Mar 11, 2030 at 9:00 AM Marr, Ysolde wrote:\n{}",
                wrap(
                    "Will Odalys be the contact for the Lumen handover next sprint?",
                    30,
                    "> "
                )
            ),
            false,
            false,
        ),
        (
            "> lines only, not the next message",
            "2029-08-06",
            CR,
            "Did the Quarry vendor sign the renewal for the archive tier yet?",
            format!(
                "Moving the Larch budget review to Thursday.\n\n{}",
                wrap(
                    "Did the Quarry vendor sign the renewal for the archive tier yet?",
                    24,
                    "> "
                )
            ),
            true,
            false,
        ),
        (
            "original message block",
            "2031-05-20",
            EF,
            "Is the Kestrel freeze still planned for the first week of June?",
            format!(
                "Booked the room for the Saltreed retro.\n\n-----Original Message-----\nFrom: Fyfe, Elowen\nSubject: Question\n\n{}",
                wrap(
                    "Is the Kestrel freeze still planned for the first week of June?",
                    33,
                    ""
                )
            ),
            false,
            false,
        ),
        (
            "From: block",
            "2030-10-02",
            OV,
            "Should the Marrow runbook move to the new wiki before the audit?",
            format!(
                "Sharing the Pennant seat counts below.\n\nFrom: Vance, Oriel <ovance@example.com>\nSent: Wednesday\n\n{}",
                wrap(
                    "Should the Marrow runbook move to the new wiki before the audit?",
                    28,
                    ""
                )
            ),
            true,
            false,
        ),
        (
            "wrote: header, a third person between",
            "2029-12-03",
            TG,
            "Do the Sorrel quota alarms still page the old storage rotation?",
            format!(
                "Parking passes are at the front desk.\n\nOn Tue, Dec 3, 2029, Gale, Tamsin wrote:\n{}",
                wrap(
                    "Do the Sorrel quota alarms still page the old storage rotation?",
                    35,
                    ">"
                )
            ),
            true,
            false,
        ),
        (
            "wrote: header, the next message, no answer form",
            "2031-09-15",
            CR,
            "Can the Fenwick dashboards keep their old names after the move?",
            format!(
                "Lunch order is in, see the thread.\n\nOn Mon, Sep 15, 2031 Rook, Caspian wrote:\n{}",
                wrap(
                    "Can the Fenwick dashboards keep their old names after the move?",
                    26,
                    "> "
                )
            ),
            false,
            false,
        ),
        // near-misses: these answer
        (
            "on-topic reply above the quote",
            "2031-02-17",
            YS,
            "Will Odalys be the contact for the Lumen handover next sprint?",
            format!(
                "Odalys is the right contact for the Lumen handover.\n\nOn Mon, Feb 17, 2031 Marr, Ysolde wrote:\n{}",
                wrap(
                    "Will Odalys be the contact for the Lumen handover next sprint?",
                    30,
                    "> "
                )
            ),
            true,
            true,
        ),
        (
            "answer form above the quote, next message",
            "2030-06-23",
            CR,
            "Should the Marrow runbook move to the new wiki before the audit?",
            format!(
                "yes, this sprint\n\n{}",
                wrap(
                    "Should the Marrow runbook move to the new wiki before the audit?",
                    28,
                    "> "
                )
            ),
            false,
            true,
        ),
        (
            "on-topic answer above an original message block",
            "2029-04-09",
            EF,
            "Is the Kestrel freeze still planned for the first week of June?",
            format!(
                "The Kestrel freeze moved to July.\n\n-----Original Message-----\nFrom: Fyfe, Elowen\n\n{}",
                wrap(
                    "Is the Kestrel freeze still planned for the first week of June?",
                    33,
                    ""
                )
            ),
            true,
            true,
        ),
    ];
    let mut checked = 0;
    for (name, date, asker, ask, reply, between, answered) in cases {
        let stamps: Vec<String> = (0..3).map(|k| format!("{date}T{:02}:00:00Z", 9 + k)).collect();
        let mut m: Vec<(&str, &str, &str)> = vec![(asker, stamps[0].as_str(), ask)];
        if between {
            m.push((TG, stamps[1].as_str(), "unrelated: who has the projector?"));
        }
        m.push((ME, stamps[2].as_str(), reply.as_str()));
        let d = mail("q", date, "Question", &m);
        let rec = R {
            stated_by: Some(who(asker)),
            ..r("q", "q", &format!("The reader is asked: {ask}"), ask)
        };
        for grow in [0, 5, 30] {
            let w = with_growth(std::slice::from_ref(&d), std::slice::from_ref(&rec), grow);
            let as_of = three_days_after_newest(std::slice::from_ref(&d));
            let (band, basis) = band_basis(&w, &as_of, "q");
            assert!(!band.starts_with("missing"), "{name} (+{grow}): {band}");
            if answered {
                assert!(
                    band == "answered" || band == "done",
                    "{name} (+{grow}): {band} {basis}"
                );
            } else {
                assert_ne!(band, "answered", "{name} (+{grow}): basis {basis}");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 27);
}

/// debt8-fix ASK-3: a courtesy closer (`let me know if you need anything else`, `let me know if you have any questions`, `please ignore
/// my last message`) asks nothing. Two readers took it for a request: RX-5 (it blocked AR-3's `done` of the reader's promise) and
/// RAS-2 (a question ending in one read as a request, which any reply answers). Near-misses: a real request between the promise and
/// `done` (`please send ...`, `let me know when ...`), a request with a closer after it, and a question with a request form (`please`, `could you`).
#[test]
pub(super) fn class_courtesy_closer_asks_nothing() {
    // RX-5 / AR-3: (variant, date, the other person's message between the reader's promise and the reader's `done`, closed)
    let between: Vec<(&str, &str, &str, bool)> = vec![
        (
            "closer, anything else",
            "2029-03-05",
            "Thanks! Let me know if you need anything else.",
            true,
        ),
        (
            "closer, any questions",
            "2030-08-12",
            "great, let me know if you have any questions",
            true,
        ),
        (
            "closer, ignore",
            "2031-01-19",
            "please ignore my last message, wrong thread",
            true,
        ),
        (
            "closer, anything from me",
            "2029-11-24",
            "ok! lmk... let me know if you need anything from me",
            true,
        ),
        // near-misses: a real request asks
        (
            "request",
            "2030-02-02",
            "please send Tamsin the Marrowgate access list",
            false,
        ),
        (
            "let me know when",
            "2031-05-07",
            "let me know when the Pennant schema review is booked",
            false,
        ),
        (
            "request, then a closer",
            "2029-07-30",
            "can you add the Ossory alert too? let me know if you need anything",
            false,
        ),
    ];
    let mut checked = 0;
    for (name, date, msg, closed) in between {
        let q = "I'll update the Kestrel tuning writeup today";
        let d = chat(
            "p",
            date,
            "DM with Ysolde Marr",
            "D05YSOLDE",
            &[
                (YS, "09:00", "where are we on the Kestrel tuning writeup"),
                (ME, "09:02", q),
                (YS, "09:05", msg),
                (ME, "09:20", "done"),
            ],
        );
        let rec = R {
            stated_by: Some("Tull, Brannoc"),
            ..r(
                "o",
                "p",
                "Brannoc will update the Kestrel tuning writeup today.",
                q,
            )
        };
        for grow in [0, 5, 30] {
            let w = with_growth(std::slice::from_ref(&d), std::slice::from_ref(&rec), grow);
            let as_of = format!("{}-12-20", &date[..4]);
            let (band, basis) = band_basis(&w, &as_of, "o");
            if closed {
                assert_eq!(
                    (band.as_str(), basis.as_str()),
                    ("done", "reader_says_done"),
                    "{name} (+{grow})"
                );
            } else {
                assert_ne!(basis, "reader_says_done", "{name} (+{grow}): band {band}");
            }
            checked += 1;
        }
    }
    // RAS-2: (variant, date, the question, answered by an off-topic reply after a third person's message)
    let questions: Vec<(&str, &str, &str, bool)> = vec![
        (
            "question + disregard",
            "2030-10-14",
            "Is the Kestrel freeze still planned for June? (please disregard the earlier ping)",
            false,
        ),
        (
            "question + any questions",
            "2031-04-28",
            "Did the Quarry vendor sign the renewal? let me know if you have any questions",
            false,
        ),
        (
            "question + ignore",
            "2029-05-06",
            "please ignore my last message. Should the Marrow runbook move to the new wiki?",
            false,
        ),
        // near-misses: a request form in the question keeps RAS-1's reading
        (
            "question + please",
            "2030-01-13",
            "Is the Larch export fixed? please check the nightly run",
            true,
        ),
        (
            "could you",
            "2031-11-03",
            "could you check whether the Sorrel alarms page the old rotation?",
            true,
        ),
    ];
    for (k, (name, date, ask, answered)) in questions.into_iter().enumerate() {
        let msgs = [
            (CR, "12:00", ask),
            (TG, "12:10", "unrelated: who has the projector?"),
            (ME, "12:20", "running late, grabbing food first"),
        ];
        let d = if k % 2 == 0 {
            chat("q", date, "Group DM", "C09TRIO", &msgs)
        } else {
            let stamps: Vec<String> = (0..3).map(|h| format!("{date}T{:02}:00:00Z", 9 + h)).collect();
            let m: Vec<(&str, &str, &str)> = msgs
                .iter()
                .enumerate()
                .map(|(h, (a, _, t))| (*a, stamps[h].as_str(), *t))
                .collect();
            mail("q", date, "Question", &m)
        };
        let rec = R {
            stated_by: Some(who(CR)),
            ..r("q", "q", &format!("The reader is asked: {ask}"), ask)
        };
        for grow in [0, 5, 30] {
            let w = with_growth(std::slice::from_ref(&d), std::slice::from_ref(&rec), grow);
            let as_of = three_days_after_newest(std::slice::from_ref(&d));
            let (band, basis) = band_basis(&w, &as_of, "q");
            assert!(!band.starts_with("missing"), "{name} (+{grow}): {band}");
            if answered {
                assert!(
                    band == "answered" || band == "done",
                    "{name} (+{grow}): {band} {basis}"
                );
            } else {
                assert_ne!(band, "answered", "{name} (+{grow}): basis {basis}");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 36);
}

/// debt8-fix ANS-FORM: an away or wait message opened by a weak answer form (`I'm out today, back Monday`, `ok one sec, in a call`) is
/// no answer, and a weak form in the second sentence (`Thanks <A>! I've attached the notes.`) is none either. Near-misses: a strong
/// form with an away clause (`yes, but I'm out today`), a weak form that answers (`I'm the one moving it this week`, `no, it moved to July`, `it's still on
/// for June`), a strong form in the second sentence.
#[test]
pub(super) fn class_away_message_is_no_answer() {
    // (variant, date, asker, the ask, the reader's next message, answered)
    let cases: Vec<(&str, &str, &str, &str, &str, bool)> = vec![
        (
            "out today",
            "2030-02-11",
            YS,
            "Is the Kestrel freeze still planned for June?",
            "I'm out today, back Monday",
            false,
        ),
        (
            "ok one sec",
            "2031-07-21",
            CR,
            "Did the Quarry vendor sign the renewal?",
            "ok one sec, in a call",
            false,
        ),
        (
            "OOO",
            "2029-09-16",
            EF,
            "Should the Marrow runbook move to the new wiki?",
            "I'm OOO until Thursday",
            false,
        ),
        (
            "in a meeting",
            "2030-05-05",
            OV,
            "Are the Sorrel alarms paging the new rotation?",
            "we're in a meeting, brb",
            false,
        ),
        (
            "day off",
            "2031-03-02",
            TG,
            "Is the Larch export fixed?",
            "it's my day off, back tomorrow",
            false,
        ),
        (
            "second sentence",
            "2029-12-08",
            YS,
            "Is the Pennant review booked for Friday?",
            "Thanks Ysolde! I've attached the notes.",
            false,
        ),
        // near-misses: these answer
        (
            "strong form with an away clause",
            "2030-08-24",
            CR,
            "Did the Quarry vendor sign the renewal?",
            "yes, but I'm out today",
            true,
        ),
        (
            "weak form that answers",
            "2031-10-12",
            EF,
            "Is anyone on the Marrow runbook move?",
            "I'm the one moving it this week",
            true,
        ),
        (
            "no, moved",
            "2029-04-27",
            OV,
            "Is the Kestrel freeze still planned for June?",
            "no, it moved to July",
            true,
        ),
        (
            "it's still on",
            "2030-11-30",
            TG,
            "Is the Saltreed review still on?",
            "it's still on for Thursday",
            true,
        ),
        (
            "strong form, second sentence",
            "2031-01-18",
            YS,
            "Is the Lumen panel ready?",
            "Thanks Ysolde! Yes, it shipped.",
            true,
        ),
    ];
    let mut checked = 0;
    for (k, (name, date, asker, ask, reply, answered)) in cases.into_iter().enumerate() {
        let msgs = [(asker, "12:00", ask), (ME, "12:20", reply)];
        let d = if k % 2 == 0 {
            chat("q", date, "DM with the asker", "D05ASK", &msgs)
        } else {
            let stamps: Vec<String> = (0..2).map(|h| format!("{date}T{:02}:00:00Z", 9 + h)).collect();
            let m: Vec<(&str, &str, &str)> = msgs
                .iter()
                .enumerate()
                .map(|(h, (a, _, t))| (*a, stamps[h].as_str(), *t))
                .collect();
            mail("q", date, "Question", &m)
        };
        let rec = R {
            stated_by: Some(who(asker)),
            ..r("q", "q", &format!("The reader is asked: {ask}"), ask)
        };
        for grow in [0, 5, 30] {
            let w = with_growth(std::slice::from_ref(&d), std::slice::from_ref(&rec), grow);
            let as_of = three_days_after_newest(std::slice::from_ref(&d));
            let (band, basis) = band_basis(&w, &as_of, "q");
            assert!(!band.starts_with("missing"), "{name} (+{grow}): {band}");
            if answered {
                assert!(
                    band == "answered" || band == "done",
                    "{name} (+{grow}): {band} {basis}"
                );
            } else {
                assert_ne!(band, "answered", "{name} (+{grow}): basis {basis}");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 33);
}

#[test]
pub(super) fn class_conditional_offer_released_when_another_takes_it() {
    // (variant, date, counterpart, the reader's offer, the messages after it (author, text), released)
    type Case = (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        Vec<(&'static str, &'static str)>,
        bool,
    );
    let cases: Vec<Case> = vec![
        (
            "thank you, stand-in named in the condition",
            "2030-09-28",
            YS,
            "should the Lumen ops shift need a host while Elowen and Oriel travel, in case they do I can host it.",
            vec![(EF, "I can do it"), (YS, "Thank you Elowen!")],
            true,
        ),
        (
            "done @stand-in",
            "2029-04-14",
            CR,
            "I can cover the Kestrel review if Tamsin cannot make it.",
            vec![
                (TG, "I'll take it"),
                (CR, "Done @Tamsin Gale! updated the rotation"),
            ],
            true,
        ),
        (
            "will take it",
            "2031-02-09",
            OV,
            "I can run the Sorrel demo, provided Elowen is out that week.",
            vec![(OV, "Elowen will take it, she is back Monday.")],
            true,
        ),
        (
            "took the shift, a later replier",
            "2030-12-01",
            YS,
            "I can do the Marrow on-call swap unless someone else wants it.",
            vec![(TG, "happy to"), (YS, "Tamsin took the shift, thanks both")],
            true,
        ),
        // near-misses
        (
            "unconditional promise, thanks to another",
            "2029-08-19",
            CR,
            "I will host the Quarry sync on Friday.",
            vec![(TG, "nice"), (CR, "Thank you Tamsin!")],
            false,
        ),
        (
            "counterpart thanks the reader",
            "2031-06-03",
            YS,
            "in case Elowen and Oriel are both away I can host the Pennant shift.",
            vec![(YS, "Thank you Brannoc!")],
            false,
        ),
        (
            "a question",
            "2030-05-05",
            OV,
            "if Tamsin is out I can cover the Larch review.",
            vec![(OV, "can Tamsin take it instead?")],
            false,
        ),
        (
            "a third person's credit",
            "2029-10-30",
            CR,
            "if Elowen cannot make it I can run the Saltreed demo.",
            vec![(OV, "Thank you Elowen!")],
            false,
        ),
        (
            "the stand-in alone",
            "2031-03-17",
            YS,
            "Quillon shift: I can host it, depending on whether Oriel and Tamsin get back in time.",
            vec![(OV, "I can do it")],
            false,
        ),
    ];
    let mut checked = 0;
    for (i, (name, date, cp, offer, after, released)) in cases.into_iter().enumerate() {
        let times = ["10:20", "10:30", "10:40", "10:50"];
        let opener = "can someone cover this one? I have a conflict.";
        let mut msgs: Vec<(&str, &str, &str)> = vec![(cp, "10:00", opener), (ME, "10:10", offer)];
        for (k, (a, t)) in after.iter().enumerate() {
            msgs.push((a, times[k], t));
        }
        let chan = ["#lumen-ops", "#kestrel-leads", "Group DM"][i % 3];
        let d = chat("o", date, chan, "C07OFF", &msgs);
        let rec = R {
            stated_by: Some("Tull, Brannoc"),
            ..r("o", "o", &format!("Brannoc Tull offers: {offer}"), offer)
        };
        for grow in [0, 5, 30] {
            let w = with_growth(std::slice::from_ref(&d), std::slice::from_ref(&rec), grow);
            let as_of = three_days_after_newest(std::slice::from_ref(&d));
            let (band, basis) = band_basis(&w, &as_of, "o");
            assert!(!band.starts_with("missing"), "{name} (+{grow}): {band}");
            assert_eq!(
                band == "done" && basis == "released",
                released,
                "{name} (+{grow}): {band} / {basis}"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 27);
}

/// a10-resid TG-1: the reader's reply reports the item finished (AC-1c `answer_says_done`), but the asker's own later message says it
/// is still open (`It is still open`, `This one is still pending`, `the Larch ticket remains open`): the reply closes nothing and the
/// ask stays `answered`. Near-misses: the asker thanks; the asker's still-open sentence is about something else; the asker asks (`Is
/// it still open?`); the asker says it is open and later that it is closed; the asker's still-open came before the reply.
#[test]
pub(super) fn class_asker_contradicts_done_reply() {
    // (variant, date, asker, the ask, the messages after it (author, text), done)
    type Case = (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        Vec<(&'static str, &'static str)>,
        bool,
    );
    let cases: Vec<Case> = vec![
        (
            "mail, it is still open",
            "2030-02-11",
            YS,
            "Please deploy the Pennant export fix to the archive hosts.",
            vec![
                (ME, "The Pennant export fix was deployed this morning."),
                (
                    YS,
                    "It is still open on my side, the archive hosts show the old build.",
                ),
            ],
            false,
        ),
        (
            "third person between, this one is still pending",
            "2031-04-07",
            CR,
            "Please close the Kestrel audit item before the review.",
            vec![
                (ME, "Closed the Kestrel audit item."),
                (CR, "This one is still pending in the tracker for me."),
            ],
            false,
        ),
        (
            "mail, an item word, not deployed",
            "2029-06-18",
            EF,
            "Please roll out the Marrow cache change to the west fleet.",
            vec![
                (ME, "Done, the Marrow cache change is rolled out."),
                (
                    EF,
                    "Thanks. The Marrow cache change is still not deployed on the west fleet though.",
                ),
            ],
            false,
        ),
        (
            "it's still open, lower case",
            "2030-09-23",
            OV,
            "Please merge the Saltreed config PR today.",
            vec![
                (ME, "The Saltreed config PR was merged."),
                (OV, "hmm it's still open when I look at it"),
            ],
            false,
        ),
        (
            "mail, that is still unresolved",
            "2031-01-13",
            TG,
            "Please resolve the Larch billing finding for our team.",
            vec![
                (ME, "I resolved the Larch billing finding yesterday."),
                (
                    TG,
                    "That is still unresolved for us. Can you check with your team?",
                ),
            ],
            false,
        ),
        (
            "remains open",
            "2029-11-05",
            YS,
            "Please close the Quarry renewal ticket once it is signed.",
            vec![
                (ME, "Closed the Quarry renewal ticket."),
                (YS, "The Quarry renewal ticket remains open in the queue."),
            ],
            false,
        ),
        // near-misses: the reply's `done` stands
        (
            "the asker thanks",
            "2030-02-12",
            YS,
            "Please deploy the Pennant export fix to the archive hosts.",
            vec![
                (ME, "The Pennant export fix was deployed this morning."),
                (YS, "Thanks, looks good."),
            ],
            true,
        ),
        (
            "still open about something else",
            "2031-04-08",
            CR,
            "Please close the Kestrel audit item before the review.",
            vec![
                (ME, "Closed the Kestrel audit item."),
                (CR, "The cafeteria is still open late today."),
            ],
            true,
        ),
        (
            "the asker asks",
            "2029-06-19",
            EF,
            "Please roll out the Marrow cache change to the west fleet.",
            vec![
                (ME, "Done, the Marrow cache change is rolled out."),
                (EF, "Is it still open in the tracker?"),
            ],
            true,
        ),
        (
            "open, then closed",
            "2030-09-24",
            OV,
            "Please merge the Saltreed config PR today.",
            vec![
                (ME, "The Saltreed config PR was merged."),
                (OV, "hmm it's still open when I look at it"),
                (OV, "ah, the Saltreed config PR is merged now, thanks"),
            ],
            true,
        ),
        (
            "still open before the reply",
            "2031-01-14",
            TG,
            "Please resolve the Larch billing finding for our team.",
            vec![
                (TG, "It is still open on our dashboard."),
                (ME, "I resolved the Larch billing finding just now."),
            ],
            true,
        ),
    ];
    let mut checked = 0;
    for (k, (name, date, asker, ask, after, done)) in cases.into_iter().enumerate() {
        // odd variants: a third person writes after the reader's reply (another position in the thread)
        let mut msgs: Vec<(&str, &str)> = vec![(asker, ask)];
        for (h, m) in after.into_iter().enumerate() {
            msgs.push(m);
            if k % 2 == 1 && h == 0 {
                msgs.push((NH, "Adding the room booking for Thursday here."));
            }
        }
        let stamps: Vec<String> = (0..msgs.len())
            .map(|h| format!("{date}T{:02}:00:00Z", 9 + h))
            .collect();
        let m: Vec<(&str, &str, &str)> = msgs
            .iter()
            .enumerate()
            .map(|(h, (a, t))| (*a, stamps[h].as_str(), *t))
            .collect();
        let d = mail(
            "q",
            date,
            if k % 3 == 0 { "Request" } else { "Re: follow-up" },
            &m,
        );
        let rec = R {
            stated_by: Some(who(asker)),
            ..r("q", "q", ask, ask)
        };
        for grow in [0, 5, 30] {
            let w = with_growth(std::slice::from_ref(&d), std::slice::from_ref(&rec), grow);
            let as_of = three_days_after_newest(std::slice::from_ref(&d));
            let (band, basis) = band_basis(&w, &as_of, "q");
            if done {
                assert_eq!(
                    (band.as_str(), basis.as_str()),
                    ("done", "answer_says_done"),
                    "{name} (+{grow})"
                );
            } else {
                assert_eq!(band, "answered", "{name} (+{grow}): basis {basis}");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 33);
}

/// debt9-fix TG-2: the asker's later "still open" in the ask's thread voids every closer of that thread said on or before the
/// reader's reply, not only AC-1c's `answer_says_done`: a done record of the reader's reply (AC-1 `done`) and, in a chat, the
/// reply that answers an information question (A6-4 `answered_question`). Mail and chat, 6 variants, the asker's later message in
/// several wordings; near-misses: the asker thanks (the record closes it), the asker's still-open is about something else, the
/// asker reports it closed after saying it was open.
#[test]
pub(super) fn class_asker_still_open_voids_every_closer() {
    // (variant, date, asker, the ask, the reader's reply, the record of the reply, the asker's later message, chat, done)
    type Case = (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        bool,
        bool,
    );
    let cases: Vec<Case> = vec![
        (
            "mail, a done record of the reply, it is still open",
            "2030-02-11",
            YS,
            "Please deploy the Pennant export fix to the archive hosts.",
            "The Pennant export fix was deployed this morning.",
            "Brannoc deployed the Pennant export fix to the archive hosts.",
            "It is still open on my side, the archive hosts show the old build.",
            false,
            false,
        ),
        (
            "mail, a done record, this one is still pending",
            "2031-04-07",
            CR,
            "Please close the Kestrel audit item before the review.",
            "Closed the Kestrel audit item.",
            "Brannoc closed the Kestrel audit item.",
            "This one is still pending in the tracker for me.",
            false,
            false,
        ),
        (
            "mail, a done record, an item word still not deployed",
            "2029-06-18",
            EF,
            "Please roll out the Marrow cache change to the west fleet.",
            "Done, the Marrow cache change is rolled out.",
            "Brannoc rolled out the Marrow cache change to the west fleet.",
            "Thanks. The Marrow cache change is still not deployed on the west fleet though.",
            false,
            false,
        ),
        (
            "chat, an information question answered, it is still open",
            "2030-09-23",
            OV,
            "Can I get confirmation that Saltreed has capacity for the gamma build?",
            "Yes, Saltreed has acked capacity for the gamma build.",
            "",
            "hmm it's still open, the Saltreed capacity is not in the plan",
            true,
            false,
        ),
        (
            "chat, an information question, that is still unresolved",
            "2031-01-13",
            TG,
            "Could you find out if the Larch authors use the new billing template?",
            "so probably no, the Larch authors still use the old one",
            "",
            "That is still unresolved for us, the Larch billing template is not settled.",
            true,
            false,
        ),
        (
            "mail, a done record, remains open",
            "2029-11-05",
            YS,
            "Please close the Quarry renewal ticket once it is signed.",
            "Closed the Quarry renewal ticket.",
            "Brannoc closed the Quarry renewal ticket.",
            "The Quarry renewal ticket remains open in the queue.",
            false,
            false,
        ),
        // near-misses: the closer stands
        (
            "mail, a done record, the asker thanks",
            "2030-02-12",
            YS,
            "Please deploy the Pennant export fix to the archive hosts.",
            "The Pennant export fix was deployed this morning.",
            "Brannoc deployed the Pennant export fix to the archive hosts.",
            "Thanks, looks good.",
            false,
            true,
        ),
        (
            "chat, an information question, still open about something else",
            "2030-09-24",
            OV,
            "Can I get confirmation that Saltreed has capacity for the gamma build?",
            "Yes, Saltreed has acked capacity for the gamma build.",
            "",
            "The cafeteria is still open late today.",
            true,
            true,
        ),
        (
            "mail, a done record, open then closed by the asker",
            "2031-04-08",
            CR,
            "Please close the Kestrel audit item before the review.",
            "Closed the Kestrel audit item.",
            "Brannoc closed the Kestrel audit item.",
            "ah, the Kestrel audit item is closed now, thanks",
            false,
            true,
        ),
    ];
    let mut checked = 0;
    for (k, (name, date, asker, ask, reply, record, later, is_chat, done)) in cases.into_iter().enumerate() {
        let d = if is_chat {
            chat(
                "q",
                date,
                [
                    "DM with Oriel Vance",
                    "DM with Tamsin Gale",
                    "DM with Oriel Vance",
                ][k % 3],
                "C09OPN",
                &[
                    (asker, "10:00", ask),
                    (ME, "10:10", reply),
                    (asker, "10:20", later),
                ],
            )
        } else {
            let stamps = [
                format!("{date}T09:00:00Z"),
                format!("{date}T10:00:00Z"),
                format!("{date}T11:00:00Z"),
            ];
            mail(
                "q",
                date,
                if k % 2 == 0 { "Request" } else { "Re: follow-up" },
                &[
                    (asker, stamps[0].as_str(), ask),
                    (ME, stamps[1].as_str(), reply),
                    (asker, stamps[2].as_str(), later),
                ],
            )
        };
        // a chat ask's record reports the asking (`<asker> asks Brannoc ...`), as the extractor writes it
        let said = format!(
            "{} asks Brannoc: {ask}",
            who(asker).split(", ").nth(1).unwrap_or("")
        );
        let mut recs = vec![R {
            stated_by: Some(who(asker)),
            ..r("q", "q", if is_chat { &said } else { ask }, ask)
        }];
        if !record.is_empty() {
            recs.push(R {
                status: "done",
                stated_by: Some("Tull, Brannoc"),
                ..r("qd", "q", record, reply)
            });
        }
        for grow in [0, 5, 30] {
            let w = with_growth(std::slice::from_ref(&d), &recs, grow);
            let as_of = three_days_after_newest(std::slice::from_ref(&d));
            let (band, basis) = band_basis(&w, &as_of, "q");
            if done {
                assert_eq!(band, "done", "{name} (+{grow}): basis {basis}");
            } else {
                assert_eq!(band, "answered", "{name} (+{grow}): basis {basis}");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 27);
}

/// debt9-fix TG-SUBJ: TG-1's "the item itself" subject (`It`, `This`, `That`, `This one`) starts the asker's sentence, after at most
/// one interjection; a pronoun inside another clause is not the item, so the reply's done stands. Mail threads: the class forms
/// (`Well, it is still open`, `ok this one is still pending`, `so that's still unresolved`) keep the ask `answered`; near misses
/// (`The badge renewal, it is still open.`, `the part that is still waiting on the vendor's other team is theirs`, `I think it is still
/// raining over there`) leave it `done`.
#[test]
pub(super) fn class_item_subject_starts_the_sentence() {
    // (variant, date, asker, the ask, the reader's reply, the asker's later message, done)
    let cases: [(&str, &str, &str, &str, &str, &str, bool); 7] = [
        (
            "well, it is still open",
            "2030-03-04",
            YS,
            "Please close the Brisk intake ticket today.",
            "Closed the Brisk intake ticket.",
            "Well, it is still open on the board.",
            false,
        ),
        (
            "ok this one is still pending",
            "2031-05-12",
            CR,
            "Please merge the Ivel parser PR before Friday.",
            "The Ivel parser PR was merged.",
            "ok this one is still pending for us",
            false,
        ),
        (
            "so that's still unresolved",
            "2029-09-21",
            EF,
            "Please resolve the Ossory quota finding for our team.",
            "I resolved the Ossory quota finding.",
            "so that's still unresolved in the tracker",
            false,
        ),
        // near misses: the pronoun is not the sentence's subject
        (
            "another clause's pronoun",
            "2030-03-05",
            YS,
            "Please close the Brisk intake ticket today.",
            "Closed the Brisk intake ticket.",
            "Thanks for closing it. The badge renewal, it is still open.",
            true,
        ),
        (
            "a relative clause",
            "2031-05-13",
            CR,
            "Please merge the Ivel parser PR before Friday.",
            "The Ivel parser PR was merged.",
            "Great, the part that is still waiting on the vendor's other team is theirs.",
            true,
        ),
        (
            "an embedded clause",
            "2029-09-22",
            EF,
            "Please resolve the Ossory quota finding for our team.",
            "I resolved the Ossory quota finding.",
            "Thanks! I think it is still raining over there.",
            true,
        ),
        (
            "a pronoun late in the sentence",
            "2030-11-30",
            OV,
            "Please deploy the Pellow export fix to the west hosts.",
            "The Pellow export fix was deployed.",
            "Thanks, and I hope that is still the plan for the east hosts next week.",
            true,
        ),
    ];
    let mut checked = 0;
    for (k, (name, date, asker, ask, reply, later, done)) in cases.into_iter().enumerate() {
        let stamps = [
            format!("{date}T09:00:00Z"),
            format!("{date}T10:00:00Z"),
            format!("{date}T11:00:00Z"),
        ];
        let d = mail(
            "q",
            date,
            if k % 2 == 0 { "Request" } else { "Re: follow-up" },
            &[
                (asker, stamps[0].as_str(), ask),
                (ME, stamps[1].as_str(), reply),
                (asker, stamps[2].as_str(), later),
            ],
        );
        let rec = R {
            stated_by: Some(who(asker)),
            ..r("q", "q", ask, ask)
        };
        for grow in [0, 5, 30] {
            let w = with_growth(std::slice::from_ref(&d), std::slice::from_ref(&rec), grow);
            let as_of = three_days_after_newest(std::slice::from_ref(&d));
            let (band, basis) = band_basis(&w, &as_of, "q");
            if done {
                assert_eq!(
                    (band.as_str(), basis.as_str()),
                    ("done", "answer_says_done"),
                    "{name} (+{grow})"
                );
            } else {
                assert_eq!(band, "answered", "{name} (+{grow}): basis {basis}");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 21);
}
