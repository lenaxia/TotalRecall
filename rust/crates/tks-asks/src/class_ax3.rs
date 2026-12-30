//! Class tests of ax3 (DECISIONS RAS-7, SI-1): read-side `my_asks` rules from the AX-2 re-extraction's wrong new items, read through
//! `commitments.asks` as the product does. Synthetic worlds: invented people, products and channels, years 2029-2031, each at 0, 5 and
//! 30 unrelated documents.
//!
//! - `class_agreement_or_deferral_answers_no_request` (RAS-7): a reply of the reader that only agrees to a request (`sure`, `will do`)
//!   or only puts an ask off (`I will look at it today`, `let me check and get back to you`) does not make it `answered`, and a reply
//!   after the asker's own later question answers that one, not the request (unless it shares an item word with it). Near-misses: a
//!   request answered right after in other words, `sure, restarted it`, a `sure` to a question (also when the quote stops before its
//!   `?`), a later reply on the item, a refusal, a `yes` to a question, a request answered after a third person's message.

#![allow(clippy::too_many_lines)] // tables of synthetic variants

use super::xd_cases::{CR, ME, YS, band_basis, chat, mail, three_days_after_newest, with_growth};
use super::{D, R, r};

const EF: &str = "Fyfe, Elowen <efyfe@example.com>";
const OV: &str = "Vance, Oriel <ovance@example.com>";
const TG: &str = "Gale, Tamsin <tgale@example.com>";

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
pub(super) fn class_agreement_or_deferral_answers_no_request() {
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
        // the class: agreement or deferral only
        (
            "request, look today",
            "2030-04-09",
            YS,
            "could you review the Larch rollout plan before sign off?",
            vec![(ME, "I will look at it today")],
            false,
        ),
        (
            "request, sure + check tomorrow",
            "2029-10-22",
            CR,
            "please confirm the Quarry vendor signed the renewal",
            vec![(ME, "sure, will check tomorrow")],
            false,
        ),
        (
            "mail request, take a look this afternoon",
            "2031-02-17",
            EF,
            "Can you sign off on the Vellum budget by Friday?",
            vec![(ME, "Thanks Elowen, I'll take a look this afternoon.")],
            false,
        ),
        (
            "request, will do",
            "2030-08-03",
            OV,
            "@Brannoc Tull can you send the Heron numbers to finance?",
            vec![(ME, "will do")],
            false,
        ),
        (
            "question, let me check",
            "2029-05-28",
            YS,
            "Is the Kestrel freeze still on for the first week of June?",
            vec![(ME, "let me check and get back to you")],
            false,
        ),
        (
            "mail request without a question mark, ok will review",
            "2031-09-30",
            CR,
            "Please let me know if the Pennant draft needs anything else before Monday",
            vec![(ME, "ok, will review in a bit")],
            false,
        ),
        (
            "request, reply to the asker's later other question",
            "2030-11-11",
            EF,
            "could you confirm who owns the Saltreed postmortem and share its link?",
            vec![
                (EF, "thanks!"),
                (EF, "separately, did the Moraine customer notice go out?"),
                (
                    ME,
                    "still waiting on the customer list, the notice goes out Friday",
                ),
            ],
            false,
        ),
        (
            "request, back tomorrow and will take care of it",
            "2030-05-19",
            CR,
            "Fix or add a due date in the Larch tracker by Friday",
            vec![(
                ME,
                "I will be back online tomorrow and will take care of the tracker",
            )],
            false,
        ),
        (
            "request, a reply about the other ask, then put off",
            "2029-11-26",
            OV,
            "@Brannoc Tull please ack the Saltreed pipeline findings in the two links || . Also approve the Moraine offboarding ticket.",
            vec![
                (ME, "approved the Moraine ticket"),
                (ME, "OK will look at it later."),
            ],
            false,
        ),
        // near-misses: these answer
        (
            "request, took care of it",
            "2031-01-27",
            YS,
            "could you add the Quarry due date to the tracker?",
            vec![(ME, "took care of it, it says March 3 now")],
            true,
        ),
        (
            "request, next message in other words",
            "2031-08-05",
            CR,
            "can you send me the Pennant capacity sheet?",
            vec![(ME, "attached, the March tab has the totals")],
            true,
        ),
        (
            "request, sure + done",
            "2029-12-02",
            OV,
            "could you restart the Larch canary?",
            vec![(ME, "sure, restarted it")],
            true,
        ),
        (
            "question, sure",
            "2030-01-21",
            TG,
            "Do you want to continue our sync today?",
            vec![(ME, "sure")],
            true,
        ),
        (
            "request, later reply on the item",
            "2031-06-14",
            YS,
            "could you confirm who owns the Saltreed postmortem?",
            vec![
                (YS, "also, lunch tomorrow?"),
                (ME, "Odalys owns the Saltreed postmortem now"),
            ],
            true,
        ),
        (
            "request, a refusal",
            "2029-03-19",
            CR,
            "could you resolve the Moraine findings in the new account?",
            vec![(ME, "I can't resolve these, I have no access there")],
            true,
        ),
        (
            "question whose quote stops before the ?, sure",
            "2031-03-24",
            YS,
            "Do you want to keep our Pellow sync today || ? I have a few things to go over.",
            vec![(ME, "sure")],
            true,
        ),
        (
            "request answered after a third person's message",
            "2029-07-15",
            OV,
            "could you send the Ferro capacity plan?",
            vec![(TG, "morning all"), (ME, "attached, see tab 2")],
            true,
        ),
        (
            "question, yes right after",
            "2030-07-07",
            EF,
            "Will Odalys join the Kestrel review on Thursday?",
            vec![(ME, "yes, she confirmed")],
            true,
        ),
    ];
    let mut checked = 0;
    for (i, (name, date, asker, ask, after, answered)) in cases.into_iter().enumerate() {
        let times = ["12:10", "12:20", "12:30", "12:40", "12:50"];
        // ` || ` splits the ask's message: the record's quote is the part before it (an extractor's quote that stops before the `?`)
        let (quote, full): (&str, String) = match ask.split_once(" || ") {
            Some((q, rest)) => (q, format!("{q}{rest}")),
            None => (ask, ask.to_string()),
        };
        let mut msgs: Vec<(&str, &str, &str)> = vec![(asker, "12:00", full.as_str())];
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
            ..r("q", "q", &format!("The reader is asked: {quote}"), quote)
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
                assert!(
                    band != "answered" && band != "done",
                    "{name} (+{grow}): {band} {basis}"
                );
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 54);
}

/// SI-1 (class `a subject reduced to its head noun ties two items`): an open ask about one meeting, doc or review of a kind (`the QA
/// sync invite`) is not closed `same_item` by the reader's finished record of another conversation about another one of that kind
/// (`the launch sync invite`) whose subject differs only in a short name word (`QA`, `Q3`, `UX`, `HR`, `SRE`, `OKR`). Near-misses that
/// still close: a finished record that names the same subject, short words included.
#[test]
pub(super) fn class_short_name_words_keep_two_subjects_apart() {
    // (variant, the ask's subject, the ask's text, the finished record's subject, its text, closes)
    type Case = (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        bool,
    );
    let cases: Vec<Case> = vec![
        (
            "QA sync / launch sync invite",
            "QA sync",
            "Ysolde asked Brannoc to respond to the QA sync calendar invite.",
            "launch sync",
            "Brannoc cancelled the launch sync calendar invite; Caspian confirmed it was cancelled.",
            false,
        ),
        (
            "Q3 / Q4 plan review",
            "Q3 plan review",
            "Ysolde asked Brannoc to accept the Q3 plan review calendar invite.",
            "Q4 plan review",
            "Brannoc moved the Q4 plan review calendar invite to Monday.",
            false,
        ),
        (
            "UX / API review meeting",
            "UX review meeting",
            "Ysolde asked Brannoc to reply to the UX review meeting invite.",
            "API review meeting",
            "Brannoc declined the API review meeting invite.",
            false,
        ),
        (
            "HR / dev onboarding session",
            "HR onboarding session",
            "Ysolde asked Brannoc to sign up for the HR onboarding session slot.",
            "dev onboarding session",
            "Brannoc set up the dev onboarding session slot.",
            false,
        ),
        (
            "SRE / PM weekly doc",
            "SRE weekly doc",
            "Ysolde asked Brannoc to fill in the SRE weekly doc section.",
            "PM weekly doc",
            "Brannoc filled in the PM weekly doc section.",
            false,
        ),
        (
            "OKR / KPI draft",
            "OKR draft",
            "Ysolde asked Brannoc to review the OKR draft comments.",
            "KPI draft",
            "Brannoc reviewed the KPI draft comments.",
            false,
        ),
        // near-misses that still close: the same subject, short words included
        (
            "QA sync notes, same subject",
            "QA sync notes",
            "Ysolde asked Brannoc to send the QA sync notes for the Lumen rollout.",
            "QA sync notes",
            "Brannoc sent Ysolde the QA sync notes for the Lumen rollout.",
            true,
        ),
        (
            "Q3 plan draft, same subject",
            "Q3 plan draft",
            "Ysolde asked Brannoc to send the Q3 plan draft for the Kestrel launch.",
            "Q3 plan draft",
            "Brannoc sent the Q3 plan draft for the Kestrel launch to Ysolde.",
            true,
        ),
    ];
    let dates: [(&str, &str); 3] = [
        ("2029-05-06", "2029-05-11"),
        ("2030-09-14", "2030-09-15"),
        ("2031-02-02", "2031-02-09"),
    ];
    let mut checked = 0;
    for (i, (name, asub, atext, csub, ctext, closes)) in cases.into_iter().enumerate() {
        let (d1, d2) = dates[i % dates.len()];
        let q: &'static str = Box::leak(
            format!(
                "@Brannoc Tull could you {}?",
                atext
                    .trim_start_matches("Ysolde asked Brannoc to ")
                    .trim_end_matches('.')
            )
            .into_boxed_str(),
        );
        let ad = chat(
            "ask",
            d1,
            "#larch-managers",
            "C07LARCH",
            &[(YS, "09:00", q), (CR, "09:01", "unrelated: lunch at noon?")],
        );
        let later = chat(
            "later",
            d2,
            "DM with Caspian Rook",
            "D09CASPIAN",
            &[(CR, "15:00", "thanks!")],
        );
        let ar = R {
            stated_by: Some("Marr, Ysolde"),
            subject: Some(asub),
            ..r("a", "ask", atext, q)
        };
        let cr = R {
            status: "done",
            stated_by: Some("Tull, Brannoc"),
            subject: Some(csub),
            ..r("c", "later", ctext, "thanks!")
        };
        let docs = vec![ad, later];
        let recs = vec![ar, cr];
        for grow in [0, 5, 30] {
            let w = with_growth(&docs, &recs, grow);
            let as_of = format!("{}-12-28", &d2[..4]);
            let (band, basis) = band_basis(&w, &as_of, "a");
            if closes {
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
    assert_eq!(checked, 24);
}
