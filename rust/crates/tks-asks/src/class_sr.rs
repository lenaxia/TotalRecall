//! Class test of status-asks SR-1 (the live rows of 12-28: the reader's transient `catching up` note and an FYI status line, both
//! read as open own actions): the reader's own sentence that reports state or progress and promises nothing is listed with the asks
//! that only involve the reader (reason `status_report`), never in the default view. Synthetic worlds (invented people and
//! products, years 2029-2031) read through `commitments.asks`: a channel, a DM, a group DM and a mail; a progressive report, a status
//! label, a thing's state, a past report. Near-misses: a future act or time, a deliverable in progress (`putting together ... for`),
//! an obligation (`owe`), an imperative note, a table / field row, a notice addressed to a person, a status sentence with a due, the
//! same sentence written by another person. Corpus growth x 0 / 30 unrelated documents.

#![allow(clippy::too_many_lines)] // tables of synthetic variants

use serde_json::{Map, Value, json};

use super::xd_cases::{CR, ME, YS, chat, mail, with_growth};
use super::{D, R, World, asks_at, r};
use crate::status::status_report;

/// The band and involves reason of record `id` in the widest view.
fn band_reason(w: &World, as_of: &str, id: &str) -> (String, String) {
    let mut a: Map<String, Value> = json!({"include_waiting": true, "include_done": true, "include_lapsed": true,
                                           "include_stale": true, "include_involved": true, "limit": 200, "max_bytes": 28000})
    .as_object()
    .cloned()
    .unwrap_or_default();
    a.insert("as_of".into(), json!(as_of));
    let v = asks_at(&w.root, as_of, &Value::Object(a));
    v["asks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["rec_id"] == id)
        .map_or_else(
            || ("missing".to_string(), String::new()),
            |x| {
                (
                    x["band"].as_str().unwrap_or("").to_string(),
                    x["involves"]["reason"].as_str().unwrap_or("").to_string(),
                )
            },
        )
}

/// (variant, where: c channel / d DM / g group DM / m mail, author, sentence, due, the reader's status report)
type Case = (
    &'static str,
    char,
    &'static str,
    &'static str,
    Option<&'static str>,
    bool,
);

#[test]
pub(super) fn class_sr_status_report_is_no_open_ask() {
    // the pure rule
    for (t, want) in [
        (
            "Catching up on the Tarnwick thread from the weekend now.",
            Some("progress"),
        ),
        ("So cleaning up the Quillon dashboards now", Some("progress")),
        ("I'm still digging through the Saltreed alerts.", Some("progress")),
        ("We are currently looking at it.", Some("progress")),
        ("FYI the Quillon rollout finished in two regions.", Some("label")),
        ("Status: the Tarnwick export is back to normal.", Some("label")),
        ("Update - the Brightmoor migration is underway.", Some("label")),
        ("Heads up, Saltreed paging is noisy this morning.", Some("label")),
        ("The Saltreed canary is flapping again.", Some("state")),
        ("Brightmoor ingest was stuck for an hour.", Some("state")),
        (
            "Highlighted the sections that changed since the 2030 draft.",
            Some("past"),
        ),
        ("I've pinged the Tarnwick owners.", Some("past")),
        ("I'll catch up on the Tarnwick thread tomorrow.", None),
        ("Catching up on the Tarnwick thread; will reply by Friday.", None),
        (
            "I'm putting together a summary of the Saltreed outage for Ysolde.",
            None,
        ),
        (
            "I am working right now to prepare the Quillon review for everyone",
            None,
        ),
        (
            "We are notifying you that the Brightmoor API is not available in qb-north-3",
            None,
        ),
        ("I also owe Caspian the Saltreed capacity numbers.", None),
        ("Review the Quillon dashboards", None),
        ("Update the Tarnwick runbook with the new owner", None),
        ("Check whether the Saltreed canary is up", None),
        (
            "Status: Open | Next step: Comment by resolver | Assignee: btull",
            None,
        ),
        ("Waiting for review | RV-2030-118 | No comments | btull", None),
        ("Customizing the Brightmoor UI is a coming feature.", None),
        ("I'm happy to review the Quillon doc", None),
        ("Let me look at the Saltreed alerts", None),
        ("Can you send me the Tarnwick numbers?", None),
        ("Ysolde noting they had run their own Saltreed deep dive", None),
    ] {
        assert_eq!(status_report(t), want, "{t}");
    }

    let cases: Vec<Case> = vec![
        // the reader's status reports: involves, reason status_report
        (
            "progress, channel",
            'c',
            ME,
            "Catching up on the Tarnwick thread from the weekend now.",
            None,
            true,
        ),
        (
            "progress, DM",
            'd',
            ME,
            "I'm still digging through the Saltreed alerts.",
            None,
            true,
        ),
        (
            "label, group DM",
            'g',
            ME,
            "FYI the Quillon rollout finished in two regions.",
            None,
            true,
        ),
        (
            "label, mail",
            'm',
            ME,
            "Status: the Tarnwick export is back to normal.",
            None,
            true,
        ),
        (
            "state, channel",
            'c',
            ME,
            "The Saltreed canary is flapping again.",
            None,
            true,
        ),
        (
            "past, DM",
            'd',
            ME,
            "Highlighted the sections that changed since the 2030 draft.",
            None,
            true,
        ),
        (
            "label dash, mail",
            'm',
            ME,
            "Update - the Brightmoor migration is underway.",
            None,
            true,
        ),
        (
            "bare progressive, group DM",
            'g',
            ME,
            "So cleaning up the Quillon dashboards now",
            None,
            true,
        ),
        // near-misses: stay asks of the reader
        (
            "future act",
            'c',
            ME,
            "I'll catch up on the Tarnwick thread tomorrow.",
            None,
            false,
        ),
        (
            "status and a time",
            'd',
            ME,
            "Catching up on the Tarnwick thread; will reply by Friday.",
            None,
            false,
        ),
        (
            "deliverable",
            'g',
            ME,
            "I'm putting together a summary of the Saltreed outage for Ysolde.",
            None,
            false,
        ),
        (
            "obligation",
            'm',
            ME,
            "I also owe Caspian the Saltreed capacity numbers.",
            None,
            false,
        ),
        (
            "imperative note",
            'c',
            ME,
            "Review the Quillon dashboards before the 2031 freeze",
            None,
            false,
        ),
        (
            "field row",
            'm',
            ME,
            "Status: Open | Next step: Comment by resolver | Assignee: btull",
            None,
            false,
        ),
        (
            "notice to a person",
            'm',
            ME,
            "We are notifying you that the Brightmoor API is not available in qb-north-3",
            None,
            false,
        ),
        (
            "status with a due",
            'd',
            ME,
            "Catching up on the Tarnwick thread from the weekend now.",
            Some("2030-06-05"),
            false,
        ),
        (
            "another person's status",
            'c',
            YS,
            "Catching up on the Tarnwick thread from the weekend now.",
            None,
            false,
        ),
    ];
    run_cases(&cases);
}

/// Each case in a world of its own (x 0 / 30 unrelated documents), read the day after: the reader's status report is listed
/// `involves` / `status_report`, every other case is not.
fn run_cases(cases: &[Case]) {
    let dates = ["2029-11-12", "2030-06-03", "2031-02-17"];
    for n in [0, 30] {
        for (k, (name, place, who, text, due, want)) in cases.iter().enumerate() {
            let date: &'static str = dates[k % dates.len()];
            let opener = (
                CR,
                "09:58",
                "Morning, where are we on the Tarnwick and Saltreed items?",
            );
            let mine = (*who, "10:04", *text);
            let d: D = match place {
                'c' => chat("s1", date, "#tarnwick-ops", "C07TARN", &[opener, mine]),
                'd' => chat("s1", date, "DM with Ysolde Marr", "D07YSOLDE", &[opener, mine]),
                'g' => chat(
                    "s1",
                    date,
                    "Group DM with Ysolde Marr, Caspian Rook",
                    "C07GROUP",
                    &[opener, mine],
                ),
                _ => {
                    let ts0 = format!("{date}T09:58:00Z");
                    let ts1 = format!("{date}T10:04:00Z");
                    mail(
                        "s1",
                        date,
                        "Tarnwick and Saltreed status",
                        &[(CR, ts0.as_str(), opener.2), (*who, ts1.as_str(), *text)],
                    )
                }
            };
            let mut rec: R = r("s", "s1", &format!("Brannoc: {text}"), text);
            rec.due = *due;
            let w = with_growth(&[d], &[rec], n);
            // the day after: inside every lapse's grace, before a due's day passes
            let next = tks_dates::shift_days(
                tks_dates::valid_date(
                    date[0..4].parse().unwrap(),
                    date[5..7].parse().unwrap(),
                    date[8..10].parse().unwrap(),
                )
                .unwrap(),
                1,
            )
            .unwrap()
            .to_string();
            let (band, reason) = band_reason(&w, &next, "s");
            if *want {
                assert_eq!(
                    (band.as_str(), reason.as_str()),
                    ("involves", "status_report"),
                    "{name} (growth {n})"
                );
            } else {
                assert!(
                    !(band == "involves" && reason == "status_report"),
                    "{name} (growth {n}): {band} {reason}"
                );
            }
        }
    }
}

/// simp-g-fix G-1 (class `a May date is a time ahead`): A6b-6's [`crate::settle::in_progress`] (`LATER_TIME`) and SR-1's
/// [`status_report`] (`PROMISE`) read a month date (`Jun 4`, `Dec 3`) as a time ahead of the act; `May` was missing from their month
/// alternation, so `until May 4` was no time while `until June 4` was. Variants: wording, product names, place of the date in the
/// sentence, the rule (A6b-6 / SR-1), and four kinds of conversation (channel, DM, group DM, mail) x 0 / 30 unrelated documents in the
/// view. Each May sentence must read as its June twin does, and (for single-digit days) as a time where the same sentence without the
/// date does not. Near-misses: the modal `may` (`may be`, `may need`) and `maybe 2` read as `might` / `perhaps` do (no date).
#[test]
pub(super) fn class_g1_a_may_date_is_a_time_ahead() {
    use crate::settle::in_progress;
    let sub = |t: &str, m: &str| t.replace("{M}", m);
    let strip = |t: &str| {
        let i = t.find("{M}").unwrap();
        let head = t[..i].trim_end();
        // drop the date and the word that introduces it (`until`, `on`, `for the`, ...)
        let head = head.rsplit_once(' ').map_or(head, |(h, w)| {
            if w.chars().all(char::is_lowercase) {
                h
            } else {
                head
            }
        });
        format!(
            "{}{}",
            head.trim_end_matches([',', ';']),
            t[i + 3..].trim_start_matches(|c: char| c.is_ascii_digit() || c == ' ')
        )
    };
    // SR-1: the reader's status report with a month date is no status report (it names a time ahead)
    for t in [
        "The Saltreed canary is flapping again until {M} 4.",
        "Brightmoor ingest was stuck, back on track {M} 6",
        "FYI the Quillon rollout finishes in two regions on {M} 3.",
        "Status: the Tarnwick export resumes {M} 8.",
        "Catching up on the Tarnwick thread, done {M} 2.",
        "I'm still digging through the Saltreed alerts through {M} 9.",
        "Heads up, Saltreed paging is noisy until {M} 5.",
        "Highlighted the sections that changed for the {M} 7 release.",
    ] {
        let (may, june) = (sub(t, "May"), sub(t, "June"));
        assert_eq!(status_report(&may), status_report(&june), "{may}");
        assert_eq!(status_report(&may), None, "{may}");
        assert_eq!(status_report(&sub(t, "may")), None, "{t} (lower case)");
        assert!(
            status_report(&strip(t)).is_some(),
            "without the date: {}",
            strip(t)
        );
    }
    // A6b-6: an act in progress with a month date of its own keeps its time (no `in_progress` lapse)
    for t in [
        "I'm pushing back on the Larch vendor until {M} 4",
        "I'm pinging the Quarry owners ahead of {M} 6",
        "I am currently drafting the Saltash reply, sending {M} 3",
        "I'm on the call and will be responding before {M} 8",
        "I'm reviewing the Tidewell deck, due {M} 5.",
        "I'm in the meeting, will answer on {M} 2",
    ] {
        let (may, june) = (sub(t, "May"), sub(t, "June"));
        assert_eq!(in_progress(&may), in_progress(&june), "{may}");
        assert!(!in_progress(&may), "{may}");
        assert!(in_progress(&strip(t)), "without the date: {}", strip(t));
    }
    // two-digit days: May reads as every other month does
    for t in [
        "The Saltreed canary is flapping again until {M} 14.",
        "I'm pushing back on the Larch vendor until {M} 21",
    ] {
        for m in ["Mar", "June", "Dec"] {
            assert_eq!(
                status_report(&sub(t, "May")),
                status_report(&sub(t, m)),
                "{t} {m}"
            );
            assert_eq!(in_progress(&sub(t, "May")), in_progress(&sub(t, m)), "{t} {m}");
        }
    }
    // near-misses: the modal `may` and `maybe <number>` are no date
    for (t, a, b) in [
        (
            "The Saltreed canary is flapping again, {X} be the 2030 config.",
            "may",
            "might",
        ),
        (
            "FYI the Quillon rollout {X} be done in two regions.",
            "may",
            "might",
        ),
        (
            "Catching up on the Tarnwick thread, {X} 2 hours in.",
            "maybe",
            "perhaps",
        ),
        (
            "So cleaning up the Quillon dashboards, {X} need two passes",
            "may",
            "might",
        ),
        ("I'm pinging the Larch owners, {X} 3 of them", "maybe", "perhaps"),
        (
            "I'm pushing back on the Saltash vendor, it {X} be fine",
            "may",
            "might",
        ),
    ] {
        let (x, y) = (t.replace("{X}", a), t.replace("{X}", b));
        assert_eq!(status_report(&x), status_report(&y), "{x}");
        assert_eq!(in_progress(&x), in_progress(&y), "{x}");
    }
    assert!(status_report("The Saltreed canary is flapping again, may be the 2030 config.").is_some());
    assert!(in_progress("I'm pinging the Larch owners, maybe 3 of them"));

    // the view: a May-dated status sentence of the reader stays an ask of theirs; the modal near-misses stay status reports
    let cases: Vec<Case> = vec![
        (
            "may state, channel",
            'c',
            ME,
            "The Saltreed canary is flapping again until May 4.",
            None,
            false,
        ),
        (
            "may label, DM",
            'd',
            ME,
            "FYI the Quillon rollout finishes in two regions on May 3.",
            None,
            false,
        ),
        (
            "may progress, group DM",
            'g',
            ME,
            "Catching up on the Tarnwick thread, done May 2.",
            None,
            false,
        ),
        (
            "may label, mail",
            'm',
            ME,
            "Status: the Tarnwick export resumes May 8.",
            None,
            false,
        ),
        (
            "modal may, channel",
            'c',
            ME,
            "The Saltreed canary is flapping again, may be the 2030 config.",
            None,
            true,
        ),
        (
            "modal may, mail",
            'm',
            ME,
            "FYI the Quillon rollout may be done in two regions.",
            None,
            true,
        ),
        (
            "maybe 2, DM",
            'd',
            ME,
            "Catching up on the Tarnwick thread, maybe 2 hours in.",
            None,
            true,
        ),
    ];
    run_cases(&cases);
}

#[test]
fn sr_constants_compile() {
    for rx in crate::status::constants() {
        rx.check().unwrap();
    }
}

/// ask-dates G-10 (class `a month date with a day of any width is a time ahead`): A6b-6's [`crate::settle::in_progress`]
/// (`LATER_TIME`) and SR-1's [`status_report`] (`PROMISE`) end their month-and-day branch with `\b`, which read only a one-digit day
/// followed by a non-word character: `until Dec 15`, `by Jun 4th`, `May 12` were no time ahead while `until Dec 5` was. Variants:
/// two-digit and ordinal days (`15`, `21st`, `2nd`, `23rd`, `30th`, `4th`), each month form (short, short with a dot, full, `Sept`,
/// `May`, `June`), the rule (SR-1 / A6b-6), the date's place in the sentence, and four kinds of conversation (channel, DM, group DM,
/// mail) x 0 / 30 unrelated documents in the view. Near-misses: a month with a year only (`Dec 2030`), a version number (`v15`), a
/// count (`15 regions`) read as the date-less sentence does.
#[test]
pub(super) fn class_ad_a_month_date_with_a_day_of_any_width_is_a_time_ahead() {
    use crate::settle::in_progress;
    let months = [
        "Jan",
        "Feb.",
        "March",
        "Apr",
        "May",
        "June",
        "Jul",
        "Aug.",
        "Sept",
        "September",
        "Oct",
        "Nov.",
        "Dec",
        "December",
    ];
    let days = ["15", "21st", "2nd", "23rd", "30th", "4th", "12", "31"];
    // (sentence with the date `{D}`, the same sentence without it)
    let sr = [
        (
            "The Saltreed canary is flapping again until {D}.",
            "The Saltreed canary is flapping again.",
        ),
        (
            "Brightmoor ingest was stuck, back on track {D}",
            "Brightmoor ingest was stuck, back on track",
        ),
        (
            "FYI the Quillon rollout finishes in two regions on {D}.",
            "FYI the Quillon rollout finishes in two regions.",
        ),
        (
            "Status: the Tarnwick export resumes {D}.",
            "Status: the Tarnwick export resumes.",
        ),
        (
            "Heads up, Saltreed paging is noisy through {D}, then quiet",
            "Heads up, Saltreed paging is noisy, then quiet",
        ),
        (
            "Highlighted the sections that changed for the {D} release.",
            "Highlighted the sections that changed for the release.",
        ),
    ];
    let ip = [
        (
            "I'm pushing back on the Larch vendor until {D}",
            "I'm pushing back on the Larch vendor",
        ),
        (
            "I'm pinging the Quarry owners ahead of {D}",
            "I'm pinging the Quarry owners",
        ),
        (
            "I am currently drafting the Saltash reply, sending {D}",
            "I am currently drafting the Saltash reply",
        ),
        (
            "I'm reviewing the Tidewell deck, due {D}.",
            "I'm reviewing the Tidewell deck.",
        ),
        ("I'm in the meeting, will answer on {D}", "I'm in the meeting"),
        (
            "I'm drafting the Ossory notes for the {D} readout",
            "I'm drafting the Ossory notes",
        ),
    ];
    for m in months {
        for d in days {
            let date = format!("{m} {d}");
            for (t, bare) in sr {
                let s = t.replace("{D}", &date);
                assert_eq!(status_report(&s), None, "{s}");
                assert!(status_report(bare).is_some(), "without the date: {bare}");
            }
            for (t, bare) in ip {
                let s = t.replace("{D}", &date);
                assert!(!in_progress(&s), "{s}");
                assert!(in_progress(bare), "without the date: {bare}");
            }
        }
    }
    // near-misses: a month with a year only, a version, a count: as the sentence without the date
    for (t, bare) in [
        (
            "The Saltreed canary is flapping again since Dec 2030.",
            "The Saltreed canary is flapping again.",
        ),
        (
            "FYI the Quillon v15 rollout finishes in two regions.",
            "FYI the Quillon rollout finishes in two regions.",
        ),
        (
            "Status: the Tarnwick export resumed in 15 regions.",
            "Status: the Tarnwick export resumed.",
        ),
        (
            "Catching up on the Tarnwick thread from January 2031.",
            "Catching up on the Tarnwick thread.",
        ),
    ] {
        assert_eq!(status_report(t).is_some(), status_report(bare).is_some(), "{t}");
        assert!(status_report(t).is_some(), "{t}");
    }
    for (t, bare) in [
        (
            "I'm pushing back on the Larch vendor about the Dec 2030 invoice",
            "I'm pushing back on the Larch vendor",
        ),
        (
            "I'm pinging the Quarry owners about v15",
            "I'm pinging the Quarry owners",
        ),
        (
            "I'm reviewing the Tidewell deck with 15 regions",
            "I'm reviewing the Tidewell deck",
        ),
    ] {
        assert_eq!(in_progress(t), in_progress(bare), "{t}");
        assert!(in_progress(t), "{t}");
    }

    // the view: the reader's status sentence with a two-digit or ordinal date stays an ask of theirs; the near-misses stay status reports
    let cases: Vec<Case> = vec![
        (
            "two-digit day, channel",
            'c',
            ME,
            "The Saltreed canary is flapping again until Dec 15.",
            None,
            false,
        ),
        (
            "ordinal day, DM",
            'd',
            ME,
            "FYI the Quillon rollout finishes in two regions on Jun 4th.",
            None,
            false,
        ),
        (
            "May 12, group DM",
            'g',
            ME,
            "Heads up, Saltreed paging is noisy through May 12, then quiet",
            None,
            false,
        ),
        (
            "full month ordinal, mail",
            'm',
            ME,
            "Status: the Tarnwick export resumes September 21st.",
            None,
            false,
        ),
        (
            "Sept. two-digit, channel",
            'c',
            ME,
            "Brightmoor ingest was stuck, back on track Sept. 30",
            None,
            false,
        ),
        (
            "Feb ordinal, mail",
            'm',
            ME,
            "Highlighted the sections that changed for the Feb 2nd release.",
            None,
            false,
        ),
        (
            "year only, DM",
            'd',
            ME,
            "The Saltreed canary is flapping again since Dec 2030.",
            None,
            true,
        ),
        (
            "version, channel",
            'c',
            ME,
            "FYI the Quillon v15 rollout finishes in two regions.",
            None,
            true,
        ),
        (
            "count, mail",
            'm',
            ME,
            "Status: the Tarnwick export resumed in 15 regions.",
            None,
            true,
        ),
    ];
    run_cases(&cases);
}

/// ask-dates G-11 (class `a word that starts like a month is no date`), SR-1 side: SR-1's `PROMISE` read `decided 3`,
/// `separately 2`, `marking 4` as a month date (`dec[a-z]*`, `sep[a-z]*`, `mar[a-z]*`), so the reader's status sentence holding one
/// was no status report. Each reads as its twin without the month-like word does; a real month keeps its time.
#[test]
pub(super) fn class_ad_a_word_that_starts_like_a_month_is_no_date_in_a_status() {
    use crate::settle::in_progress;
    for (t, a, b) in [
        (
            "Catching up on the Tarnwick thread, {X} 3 of them so far.",
            "decided",
            "chose",
        ),
        (
            "FYI the Quillon rollout is tracked {X} 2 ways.",
            "separately",
            "apart",
        ),
        (
            "Status: the Saltreed export is {X} 4 tables done.",
            "marking",
            "counting",
        ),
        (
            "Heads up, the Brightmoor team is {X} 2 new alerts.",
            "augmenting",
            "adding",
        ),
        (
            "Highlighted the sections that changed for the {X} 3 reviewers.",
            "junior",
            "new",
        ),
        (
            "The Tarnwick canary is flapping, {X} 2 hours in.",
            "maybe",
            "perhaps",
        ),
    ] {
        let (x, y) = (t.replace("{X}", a), t.replace("{X}", b));
        assert_eq!(status_report(&x), status_report(&y), "{x}");
        assert!(status_report(&x).is_some(), "{x}");
    }
    for (t, a, b) in [
        ("I'm pinging the Larch owners, {X} 3 of them", "decided", "chose"),
        ("I'm drafting the Saltash notes {X} 2 ways", "separately", "apart"),
        (
            "I'm pushing back on the Quarry vendor, {X} 4 items",
            "marking",
            "counting",
        ),
        (
            "I'm reviewing the Tidewell deck with {X} 2 owners",
            "novel",
            "new",
        ),
    ] {
        let (x, y) = (t.replace("{X}", a), t.replace("{X}", b));
        assert_eq!(in_progress(&x), in_progress(&y), "{x}");
        assert!(in_progress(&x), "{x}");
    }
    assert!(status_report("Catching up on the Tarnwick thread, done Dec 3.").is_none());
    assert!(!in_progress("I'm pinging the Larch owners until Mar 4"));
}
