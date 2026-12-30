//! Class tests of swap24 CH-1 and SX-1 (live findings c65f387e / a0367092 of 25c0417; DEV). Synthetic worlds (invented people and
//! products, years 2029-2031) read through `commitments.asks` as the product does; near-misses; corpus-growth variants x 0 / 30
//! unrelated documents.
//!
//! - `class_ch_chase_reply_is_no_answer` (CH-1): a later message of the person asked that only chases the asker (`just checking back
//!   in to see if you had a chance ...`, `any update on this?`, `bumping this`) does not make the ask `answered`; a real answer, also
//!   after a chase or in the same message, still does.
//! - `class_sx_coaskee_completion_closes_status_ask` (SX-1): another person's question about where the work stands, put to the reader
//!   together with other `@`-mentioned people (`@A @B are you tracking this as green?`), is closed when one of those co-askees later
//!   reports the work finished in a linked document (`Done: <link>`). Near-misses: a progress note, a person who was not asked, an ask
//!   put to the reader alone, a question that is no status question.

#![allow(clippy::too_many_lines)] // tables of synthetic variants

use super::xd_cases::{CR, ME, YS, band_basis, chat, mail, ticket, with_growth};
use super::{D, R, r};

const EF: &str = "Fyfe, Elowen <efyfe@example.com>";
const TG: &str = "Gale, Tamsin <tgale@example.com>";

/// The `as_of` three days after the newest document.
fn as_of(docs: &[D]) -> String {
    let max = docs.iter().map(|d| d.date).max().unwrap();
    let day: u32 = max[8..10].parse().unwrap();
    format!("{}-{:02}", &max[..7], day + 3)
}

#[test]
pub(super) fn class_ch_chase_reply_is_no_answer() {
    // (variant, documents, the ask record, answered)
    type Case = (&'static str, Vec<D>, R, bool);
    let mut cases: Vec<Case> = Vec::new();
    let by = |who: &'static str, x: R| R {
        stated_by: Some(who),
        ..x
    };
    // 1 chat DM: three questions, the reader only checks back in
    let q1 = "Is this a direction you want at all?";
    let ask1 = |reply: &str| {
        chat(
            "d1",
            "2030-11-17",
            "DM with Caspian Rook",
            "D01CASPIAN",
            &[
                (
                    CR,
                    "08:20",
                    &*format!(
                        "I built a working version of the Saltreed export panel as 3 draft CRs. Questions:\n1. {q1}\n2. Which phase?"
                    ),
                ),
                (ME, "10:44", reply),
            ],
        )
    };
    let rec1 = || {
        by(
            "Rook, Caspian",
            r(
                "a",
                "d1",
                "Brannoc is asked whether the Saltreed export panel is a direction he wants.",
                q1,
            ),
        )
    };
    for (name, reply, answered) in [
        (
            "checking back in",
            "Hi Caspian, checking back in here to see whether you had time for this yet.",
            false,
        ),
        ("any update", "Any update on the Saltreed panel?", false),
        ("bump", "Bumping this :pray:", false),
        (
            "circling back",
            "Circling back on the export panel, no rush.",
            false,
        ),
        (
            "were you able",
            "Were you able to look at the CRs again? Thanks!",
            false,
        ),
        // near-misses: the reader answers
        ("answer", "Yes, this is a direction we want. Use phase 2.", true),
        (
            "chase with answer",
            "Checking back in: yes, go ahead and publish the CRs.",
            true,
        ),
        ("sure", "Sure, it fits the Q1 plan, go ahead.", true),
    ] {
        cases.push((name, vec![ask1(reply)], rec1(), answered));
    }
    // 2 a chase, then a real answer later in the same conversation
    cases.push((
        "chase then answer",
        vec![chat(
            "d2",
            "2031-03-04",
            "DM with Ysolde Marr",
            "D02YSOLDE",
            &[
                (YS, "09:00", "Should the Kestrel runbook move to the new wiki?"),
                (ME, "11:00", "Following up on this, any update?"),
                (
                    ME,
                    "15:30",
                    "Actually yes, move the Kestrel runbook to the new wiki this sprint.",
                ),
            ],
        )],
        by(
            "Marr, Ysolde",
            r(
                "a",
                "d2",
                "Brannoc is asked whether the Kestrel runbook should move to the new wiki.",
                "Should the Kestrel runbook move to the new wiki?",
            ),
        ),
        true,
    ));
    // 3 a mail thread: the reader's reply only chases
    let mq = "Do you want the Pennant dashboard split by region?";
    for (name, reply, answered) in [
        (
            "mail chase",
            "Hi Ysolde - wanted to check where we are with this. Thanks!",
            false,
        ),
        ("mail answer", "Hi Ysolde, one dashboard per region please.", true),
    ] {
        cases.push((
            name,
            vec![mail(
                "m3",
                "2029-09-10",
                "Pennant dashboard",
                &[
                    (YS, "2029-09-10T16:00:00Z", &*format!("Hi Brannoc,\n{mq}")),
                    (ME, "2029-09-12T08:00:00Z", reply),
                ],
            )],
            by(
                "Marr, Ysolde",
                r(
                    "a",
                    "m3",
                    "Brannoc is asked whether the Pennant dashboard should be split by region.",
                    mq,
                ),
            ),
            answered,
        ));
    }
    // 4 a ticket: the reader's comment only chases
    let tq = "Brannoc, can you confirm whether the Ferro hosts need the patch?";
    for (name, reply, answered) in [
        ("ticket chase", "Any news on this one?", false),
        (
            "ticket answer",
            "Confirmed: the Ferro hosts need the patch, all 12 of them.",
            true,
        ),
    ] {
        cases.push((
            name,
            vec![ticket(
                "k4",
                "2030-05-02",
                "Ferro patch",
                "Patch rollout for Ferro.",
                &[
                    ("ymarr", "2030-05-02T09:00:00Z", tq),
                    ("btull", "2030-05-03T09:00:00Z", reply),
                ],
            )],
            by(
                "Marr, Ysolde",
                r(
                    "a",
                    "k4",
                    "Brannoc must confirm whether the Ferro hosts need the patch.",
                    tq,
                ),
            ),
            answered,
        ));
    }

    let mut checked = 0;
    for (name, docs, rec, answered) in &cases {
        for grow in [0usize, 30] {
            let w = with_growth(docs, std::slice::from_ref(rec), grow);
            let (band, basis) = band_basis(&w, &as_of(docs), "a");
            assert!(!band.starts_with("missing"), "{name} (+{grow}): {band}");
            if *answered {
                assert!(
                    band == "answered" || band == "done",
                    "{name} (+{grow}): {band} {basis}"
                );
            } else {
                assert!(
                    band != "answered" && band != "done",
                    "{name} (+{grow}): {band} {basis}"
                );
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 26);
}

#[test]
pub(super) fn class_sx_coaskee_completion_closes_status_ask() {
    // (variant, documents, the ask record, closed by the co-askee)
    type Case = (&'static str, Vec<D>, R, bool);
    let mut cases: Vec<Case> = Vec::new();
    let cr = |x: R| R {
        stated_by: Some("Rook, Caspian"),
        ..x
    };
    let ask_doc = |key: &'static str, date: &'static str, url: &str, q: &str, to: &str| {
        chat(
            key,
            date,
            "Group DM with Caspian Rook",
            "C01GROUP",
            &[
                (ME, "09:40", &*format!("Created it yesterday: {url}")),
                (
                    CR,
                    "14:47",
                    &*format!(
                        "Hey {to} the review came up in our ops meeting today and it\u{2019}ll be due in 9 days. {q}"
                    ),
                ),
            ],
        )
    };
    let later = |key: &'static str, date: &'static str, who: &str, text: &str| {
        chat(
            key,
            date,
            "Group DM with Elowen Fyfe, Oriel Vance",
            "C02LATER",
            &[
                (
                    who,
                    "06:18",
                    "Morning all! I addressed the remaining comment and sent it over for final approval.",
                ),
                (
                    "Vance, Oriel <ovance@example.com>",
                    "11:30",
                    "Approved! Thanks for the write-up!",
                ),
                (who, "11:32", text),
            ],
        )
    };
    let both = "@Brannoc Tull @Elowen Fyfe";
    for (name, url, q, to, who, text, closed) in [
        (
            "green, Done: link",
            "https://reviews.example.com/r/730115",
            "Checking in to see if you\u{2019}re tracking this as green?",
            both,
            EF,
            "Done: https://reviews.example.com/r/730115/content",
            true,
        ),
        (
            "on track, published",
            "https://wiki.example.com/pennant/postmortem-4471",
            "Is this still on track for the deadline?",
            both,
            EF,
            "Published it: https://wiki.example.com/pennant/postmortem-4471",
            true,
        ),
        (
            "any update, shipped id",
            "ticket QUIL-20917",
            "Any update on this?",
            both,
            EF,
            "Done, merged and deployed: QUIL-20917",
            true,
        ),
        // near-misses
        (
            "progress only",
            "https://reviews.example.com/r/730116",
            "Checking in to see if you\u{2019}re tracking this as green?",
            both,
            EF,
            "Still waiting on approvals for https://reviews.example.com/r/730116",
            false,
        ),
        (
            "not asked",
            "https://reviews.example.com/r/730117",
            "Checking in to see if you\u{2019}re tracking this as green?",
            both,
            TG,
            "Done: https://reviews.example.com/r/730117/content",
            false,
        ),
        (
            "reader alone",
            "https://reviews.example.com/r/730118",
            "Checking in to see if you\u{2019}re tracking this as green?",
            "@Brannoc Tull",
            EF,
            "Done: https://reviews.example.com/r/730118/content",
            false,
        ),
        (
            "no status question",
            "https://reviews.example.com/r/730119",
            "Which template should the review use?",
            both,
            EF,
            "Done: https://reviews.example.com/r/730119/content",
            false,
        ),
    ] {
        cases.push((
            name,
            vec![
                ask_doc("s1", "2030-11-25", url, q, to),
                later("s2", "2030-12-02", who, text),
            ],
            cr(r(
                "a",
                "s1",
                "Caspian Rook asks Brannoc Tull and Elowen Fyfe whether the review is on track.",
                q,
            )),
            closed,
        ));
    }

    let mut closed_n = 0;
    for (name, docs, rec, closed) in &cases {
        for grow in [0usize, 30] {
            let w = with_growth(docs, std::slice::from_ref(rec), grow);
            let (band, basis) = band_basis(&w, &as_of(docs), "a");
            assert!(!band.starts_with("missing"), "{name} (+{grow}): {band}");
            if *closed {
                assert_eq!(
                    (band.as_str(), basis.as_str()),
                    ("done", "xd_done_by_coaskee"),
                    "{name} (+{grow})"
                );
                closed_n += 1;
            } else {
                assert_ne!(basis, "xd_done_by_coaskee", "{name} (+{grow}): {band}");
                assert_ne!(band, "done", "{name} (+{grow}): {basis}");
            }
        }
    }
    assert_eq!(closed_n, 6);
}
