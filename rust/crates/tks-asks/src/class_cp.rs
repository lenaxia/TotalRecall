//! Class test of closure-p CP-1 (blind audit #8 S012, DEV): an alternative ask (`If you already track this in a ticket of your own, add
//! the link to ours`) settles with the main ask of its message. Synthetic worlds (invented people and products, years 2029-2031) read through
//! `commitments.asks` as the product does; near-misses; corpus-growth variants x 0 / 30 unrelated documents.

#![allow(clippy::too_many_lines)] // tables of synthetic variants

use super::xd_cases::{CR, ME, YS, band_basis, chat, mail, three_days_after_newest, ticket, with_growth};
use super::{D, R, r};
use crate::closure::alternative_ask;

#[test]
pub(super) fn class_cp_alternative_ask_settles_with_main_ask() {
    // the pure rule: a condition that the work is ALREADY tracked or done elsewhere
    for (s, want) in [
        (
            "If you already track this in a ticket of your own, add the link to ours.",
            true,
        ),
        (
            "If a design doc already exists for the Pennant change, add it to this ticket.",
            true,
        ),
        (
            "If there is already a runbook for the Quillon failover, link it here.",
            true,
        ),
        ("If there's already a PIR for the outage, add its id below.", true),
        (
            "Also, if you already filed a PIR for this, reply with the id.",
            true,
        ),
        (
            "If you\u{2019}ve already rotated them this quarter, just send me the date.",
            true,
        ),
        ("If your team has already migrated, say so on the ticket.", true),
        ("If you haven't already, file the Quillon ticket.", false),
        (
            "Add a dark mode toggle to the Saltreed status page if not already there",
            false,
        ),
        (
            "Start if you haven't already your Q3 roadmap review with your leads",
            false,
        ),
        ("If you have time, link the dashboard in ours.", false),
        ("If you can, review the Saltreed doc by Friday.", false),
        ("Please link the existing ticket in ours.", false),
        ("If you already track this in a ticket of your own", false),
    ] {
        assert_eq!(alternative_ask(s), want, "{s}");
    }

    // (variant, documents, records, the alternative's record id, settled)
    type Case = (&'static str, Vec<D>, Vec<R>, &'static str, bool);
    let ys = |r: R| R {
        stated_by: Some("Marr, Ysolde"),
        ..r
    };
    let done = |r: R| R { status: "done", ..r };
    let mut cases: Vec<Case> = Vec::new();

    // 1 a mail campaign ask closed by the reader's reply on the tracking ticket (XD-1); its alternative follows
    let campaign = |key: &'static str, date: &'static str, alt: &str| {
        mail(
            key,
            date,
            "Reply by Mar 30: move the Quillon packages off the old runtime",
            &[
                (
                    YS,
                    &*format!("{date}T02:35:14Z"),
                    &*format!(
                        "Hi Brannoc,\nLeadership asks every team to move the QuillonCDK and QuillonPy packages off the old runtime by Apr 15. \
                         We filed a ticket to track your reply.\n\n{alt} Questions go to Caspian."
                    ),
                ),
                (ME, &*format!("{date}T08:06:29Z"), "Will get it done tonight."),
            ],
        )
    };
    let main_q = "Leadership asks every team to move the QuillonCDK and QuillonPy packages off the old runtime by Apr 15.";
    let tk = |key: &'static str, date: &'static str| {
        ticket(
            key,
            date,
            "Quillon: 2 packages use the old runtime",
            "Our scan found the old runtime in QuillonCDK and QuillonPy. Please reply on this ticket.",
            &[(
                "btull",
                &*format!("{date}T09:56:56Z"),
                "Done, and deployed to prod today.\n\nPlan: move every call in QuillonPy and QuillonCDK to the new runtime.",
            )],
        )
    };
    let alt1 = "If you already track this in a ticket of your own, add the link to ours.";
    cases.push((
        "campaign mail, ticket reply closes the main ask",
        vec![campaign("m1", "2030-03-22", alt1), tk("k1", "2030-03-22")],
        vec![
            ys(r(
                "m",
                "m1",
                "Brannoc must move the QuillonCDK and QuillonPy packages off the old runtime by Apr 15.",
                main_q,
            )),
            ys(r(
                "a",
                "m1",
                "If a tracking item for the runtime move already exists, it should be added to our ticket.",
                alt1,
            )),
        ],
        "a",
        true,
    ));
    // 2 near-miss: the same mail, no ticket reply (the main ask is still open)
    cases.push((
        "main ask still open",
        vec![campaign("m1", "2030-03-22", alt1)],
        vec![
            ys(r(
                "m",
                "m1",
                "Brannoc must move the QuillonCDK and QuillonPy packages off the old runtime by Apr 15.",
                main_q,
            )),
            ys(r(
                "a",
                "m1",
                "If a tracking item for the runtime move already exists, it should be added to our ticket.",
                alt1,
            )),
        ],
        "a",
        false,
    ));
    // 3 near-miss: a negated condition is the main ask itself
    let neg = "If you haven't already, file a ticket for the Quillon work in ours.";
    cases.push((
        "negated condition",
        vec![campaign("m1", "2030-03-22", neg), tk("k1", "2030-03-22")],
        vec![
            ys(r(
                "m",
                "m1",
                "Brannoc must move the QuillonCDK and QuillonPy packages off the old runtime by Apr 15.",
                main_q,
            )),
            ys(r(
                "a",
                "m1",
                "Brannoc should file a ticket for the Quillon work.",
                neg,
            )),
        ],
        "a",
        false,
    ));
    // 4 a chat ask, the main ask stored done; the alternative comes first in the message
    let dm = |key: &'static str, date: &'static str, msgs: &[(&str, &str, &str)]| {
        chat(key, date, "DM with Caspian Rook", "D08CASPIAN", msgs)
    };
    let alt4 = "If you\u{2019}ve already rotated them this quarter, just send me the date.";
    cases.push((
        "chat, main stored done, alternative first",
        vec![dm(
            "d1",
            "2029-07-14",
            &[(
                CR,
                "15:10",
                &*format!("{alt4} Otherwise can you rotate the Saltreed signing keys by Friday?"),
            )],
        )],
        vec![
            R {
                stated_by: Some("Rook, Caspian"),
                ..done(r(
                    "m",
                    "d1",
                    "Caspian Rook asked Brannoc Tull to rotate the Saltreed signing keys by Friday.",
                    "Otherwise can you rotate the Saltreed signing keys by Friday?",
                ))
            },
            R {
                stated_by: Some("Rook, Caspian"),
                ..r(
                    "a",
                    "d1",
                    "If Brannoc already rotated the Saltreed keys this quarter, he should send Caspian the date.",
                    alt4,
                )
            },
        ],
        "a",
        true,
    ));
    // 5 near-miss: the same chat, a condition about the future
    let fut = "If you have time, send me the Saltreed rotation runbook too.";
    cases.push((
        "chat, condition about the future",
        vec![dm(
            "d1",
            "2029-07-14",
            &[(
                CR,
                "15:10",
                &*format!("Can you rotate the Saltreed signing keys by Friday? {fut}"),
            )],
        )],
        vec![
            R {
                stated_by: Some("Rook, Caspian"),
                ..done(r(
                    "m",
                    "d1",
                    "Caspian Rook asked Brannoc Tull to rotate the Saltreed signing keys by Friday.",
                    "Can you rotate the Saltreed signing keys by Friday?",
                ))
            },
            R {
                stated_by: Some("Rook, Caspian"),
                ..r(
                    "a",
                    "d1",
                    "Brannoc should send Caspian the Saltreed rotation runbook.",
                    fut,
                )
            },
        ],
        "a",
        false,
    ));
    // 6 a mail with `there is already`, the main ask stored done, other names and year
    let alt6 = "If there is already a runbook for the Pennant failover, link it in the tracker.";
    let pennant = |key: &'static str, date: &'static str, alt: &str| {
        mail(
            key,
            date,
            "Pennant failover drill",
            &[(
                YS,
                &*format!("{date}T17:20:00Z"),
                &*format!(
                    "Brannoc, please run the Pennant failover drill in the staging region before the 20th. {alt}"
                ),
            )],
        )
    };
    let pennant_q = "Brannoc, please run the Pennant failover drill in the staging region before the 20th.";
    cases.push((
        "mail, there is already, main stored done",
        vec![pennant("m6", "2031-02-09", alt6)],
        vec![
            ys(done(r(
                "m",
                "m6",
                "Brannoc Tull must run the Pennant failover drill in staging before the 20th.",
                pennant_q,
            ))),
            ys(r(
                "a",
                "m6",
                "Brannoc should link the Pennant failover runbook in the tracker if one exists.",
                alt6,
            )),
        ],
        "a",
        true,
    ));
    // 7 `If your team has already`, main stored done
    let alt7 = "If your team has already written a staging runbook, attach it to the drill ticket.";
    cases.push((
        "mail, if your team has already",
        vec![pennant("m7", "2031-02-09", alt7)],
        vec![
            ys(done(r(
                "m",
                "m7",
                "Brannoc Tull must run the Pennant failover drill in staging before the 20th.",
                pennant_q,
            ))),
            ys(r(
                "a",
                "m7",
                "Brannoc should attach the staging runbook to the drill ticket.",
                alt7,
            )),
        ],
        "a",
        true,
    ));
    // 8 near-miss: the alternative in a LATER message than the finished ask
    cases.push((
        "alternative in another message",
        vec![mail(
            "m8",
            "2031-02-09",
            "Pennant failover drill",
            &[
                (YS, "2031-02-09T17:20:00Z", pennant_q),
                (YS, "2031-02-10T09:00:00Z", alt6),
            ],
        )],
        vec![
            ys(done(r(
                "m",
                "m8",
                "Brannoc Tull must run the Pennant failover drill in staging before the 20th.",
                pennant_q,
            ))),
            ys(r(
                "a",
                "m8",
                "Brannoc should link the Pennant failover runbook in the tracker if one exists.",
                alt6,
            )),
        ],
        "a",
        false,
    ));
    // 9 near-miss: the only sibling is another alternative
    let alt9 = "If a design doc already exists for the drill, add it to the tracker.";
    cases.push((
        "only another alternative",
        vec![mail(
            "m9",
            "2031-02-09",
            "Pennant failover drill",
            &[(YS, "2031-02-09T17:20:00Z", &*format!("{alt6} {alt9}"))],
        )],
        vec![
            ys(done(r(
                "m",
                "m9",
                "Brannoc should add the drill design doc to the tracker.",
                alt9,
            ))),
            ys(r(
                "a",
                "m9",
                "Brannoc should link the Pennant failover runbook in the tracker if one exists.",
                alt6,
            )),
        ],
        "a",
        false,
    ));

    let mut settled_n = 0;
    for (name, docs, recs, id, settled) in &cases {
        for grow in [0usize, 30] {
            let w = with_growth(docs, recs, grow);
            let as_of = three_days_after_newest(docs);
            let (band, basis) = band_basis(&w, &as_of, id);
            assert!(!band.starts_with("missing"), "{name} (+{grow}): {band}");
            if *settled {
                assert_eq!(
                    (band.as_str(), basis.as_str()),
                    ("done", "alternative_settled"),
                    "{name} (+{grow})"
                );
                settled_n += 1;
            } else {
                assert_ne!(basis, "alternative_settled", "{name} (+{grow})");
                assert_ne!(band, "done", "{name} (+{grow})");
            }
        }
    }
    assert_eq!(settled_n, 8);
}
