//! Class tests of reextract-fix (DECISIONS RX-1..RX-6): read-side `my_asks` rules from the AX-1 re-extraction rehearsal, read through
//! `commitments.asks` as the product does. Synthetic worlds: invented people, products and channels, years 2029-2031, each at 0, 5
//! and 30 unrelated documents.
//!
//! - `class_same_item_report_of_ask_or_unshared_context_closes_nothing` (RX-1, RX-2): an open ask (made in a chat, a mail or a
//!   ticket) is not closed `same_item` by a finished record that reports another person's ask (`<A> asked <B> to ...`, `<A>
//!   requested that <B> ...`, `<A> wants <B> to ...`; the same asker's other request), nor by a finished record of another conversation that shares no person
//!   besides the reader and no object with it. Near-misses that still close: a completion in a later document of the same channel, a
//!   completion that names the asker, the same asker's own record told again, a completion naming the same change id, and a finished
//!   report of a meeting action item (no asker known) that names its subject.
//! - `class_own_plan_not_answered_by_own_message` (RX-3): the reader's own action stated by the reader, which nobody asked for and
//!   which names nobody it is for, is not `answered` by the reader's later message on it; a promise made to someone's ask, a promise
//!   for a named person, an action stated by someone else and a later message saying it is finished still read as before. debt8-fix
//!   RX3-AC8: only in a conversation without one audience (a channel, a group DM where two others wrote); the same plan in a DM or in
//!   a group DM where one other person wrote is answered (near-misses).
//! - `class_reader_done_after_another_request_finishes_nothing` (RX-5): AR-3's bare `done` of the reader closes the reader's promise only
//!   when nobody asked anything in between; a request without a question mark (`can you ...`, `please ...`, `pls ...`, `let me know ...`)
//!   asks too. Near-misses: thanks, a statement.
//! - `class_waiting_ask_not_finished_by_reader_record` (RX-6): an ask another person owns (by registry id, a registry surface or a
//!   `Last, First` surface) is not closed `same_item` by the reader's own finished record, nor by a third person's; the owner's record
//!   (registry id) and, for the reader's own ask, the reader's record still close it.
//! - `class_first_message_ask_answered_by_reader_reply` (RX-4): an ask in a chat's first message (which the `Subject:` repeats) is
//!   `answered` by the reader's later reply in the thread; a reply that is only a reaction (`Lol`, `haha`, an emoji) answers nothing,
//!   and an ask with no later reply of the reader stays in its band.

#![allow(clippy::too_many_lines)] // tables of synthetic variants

use super::xd_cases::{CR, ME, YS, band_basis, chat, mail, ticket, with_growth};
use super::{D, R, r};

const EF: &str = "Fyfe, Elowen <efyfe@example.com>";
const OV: &str = "Vance, Oriel <ovance@example.com>";

/// The ask of every RX-1/RX-2 world: Ysolde asks the reader for the writeup (`id_code`: naming a change id), or (`golden`) for some
/// of a person's time to build a data set.
fn ask(kind: &str, date: &'static str, id_code: bool, golden: bool) -> (D, R) {
    let tail = if id_code { " (CHG-30117)" } else { "" };
    let (q, text, subject) = if golden {
        (
            "Could we borrow two afternoons of her time this sprint (with Tamsin before her leave) to help label the test corpus for the ranking work?".to_string(),
            "Brannoc Tull is asked to lend two afternoons of Oriel's time this sprint, with Tamsin before her leave, to help label the test corpus for KESTREL ranking.".to_string(),
            "test corpus",
        )
    } else {
        (
            format!("can you send me the Kestrel tuning writeup for the Lumen rollout{tail}?"),
            format!("Ysolde asked Brannoc to send the Kestrel tuning writeup for the Lumen rollout{tail}."),
            "tuning writeup",
        )
    };
    let d = match kind {
        "chat" => chat(
            "ask",
            date,
            "DM with Ysolde Marr",
            "D01YSOLDE",
            &[(YS, "09:00", &q), (CR, "09:01", "unrelated: lunch at noon?")],
        ),
        "mail" => mail(
            "ask",
            date,
            "Lumen rollout notes",
            &[(YS, &format!("{date}T09:00:00Z"), &q)],
        ),
        "meeting" => super::doc(
            "ask",
            "meeting-summary",
            date,
            "Lumen weekly sync",
            "Action items:\n- Brannoc to send the Kestrel tuning writeup for the Lumen rollout",
        ),
        _ => ticket("ask", date, "Lumen rollout writeup", &q, &[]),
    };
    let rec = if kind == "meeting" {
        // a meeting's action item: nobody is named as its asker
        R {
            subject: Some(subject),
            ..r(
                "a",
                "ask",
                "Brannoc to send the Kestrel tuning writeup for the Lumen rollout.",
                "Brannoc to send the Kestrel tuning writeup for the Lumen rollout",
            )
        }
    } else {
        R {
            stated_by: Some("Marr, Ysolde"),
            subject: Some(subject),
            ..r("a", "ask", &text, &q)
        }
    };
    (d, rec)
}

/// A later document of another conversation (a DM with Caspian), or of the ask's channel, holding nothing of the item in its text:
/// the stored record carries the words.
fn later_doc(date: &'static str, same_channel: bool) -> D {
    if same_channel {
        chat(
            "later",
            date,
            "DM with Ysolde Marr",
            "D01YSOLDE",
            &[(YS, "15:00", "thanks!")],
        )
    } else {
        chat(
            "later",
            date,
            "DM with Caspian Rook",
            "D09CASPIAN",
            &[(CR, "15:00", "thanks!")],
        )
    }
}

fn done_rec(text: &str, stated_by: Option<&'static str>) -> R {
    R {
        status: "done",
        stated_by,
        ..r("c", "later", text, "thanks!")
    }
}

#[test]
pub(super) fn class_same_item_report_of_ask_or_unshared_context_closes_nothing() {
    // (variant, ask kind, the ask names a change id, later doc in the ask's channel, the finished record's text, its stated_by, closes)
    type Case = (
        &'static str,
        &'static str,
        bool,
        bool,
        &'static str,
        Option<&'static str>,
        bool,
    );
    let mut cases: Vec<Case> = Vec::new();
    for kind in ["chat", "mail", "ticket"] {
        // RX-1 (and RX-2): another person's ask, reported, in another conversation
        cases.push((
            "report asked-to, other conversation",
            kind,
            false,
            false,
            "Caspian asked Brannoc to send the Kestrel tuning writeup for the Lumen rollout.",
            Some("Rook, Caspian"),
            false,
        ));
        cases.push((
            "report requested-that, other conversation",
            kind,
            false,
            false,
            "Caspian requested that Brannoc send the Kestrel tuning writeup for the Lumen rollout.",
            Some("Rook, Caspian"),
            false,
        ));
        cases.push((
            "report asks-B-and-C-to, other conversation",
            kind,
            false,
            false,
            "Oriel asks Brannoc and Tamsin to send the Kestrel tuning writeup for the Lumen rollout.",
            Some("Vance, Oriel"),
            false,
        ));
        // RX-1 alone: the record shares a person with the ask (Ysolde), but it reports Caspian's ask
        cases.push((
            "report wants-to naming the asker",
            kind,
            false,
            false,
            "Caspian wants Brannoc to send Ysolde the Kestrel tuning writeup for the Lumen rollout.",
            Some("Rook, Caspian"),
            false,
        ));
        // RX-2 alone: a completion of another conversation that shares no person and no object
        cases.push((
            "golden: completion, other conversation, nothing shared",
            kind,
            false,
            false,
            "Brannoc wrote up the escalation notes for the KESTREL release in two regions.",
            Some("Tull, Brannoc"),
            false,
        ));
        cases.push((
            "golden: report asked-to, other conversation",
            kind,
            false,
            false,
            "Caspian asked Brannoc to write up the escalation notes for the KESTREL release in two regions.",
            Some("Rook, Caspian"),
            false,
        ));
        // RX-1: the same asker's other request (it does not name the ask's subject) finishes nothing of this one
        cases.push((
            "the same asker's other request",
            kind,
            false,
            false,
            "Ysolde asked Brannoc to send the Lumen rollout status and the Kestrel dashboard link before the Friday review; Brannoc sent both.",
            Some("Marr, Ysolde"),
            false,
        ));
        // near-misses that still close
        cases.push((
            "golden: completion naming the subject",
            kind,
            false,
            false,
            "Brannoc lent Oriel's time to label the KESTREL test corpus.",
            Some("Tull, Brannoc"),
            true,
        ));
        cases.push((
            "completion naming the asker",
            kind,
            false,
            false,
            "Brannoc sent Ysolde the Kestrel tuning writeup for the Lumen rollout.",
            Some("Tull, Brannoc"),
            true,
        ));
        cases.push((
            "the same asker's record told again",
            kind,
            false,
            false,
            "Ysolde asked Brannoc to send the Kestrel tuning writeup for the Lumen rollout; Brannoc sent it.",
            Some("Marr, Ysolde"),
            true,
        ));
        cases.push((
            "completion naming the same change id",
            kind,
            true,
            false,
            "Brannoc sent the Kestrel tuning writeup for the Lumen rollout (CHG-30117).",
            Some("Tull, Brannoc"),
            true,
        ));
    }
    // an ask whose asker is unknown (a meeting's action item) is closed by a finished record of it that reports someone's ask and
    // names its subject (RX-2 decides), not by one that shares only vocabulary
    cases.push((
        "unknown asker, a finished report naming the subject",
        "meeting",
        false,
        false,
        "Caspian asked Brannoc to send the Kestrel tuning writeup for the Lumen rollout; it is done.",
        Some("Rook, Caspian"),
        true,
    ));
    cases.push((
        "unknown asker, a finished report of other words",
        "meeting",
        false,
        false,
        "Caspian asked Brannoc to send the Lumen rollout notes for the Kestrel tuning review.",
        Some("Rook, Caspian"),
        false,
    ));
    // a real completion in a later document of the ask's own chat channel
    cases.push((
        "completion, later day of the same channel",
        "chat",
        false,
        true,
        "Brannoc sent the Kestrel tuning writeup for the Lumen rollout.",
        Some("Tull, Brannoc"),
        true,
    ));
    // a report of another person's ask in the same channel still finishes nothing of this one
    cases.push((
        "report asked-to, same channel",
        "chat",
        false,
        true,
        "Caspian asked Brannoc to send the Kestrel tuning writeup for the Lumen rollout.",
        Some("Rook, Caspian"),
        false,
    ));
    let dates: [(&str, &str); 3] = [
        ("2029-05-06", "2029-05-11"),
        ("2030-09-14", "2030-09-15"),
        ("2031-02-02", "2031-02-09"),
    ];
    let mut checked = 0;
    for (i, (name, kind, code, same_channel, text, by, closes)) in cases.into_iter().enumerate() {
        let (d1, d2) = dates[i % dates.len()];
        let (ad, ar) = ask(kind, d1, code, name.starts_with("golden:"));
        let docs = vec![ad, later_doc(d2, same_channel)];
        let recs = vec![ar, done_rec(text, by)];
        for grow in [0, 5, 30] {
            let w = with_growth(&docs, &recs, grow);
            let as_of = format!("{}-12-28", &d2[..4]);
            let (band, basis) = band_basis(&w, &as_of, "a");
            if closes {
                assert_eq!(
                    (band.as_str(), basis.as_str()),
                    ("done", "same_item"),
                    "{name} ({kind}, +{grow})"
                );
            } else {
                assert_ne!(basis, "same_item", "{name} ({kind}, +{grow}): band {band}");
                assert_ne!(band, "done", "{name} ({kind}, +{grow}): basis {basis}");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 37 * 3);
}

#[test]
pub(super) fn class_own_plan_not_answered_by_own_message() {
    // (variant, date, the row's text, its stated_by, the reader's later message, the conversation, the band wanted). The conversation
    // (debt8-fix RX3-AC8): a channel or a group DM where two others wrote has no one audience; a DM, or a group DM where one other
    // person wrote, is said to that person, so the plan is not unasked (AC-8 answers it).
    type Case = (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        Conv,
        &'static str,
    );
    let q = "will be drafting the Kestrel tuning writeup first";
    let cases: [Case; 13] = [
        (
            "own plan, later talk",
            "2029-03-12",
            "Brannoc will draft the Kestrel tuning writeup and then the Lumen layout.",
            "Tull, Brannoc",
            "for the Kestrel tuning writeup the Lumen numbers come from the staging run",
            Conv::Channel,
            "undated",
        ),
        (
            "own plan, later talk, other wording",
            "2030-06-03",
            "Brannoc will first draft the Kestrel tuning writeup, then the Lumen layout.",
            "Tull, Brannoc",
            "the Kestrel tuning writeup should probably mention Lumen as well",
            Conv::GroupTwo,
            "undated",
        ),
        (
            "own plan, later talk, a year on",
            "2031-01-20",
            "Brannoc will first draft the Kestrel tuning writeup, then the Lumen layout.",
            "Tull, Brannoc",
            "I think the Kestrel tuning writeup should mention Lumen too",
            Conv::Channel,
            "undated",
        ),
        (
            "own plan, later talk, channel",
            "2029-10-07",
            "Brannoc will draft the Kestrel tuning writeup and then the Lumen layout.",
            "Tull, Brannoc",
            "for the Kestrel tuning writeup the Lumen numbers come from last week",
            Conv::GroupTwo,
            "undated",
        ),
        // near-misses (RX3-AC8): the same plan said to one person is answered by the reader's later message
        (
            "own plan in a DM",
            "2030-08-19",
            "Brannoc will draft the Kestrel tuning writeup and then the Lumen layout.",
            "Tull, Brannoc",
            "for the Kestrel tuning writeup the Lumen numbers come from the staging run",
            Conv::Dm,
            "answered",
        ),
        (
            "own plan in a DM, other wording",
            "2031-06-02",
            "Brannoc will first draft the Kestrel tuning writeup, then the Lumen layout.",
            "Tull, Brannoc",
            "I think the Kestrel tuning writeup should mention Lumen too",
            Conv::Dm,
            "answered",
        ),
        (
            "own plan in a group DM where one other wrote",
            "2029-05-27",
            "Brannoc will draft the Kestrel tuning writeup and then the Lumen layout.",
            "Tull, Brannoc",
            "the Kestrel tuning writeup should probably mention Lumen as well",
            Conv::GroupOne,
            "answered",
        ),
        // near-misses: someone asked, so the reader's later message answers
        (
            "promise to an ask (asked how)",
            "2030-02-17",
            "Ysolde asked how the Kestrel tuning writeup is going; Brannoc will draft it first.",
            "Tull, Brannoc",
            "the Kestrel tuning writeup can live in the Lumen folder for now",
            Conv::Channel,
            "answered",
        ),
        (
            "promise to an ask (asked to)",
            "2031-04-08",
            "Ysolde asked Brannoc to draft the Kestrel tuning writeup first; Brannoc agreed.",
            "Tull, Brannoc",
            "the Kestrel tuning writeup can live in the Lumen folder for now",
            Conv::GroupTwo,
            "answered",
        ),
        (
            "promise for a named person",
            "2031-09-09",
            "Brannoc will draft the Kestrel tuning writeup and then the Lumen layout for Ysolde.",
            "Tull, Brannoc",
            "for the Kestrel tuning writeup the Lumen numbers come from last week",
            Conv::Channel,
            "answered",
        ),
        (
            "stated by someone else",
            "2029-08-25",
            "Brannoc will draft the Kestrel tuning writeup first and then revisit the Lumen layout.",
            "Marr, Ysolde",
            "the Kestrel tuning writeup can live in the Lumen folder for now",
            Conv::Channel,
            "answered",
        ),
        (
            "own plan, later message says finished",
            "2030-11-11",
            "Brannoc will draft the Kestrel tuning writeup and then the Lumen layout.",
            "Tull, Brannoc",
            "done!",
            Conv::Channel,
            "done",
        ),
        (
            "own plan in a DM, later message says finished",
            "2029-12-10",
            "Brannoc will draft the Kestrel tuning writeup and then the Lumen layout.",
            "Tull, Brannoc",
            "done!",
            Conv::Dm,
            "done",
        ),
    ];
    let mut checked = 0;
    for (name, date, text, by, later, conv, want) in cases {
        let author_q = if by == "Tull, Brannoc" { ME } else { YS };
        let (chan, id) = match conv {
            Conv::Channel => ("#kestrel-tuning", "C07KESTR"),
            Conv::Dm => ("DM with Ysolde Marr", "D02YSOLDE"),
            Conv::GroupOne | Conv::GroupTwo => ("Group DM with Ysolde Marr, Caspian Rook", "G03TRIO"),
        };
        let mut msgs = vec![
            (YS, "10:00", "what comes first for you this week?"),
            (author_q, "10:02", q),
            (YS, "10:03", "makes sense"),
        ];
        if matches!(conv, Conv::Channel | Conv::GroupTwo) {
            msgs.push((CR, "10:04", "same here, the Pennant sheet first"));
        }
        msgs.push((ME, "10:05", later));
        let d = chat("p", date, chan, id, &msgs);
        let rec = R {
            stated_by: Some(by),
            ..r("o", "p", text, q)
        };
        for grow in [0, 5, 30] {
            let w = with_growth(std::slice::from_ref(&d), std::slice::from_ref(&rec), grow);
            let as_of = format!("{}-12-20", &date[..4]);
            let (band, basis) = band_basis(&w, &as_of, "o");
            assert_eq!(band, want, "{name} (+{grow}): basis {basis}");
            checked += 1;
        }
    }
    assert_eq!(checked, 39);
}

/// debt8-fix RX3-AC8: who an own plan's conversation is said to.
#[derive(Clone, Copy)]
enum Conv {
    /// a channel (two others wrote)
    Channel,
    /// a direct message
    Dm,
    /// a group DM where one other person wrote
    GroupOne,
    /// a group DM where two others wrote
    GroupTwo,
}

/// A chat document whose `Subject:` repeats the start of its first message, as a pull writes a chat.
fn chat_subject_repeats(
    key: &'static str,
    date: &'static str,
    chan: &str,
    id: &str,
    msgs: &[(&str, &str, &str)],
) -> D {
    let first: String = msgs[0].2.chars().take(50).collect();
    let body: Vec<String> = msgs
        .iter()
        .map(|(a, t, x)| format!("--- {a} @ {date}T{t}:00Z\n{x}\n"))
        .collect();
    D {
        key,
        date,
        body: format!(
            "Source: slack\nId: sl-{id}-{}\nSubject: {chan}: {first} ...\nFrom: {}\nDate: {date}\nChannel: {chan}\n\n{}\n",
            date.replace('-', ""),
            msgs[0].0,
            body.join("\n")
        ),
    }
}

#[test]
pub(super) fn class_first_message_ask_answered_by_reader_reply() {
    // (variant, date, the asker, the ask's message, the reader's reply (None: no reply), answered)
    type Case = (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        Option<&'static str>,
        bool,
    );
    let cases: [Case; 9] = [
        (
            // ax3 RAS-7: a reply that only puts it off (`I will look at it today`) no longer answers; this one answers
            "let me know before sign off, nothing else needed",
            "2029-04-23",
            YS,
            "hey again, please let me know if anything else is needed before the Kestrel sign off",
            Some("Hi, nothing else needed from my side"),
            true,
        ),
        (
            "approve the changes, a reply",
            "2030-10-07",
            CR,
            "can you sign off the Lumen status edits that mark them dropped whenever you have a minute",
            Some("I don't see those edits on the page yet"),
            true,
        ),
        (
            "share the summary, a reply",
            "2031-03-19",
            EF,
            "could you send over the Sorrel retro notes from last Tuesday, I only have the agenda",
            Some("let me find them"),
            true,
        ),
        (
            "attend the meeting, a reply",
            "2029-12-07",
            OV,
            "the Kestrel board is meeting now, could you send someone from your group over",
            Some("Forward me the board invite and I'll find someone"),
            true,
        ),
        // near-misses: a reaction answers nothing, nor does silence
        (
            "reaction lol",
            "2030-05-14",
            YS,
            "please let us know when you are in the building for the Lumen demo",
            Some("Lol"),
            false,
        ),
        (
            "reaction haha",
            "2031-07-02",
            CR,
            "can you send the Kestrel capacity sheet over to the planning group today",
            Some("hahaha"),
            false,
        ),
        (
            "reaction emoji",
            "2029-09-30",
            EF,
            "could you review the Sorrel onboarding checklist before Thursday's sync",
            Some(":joy:"),
            false,
        ),
        (
            "no reply",
            "2030-01-15",
            OV,
            "can you confirm the Lumen rollback owner for next week's change window",
            None,
            false,
        ),
        (
            "another person's reply only",
            "2031-11-04",
            YS,
            "please let me know if anything else is needed before the Sorrel sign off",
            None,
            false,
        ),
    ];
    let mut checked = 0;
    for (i, (name, date, who, msg, reply, answered)) in cases.into_iter().enumerate() {
        let mut msgs: Vec<(&str, &str, &str)> = vec![(who, "12:02", msg)];
        if i == 8 {
            msgs.push((CR, "12:30", "I can help with that"));
        }
        if let Some(rp) = reply {
            msgs.push((ME, "13:13", rp));
        }
        let (chan, id) = if i % 2 == 0 {
            ("DM with the asker", "D03ASKER")
        } else {
            ("Group DM", "C04GROUP")
        };
        let d = chat_subject_repeats("f", date, chan, id, &msgs);
        let rec = R {
            stated_by: Some(["Marr, Ysolde", "Rook, Caspian", "Fyfe, Elowen", "Vance, Oriel"][i % 4]),
            ..r("f", "f", &format!("The reader is asked: {msg}."), msg)
        };
        for grow in [0, 5, 30] {
            let w = with_growth(std::slice::from_ref(&d), std::slice::from_ref(&rec), grow);
            let as_of = format!("{}-12-20", &date[..4]);
            let (band, basis) = band_basis(&w, &as_of, "f");
            if answered {
                assert_eq!(band, "answered", "{name} (+{grow}): basis {basis}");
            } else {
                assert_ne!(band, "answered", "{name} (+{grow}): basis {basis}");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 27);
}

#[test]
pub(super) fn class_reader_done_after_another_request_finishes_nothing() {
    // (variant, date, what the other person says between the promise and the reader's `done`, the promise is closed)
    type Case = (&'static str, &'static str, &'static str, bool);
    let cases: [Case; 8] = [
        (
            "can you, no question mark",
            "2029-02-14",
            "could you answer the Sorrel thread Oriel looped you into",
            false,
        ),
        (
            "could you",
            "2030-05-21",
            "could you also take a look at the Fenwick billing export",
            false,
        ),
        (
            "please",
            "2031-08-03",
            "please send Tamsin the Marrowgate access list",
            false,
        ),
        (
            "pls",
            "2029-10-29",
            "pls check the Ossory backup rotation alert",
            false,
        ),
        (
            "let me know",
            "2030-12-08",
            "let me know once the Pennant schema review is booked",
            false,
        ),
        (
            "a question",
            "2031-03-30",
            "did you see the Wrenfield audit note?",
            false,
        ),
        // near-misses: nothing asked in between, so `done` answers the promise (AR-3)
        ("thanks", "2029-06-17", "thanks, appreciate it", true),
        (
            "a statement",
            "2030-07-09",
            "the Lumen dashboards look fine today",
            true,
        ),
    ];
    let mut checked = 0;
    for (name, date, between, closed) in cases {
        let q = "I'll update the Kestrel tuning writeup today";
        let d = chat(
            "p",
            date,
            "DM with Ysolde Marr",
            "D05YSOLDE",
            &[
                (YS, "09:00", "where are we on the Kestrel tuning writeup"),
                (ME, "09:02", q),
                (YS, "09:05", between),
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
    assert_eq!(checked, 24);
}

#[test]
pub(super) fn class_waiting_ask_not_finished_by_reader_record() {
    // (variant, date, the ask's owner (entity id, surface), the finished record's owner (entity id, surface), closed)
    type Owner = (Option<&'static str>, Option<&'static str>);
    type Case = (&'static str, &'static str, Owner, Owner, bool);
    let cases: [Case; 6] = [
        (
            "registry owner, the reader's record",
            "2029-04-04",
            (Some("ymarr"), Some("Ysolde")),
            (Some("btull"), Some("Brannoc")),
            false,
        ),
        (
            "Last, First owner, the reader's record",
            "2030-08-19",
            (None, Some("Marr, Ysolde")),
            (None, Some("Tull, Brannoc")),
            false,
        ),
        (
            "unknown Last, First owner, the reader's record",
            "2031-01-27",
            (None, Some("Quill, Arlo")),
            (Some("btull"), Some("Brannoc")),
            false,
        ),
        (
            "registry owner, another person's record",
            "2029-11-11",
            (Some("ymarr"), Some("Ysolde")),
            (Some("crook"), Some("Caspian")),
            false,
        ),
        // near-misses: the owner's own finished record closes it, and the reader's own ask is closed by the reader's record
        (
            "registry owner, the owner's record",
            "2030-03-03",
            (Some("ymarr"), Some("Ysolde")),
            (Some("ymarr"), Some("Ysolde Marr")),
            true,
        ),
        (
            "the reader's own ask, the reader's record",
            "2029-09-09",
            (Some("btull"), Some("Brannoc")),
            (Some("btull"), Some("Brannoc")),
            true,
        ),
    ];
    let mut checked = 0;
    for (name, date, (aid, asf), (cid, csf), closed) in cases {
        let later: &'static str = match &date[..4] {
            "2029" => "2029-12-01",
            "2030" => "2030-12-01",
            _ => "2031-12-01",
        };
        let docs = vec![
            chat(
                "w",
                date,
                "DM with Ysolde Marr",
                "D06YSOLDE",
                &[(
                    ME,
                    "10:00",
                    "please let me know when you are able to review the Kestrel tuning writeup",
                )],
            ),
            chat(
                "later",
                later,
                "DM with Caspian Rook",
                "D07CASPIAN",
                &[(CR, "15:00", "thanks!")],
            ),
        ];
        let recs = vec![
            R {
                owner: aid,
                owner_surface: asf,
                stated_by: Some("Tull, Brannoc"),
                subject: Some("Kestrel tuning writeup"),
                ..r(
                    "a",
                    "w",
                    "Brannoc asks Ysolde to review the Kestrel tuning writeup.",
                    "please let me know when you are able to review the Kestrel tuning writeup",
                )
            },
            R {
                status: "done",
                owner: cid,
                owner_surface: csf,
                ..r(
                    "c",
                    "later",
                    "The Kestrel tuning writeup was reviewed and submitted.",
                    "thanks!",
                )
            },
        ];
        for grow in [0, 5, 30] {
            let w = with_growth(&docs, &recs, grow);
            let as_of = format!("{}-12-20", &date[..4]);
            let (band, basis) = band_basis(&w, &as_of, "a");
            if closed {
                assert_eq!(
                    (band.as_str(), basis.as_str()),
                    ("done", "same_item"),
                    "{name} (+{grow})"
                );
            } else {
                assert_ne!(basis, "same_item", "{name} (+{grow}): band {band}");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 18);
}
