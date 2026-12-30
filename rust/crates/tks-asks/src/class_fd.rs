//! Class test of ask-status FD-1 (the DEV row `Ana will continue to investigate why <region> reports the change as not deployed`,
//! closed the same day by the reader's `*Root Cause* ...` in the channel): an ask to find something out (investigate, look into,
//! dig into, figure out why, root-cause it) is done by the reader's later message in the same conversation (XD-1's pair link, within
//! `PAIR_DAYS`) that reports the finding (`Root cause: ...`, `it turned out ...`, `found the issue: ...`) about the ask's topic.
//! Synthetic worlds (invented people and products, years 2029-2031) read through `commitments.asks`: an own promise in a channel
//! thread closed in the channel's next day, an ask put by another person in a DM, a group DM, the finding in the first or the third
//! sentence, several wordings (`caused by` in the channel's next day); near-misses (a progress note, a cause still unknown, a finding about another topic, a question, an
//! ask that is no investigation, another person's finding, a finding after `PAIR_DAYS`); corpus growth x 0 / 30 unrelated documents.

#![allow(clippy::too_many_lines)] // tables of synthetic variants

use super::xd_cases::{ME, YS, band_basis, chat, three_days_after_newest, with_growth};
use super::{D, R, r};
use crate::crossdoc::{investigates, reports_finding};

const CR: &str = "Rook, Caspian <crook@example.com>";

/// (variant, documents, records, the ask's record id, the basis FD-1 closes it with, if it does)
type Case = (&'static str, Vec<D>, Vec<R>, &'static str, Option<&'static str>);

#[test]
pub(super) fn class_fd_finding_closes_investigation() {
    // the pure rules
    for (t, want) in [
        (
            "I will keep investigating why qb-north-3 still reports it missing.",
            true,
        ),
        ("Brannoc will look into the failing Saltreed canary.", true),
        ("can you dig into why the Tarnwick export drops rows?", true),
        ("Figure out why the nightly Saltreed build is slow", true),
        ("root-cause the Tarnwick paging storm", true),
        ("I'll update the Saltreed runbook", false),
        ("Look at the Tarnwick dashboard", false),
        ("find the spare drives", false),
    ] {
        assert_eq!(investigates(t), want, "{t}");
    }
    for (s, want) in [
        (
            "*Root Cause* The qb-north-3 alarm reads a stale Saltreed endpoint.",
            true,
        ),
        ("Turned out the canary pointed at an old Saltreed host.", true),
        (
            "Found the issue: the Tarnwick export truncates at 10k rows.",
            true,
        ),
        (
            "The cause was the cold Saltreed cache after the 2030 reimage.",
            true,
        ),
        ("The duplicates were caused by a retry in the Tarnwick job.", true),
        ("Still looking for the root cause of the qb-north-3 gap.", false),
        ("Root cause unknown so far.", false),
        ("Was the root cause the stale endpoint?", false),
        ("Haven't found the cause yet.", false),
        ("We deployed the fix to qb-north-3.", false),
    ] {
        assert_eq!(reports_finding(s), want, "{s}");
    }

    let chan = |key: &'static str, date: &'static str, msgs: &[(&str, &str, &str)]| {
        chat(key, date, "#saltreed-ops", "C07SALT", msgs)
    };
    let dm = |key: &'static str, date: &'static str, msgs: &[(&str, &str, &str)]| {
        chat(key, date, "DM with Ysolde Marr", "D07YSOLDE", msgs)
    };
    let gdm = |key: &'static str, date: &'static str, msgs: &[(&str, &str, &str)]| {
        chat(
            key,
            date,
            "Group DM with Ysolde Marr, Caspian Rook",
            "C07GROUP",
            msgs,
        )
    };
    // the own promise in the channel (a), on 2030-06-03
    let own_ask = || {
        chan(
            "a1",
            "2030-06-03",
            &[
                (
                    YS,
                    "17:01",
                    "The Saltreed rollout shows qb-north-3 as not deployed although it went out 8 hours ago.",
                ),
                (
                    ME,
                    "17:05",
                    "I will keep investigating why qb-north-3 still reports the Saltreed change missing.",
                ),
            ],
        )
    };
    let own_rec = || {
        vec![r(
            "i",
            "a1",
            "Brannoc will investigate why qb-north-3 reports the Saltreed change as not deployed.",
            "I will keep investigating why qb-north-3 still reports the Saltreed change missing.",
        )]
    };
    let later = |date: &'static str, text: &str| chan("a2", date, &[(ME, "09:12", text)]);
    let mut cases: Vec<Case> = Vec::new();
    // 1 the channel's next day: `Root Cause` opens the message
    cases.push((
        "root cause next day",
        vec![
            own_ask(),
            later(
                "2030-06-04",
                "*Root Cause* The qb-north-3 alarm reads a stale Saltreed endpoint, so the deploy check was a red herring.",
            ),
        ],
        own_rec(),
        "i",
        Some("xd_done"),
    ));
    // 2 the finding in the third sentence, two days later
    cases.push((
        "third sentence",
        vec![
            own_ask(),
            later(
                "2030-06-05",
                "Morning all. Short update on qb-north-3 below. It turned out the Saltreed deploy check reads an old endpoint there.",
            ),
        ],
        own_rec(),
        "i",
        Some("xd_done"),
    ));
    // 3 an ask put by another person in a DM, closed in the DM's next day
    let dm_ask = dm(
        "b1",
        "2031-01-14",
        &[(
            YS,
            "10:02",
            "Brannoc, can you dig into why the Tarnwick export drops rows since Monday?",
        )],
    );
    let dm_rec = vec![R {
        stated_by: Some("Marr, Ysolde"),
        ..r(
            "x",
            "b1",
            "Ysolde Marr asked Brannoc to dig into why the Tarnwick export drops rows.",
            "Brannoc, can you dig into why the Tarnwick export drops rows since Monday?",
        )
    }];
    cases.push((
        "dm ask, found the issue",
        vec![
            dm_ask.clone(),
            dm(
                "b2",
                "2031-01-15",
                &[(
                    ME,
                    "08:40",
                    "Found the issue: the Tarnwick export truncates at 10k rows since the Monday release.",
                )],
            ),
        ],
        dm_rec.clone(),
        "x",
        Some("xd_done"),
    ));
    // 4 a group DM, `the cause was`
    cases.push((
        "group dm, the cause was",
        vec![
            gdm(
                "c1",
                "2029-11-20",
                &[
                    (CR, "14:00", "The nightly Saltreed build takes 3 hours now."),
                    (
                        ME,
                        "14:03",
                        "I'll figure out why the nightly Saltreed build is slow.",
                    ),
                ],
            ),
            gdm(
                "c2",
                "2029-11-21",
                &[(
                    ME,
                    "09:30",
                    "The cause was the cold Saltreed build cache after the reimage.",
                )],
            ),
        ],
        vec![r(
            "g",
            "c1",
            "Brannoc will figure out why the nightly Saltreed build is slow.",
            "I'll figure out why the nightly Saltreed build is slow.",
        )],
        "g",
        Some("xd_done"),
    ));
    // 5 `caused by`, the reader's look into a canary
    cases.push((
        "look into, caused by",
        vec![
            chan(
                "e1",
                "2030-09-08",
                &[(ME, "11:02", "Heads up, the Saltreed canary fails in qb-north-3 again. Will look into the failing Saltreed canary.")],
            ),
            chan("e2", "2030-09-09", &[(ME, "10:15", "The failing canary was caused by a host we retired in 2030.")]),
        ],
        vec![r(
            "k",
            "e1",
            "Brannoc will look into the failing Saltreed canary.",
            "Will look into the failing Saltreed canary.",
        )],
        "k",
        Some("xd_done"),
    ));
    // 6 near-miss: a progress note
    cases.push((
        "progress note",
        vec![
            own_ask(),
            later(
                "2030-06-04",
                "Still looking for the root cause of the qb-north-3 gap.",
            ),
        ],
        own_rec(),
        "i",
        None,
    ));
    // 7 near-miss: the cause still unknown
    cases.push((
        "cause unknown",
        vec![
            own_ask(),
            later(
                "2030-06-04",
                "Root cause for qb-north-3 unknown so far, the Saltreed team is on it.",
            ),
        ],
        own_rec(),
        "i",
        None,
    ));
    // 8 near-miss: a finding about another topic
    cases.push((
        "another topic",
        vec![
            own_ask(),
            later(
                "2030-06-04",
                "Root cause of the Brindle paging outage was a bad quota config.",
            ),
        ],
        own_rec(),
        "i",
        None,
    ));
    // 9 near-miss: a question
    cases.push((
        "question",
        vec![
            own_ask(),
            later(
                "2030-06-04",
                "Was the root cause of the qb-north-3 gap the stale Saltreed endpoint?",
            ),
        ],
        own_rec(),
        "i",
        None,
    ));
    // 10 near-miss: an ask that is no investigation
    cases.push((
        "no investigation",
        vec![
            chan(
                "f1",
                "2030-06-03",
                &[
                    (
                        YS,
                        "17:01",
                        "The Saltreed runbook still lists qb-north-3 as manual.",
                    ),
                    (ME, "17:05", "I'll update the Saltreed runbook for qb-north-3."),
                ],
            ),
            later(
                "2030-06-04",
                "*Root Cause* The qb-north-3 alarm reads a stale Saltreed endpoint.",
            ),
        ],
        vec![r(
            "u",
            "f1",
            "Brannoc will update the Saltreed runbook for qb-north-3.",
            "I'll update the Saltreed runbook for qb-north-3.",
        )],
        "u",
        None,
    ));
    // 11 near-miss: another person's finding
    cases.push((
        "another person's finding",
        vec![
            own_ask(),
            chan(
                "a2",
                "2030-06-04",
                &[(
                    YS,
                    "09:12",
                    "Root cause: the qb-north-3 alarm reads a stale Saltreed endpoint.",
                )],
            ),
        ],
        own_rec(),
        "i",
        None,
    ));
    // 12 near-miss: the finding after PAIR_DAYS, linked by people alone
    cases.push((
        "after pair days",
        vec![
            own_ask(),
            later(
                "2030-06-09",
                "*Root Cause* The qb-north-3 alarm reads a stale Saltreed endpoint.",
            ),
        ],
        own_rec(),
        "i",
        None,
    ));
    for n in [0, 30] {
        for (name, docs, recs, id, want) in &cases {
            let w = with_growth(docs, recs, n);
            let as_of = three_days_after_newest(docs);
            let (band, basis) = band_basis(&w, &as_of, id);
            if let Some(b) = want {
                assert_eq!(
                    (band.as_str(), basis.as_str()),
                    ("done", *b),
                    "{name} (growth {n})"
                );
            } else {
                assert_ne!(band, "done", "{name} (growth {n}): {basis}");
            }
        }
    }
}
