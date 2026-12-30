//! Class test of proj-link PL-7 (closure-p's oddity): a request of the reader whose directive form is hidden behind a lead-in (`Also,
//! if you already filed a PIR, reply with its id.`), whose verb ends in `-ly` (`Reply to ...`), or which is a question put to the
//! reader without `do you` (`Checking in to see if you're tracking this as green?`) is listed, not taken for information by RAS-2.
//! Pure rule table, then synthetic worlds (invented people and products, years 2029-2031) read through `commitments.asks` as the
//! product does: mail, chat, ticket and meeting documents, the request first or last in its message; near-misses that still inform
//! (a permission, a lead-in before a statement, an option); corpus-growth variants x 0 / 30 unrelated documents.

#![allow(clippy::too_many_lines)] // tables of synthetic variants

use super::xd_cases::{CR, YS, band_basis, chat, mail, three_days_after_newest, ticket, with_growth};
use super::{D, R, doc, r};
use crate::addressee::{directs_reader, own_row_directs, speaks_to_reader};

#[test]
pub(super) fn class_pl_lead_in_request_is_listed() {
    // the pure rule: (quote, speaks to the reader, directs the reader as RAS-2 reads it now)
    for (q, directs) in [
        (
            "Also, if you already filed a PIR for the Pennant outage, reply with the id.",
            true,
        ),
        (
            "And when you get a chance, send me the Saltreed rollout doc.",
            true,
        ),
        ("Oh and, once your CR is merged, ping the Quillon channel.", true),
        (
            "Btw, before you leave on Friday, hand the pager to Caspian.",
            true,
        ),
        (
            "PS: if your team has the numbers, add them to the Ferro sheet.",
            true,
        ),
        ("Finally, review the Kestrel runbook you own.", true),
        ("Reply to your manager about the Ossory plan by Friday.", true),
        ("Apply the Brisklane patch to your hosts this week.", true),
        (
            "Checking in to see if you\u{2019}re tracking the Pennant PIR as green?",
            true,
        ),
        (
            "you think he\u{2019}d be open to lending two engineers to the Quillon work?",
            true,
        ),
        // near-misses: the sentence informs the reader
        ("Also, you can get the Saltreed numbers from Caspian.", false),
        ("Also, your move is planned for Q1.", false),
        ("Also, if you want, we can talk about Ferro tomorrow.", false),
        ("Btw, your laptop is ready at the Ossory desk.", false),
        ("Finally, you\u{2019}ll hear more about Kestrel next year.", false),
        ("Looks like the Pennant ticket is with you now.", false),
        ("Honestly, you did great on the Quillon launch.", false),
    ] {
        assert!(speaks_to_reader(Some(q)), "{q}");
        assert_eq!(own_row_directs(Some(q)), directs, "{q}");
    }
    // the plain forms RAS-2 already read stay as they were
    for q in [
        "Please send me the Saltreed rollout doc.",
        "Can you review the Kestrel runbook?",
    ] {
        assert!(directs_reader(Some(q)) && own_row_directs(Some(q)), "{q}");
    }

    // (variant, documents, the reader's record, listed)
    type Case = (&'static str, Vec<D>, R, bool);
    let mut cases: Vec<Case> = Vec::new();
    let ys = |r: R| R {
        stated_by: Some("Marr, Ysolde"),
        ..r
    };
    let cr = |r: R| R {
        stated_by: Some("Rook, Caspian"),
        ..r
    };
    let alt = "Also, if you already filed a PIR for the Pennant outage, reply with the id.";
    cases.push((
        "mail, lead-in and condition, request last",
        vec![mail(
            "m1",
            "2030-03-22",
            "Pennant outage follow-up",
            &[(
                YS,
                "2030-03-22T02:35:14Z",
                &format!("Hi Brannoc,\nThe Pennant outage review is on Thursday. {alt}"),
            )],
        )],
        ys(r("a", "m1", "Brannoc should reply with the Pennant PIR id.", alt)),
        true,
    ));
    let send = "And when you get a chance, send me the Saltreed rollout doc.";
    cases.push((
        "chat, lead-in, request first",
        vec![chat(
            "d1",
            "2029-07-14",
            "DM with Caspian Rook",
            "D08CASPIAN",
            &[(CR, "15:10", &format!("{send} The review is next week."))],
        )],
        cr(r(
            "a",
            "d1",
            "Brannoc should send Caspian the Saltreed rollout doc.",
            send,
        )),
        true,
    ));
    let reply = "Reply to your manager about the Ossory plan by Friday.";
    cases.push((
        "ticket, -ly verb",
        vec![ticket(
            "k1",
            "2031-02-09",
            "Ossory plan",
            "The Ossory plan needs sign-off.",
            &[("ymarr", "2031-02-09T09:56:56Z", reply)],
        )],
        ys(r(
            "a",
            "k1",
            "Brannoc should reply to his manager about the Ossory plan.",
            reply,
        )),
        true,
    ));
    let green = "Checking in to see if you\u{2019}re tracking the Pennant PIR as green?";
    cases.push((
        "chat, question without do you",
        vec![chat(
            "d2",
            "2030-11-25",
            "#pennant-ops",
            "C02PENNANT",
            &[(
                CR,
                "06:47",
                &format!("Hey Brannoc the PIR is due in 9 days. {green}"),
            )],
        )],
        cr(r(
            "a",
            "d2",
            "Caspian asks Brannoc to confirm the Pennant PIR is green.",
            green,
        )),
        true,
    ));
    let ping = "Oh and, once your CR is merged, ping the Quillon channel.";
    cases.push((
        "meeting notes, lead-in",
        vec![doc(
            "n1",
            "meeting",
            "2031-01-15",
            "Quillon sync",
            &format!("Ysolde: the Quillon CR is close. {ping}"),
        )],
        ys(r(
            "a",
            "n1",
            "Brannoc should ping the Quillon channel once his CR is merged.",
            ping,
        )),
        true,
    ));
    let pager = "Btw, before you leave on Friday, hand the pager to Caspian.";
    cases.push((
        "mail, lead-in and time clause",
        vec![mail(
            "m2",
            "2029-12-02",
            "On-call",
            &[(YS, "2029-12-02T17:20:00Z", pager)],
        )],
        ys(r(
            "a",
            "m2",
            "Brannoc should hand the pager to Caspian before he leaves.",
            pager,
        )),
        true,
    ));
    // near-misses: informs the reader, stays out
    let perm = "Also, you can get the Saltreed numbers from Caspian.";
    cases.push((
        "permission after a lead-in",
        vec![mail(
            "m3",
            "2030-03-22",
            "Saltreed numbers",
            &[(YS, "2030-03-22T02:35:14Z", perm)],
        )],
        ys(r(
            "a",
            "m3",
            "Brannoc can get the Saltreed numbers from Caspian.",
            perm,
        )),
        false,
    ));
    let plan = "Also, your move is planned for Q1.";
    cases.push((
        "statement after a lead-in",
        vec![chat(
            "d3",
            "2029-07-14",
            "DM with Caspian Rook",
            "D08CASPIAN",
            &[(CR, "15:10", plan)],
        )],
        cr(r("a", "d3", "Brannoc's move is planned for Q1.", plan)),
        false,
    ));
    let opt = "Also, if you want, we can talk about Ferro tomorrow.";
    cases.push((
        "option after a lead-in",
        vec![chat(
            "d4",
            "2031-03-03",
            "DM with Caspian Rook",
            "D08CASPIAN",
            &[(CR, "10:00", opt)],
        )],
        cr(r("a", "d4", "Brannoc and Caspian may talk about Ferro.", opt)),
        false,
    ));

    let mut listed_n = 0;
    for (name, docs, rec, listed) in &cases {
        for grow in [0usize, 30] {
            let w = with_growth(docs, std::slice::from_ref(rec), grow);
            let as_of = three_days_after_newest(docs);
            let (band, _) = band_basis(&w, &as_of, "a");
            if *listed {
                assert!(!band.starts_with("missing"), "{name} (+{grow}): {band}");
                listed_n += 1;
            } else {
                assert!(band.starts_with("missing"), "{name} (+{grow}): {band}");
            }
        }
    }
    assert_eq!(listed_n, 12);
}
