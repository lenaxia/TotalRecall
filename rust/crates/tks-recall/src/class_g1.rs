//! Class-level tests of the G1 block's pure rules (DECISIONS G1P-3..G1P-5): the time scope a question names (R6) and the v5.1
//! time-zone test. Invented wording, years 2029-2031; the store-backed classes are in `tests/class_g1.rs`.

use crate::relational::{clock_before, tz_use, window};
use chrono::NaiveDate;

fn day(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap_or_default()
}

/// R6: today / this week / lately / an explicit date / the last few weeks / nothing, across wordings and `as_of` dates; a month that
/// is later than `as_of`'s month is last year's; an impossible date falls through to the other cues.
#[test]
fn class_person_block_time_scope() {
    let cases = [
        (
            "What did Orla do today?",
            "2030-03-20",
            ("2030-03-18", "2030-03-20", "day"),
        ),
        (
            "Anything new from Tavish since yesterday?",
            "2029-11-02",
            ("2029-10-31", "2029-11-02", "day"),
        ),
        (
            "What has Ysolde shipped this week?",
            "2031-01-05",
            ("2030-12-29", "2031-01-05", "week"),
        ),
        (
            "What has Calder been up to lately?",
            "2030-06-30",
            ("2030-06-09", "2030-06-30", "recent"),
        ),
        (
            "What is Neveah on the hook for?",
            "2029-02-10",
            ("2029-01-20", "2029-02-10", "recent"),
        ),
        (
            "What did Ilario say on 3/4?",
            "2030-03-20",
            ("2030-03-01", "2030-03-11", "date"),
        ),
        (
            "What did Ilario say on Mar 18?",
            "2030-03-20",
            ("2030-03-15", "2030-03-20", "date"),
        ),
        (
            "What happened on Dec 30?",
            "2031-01-03",
            ("2030-12-27", "2031-01-03", "date"),
        ),
        (
            "What changed over the last few weeks?",
            "2030-05-30",
            ("2030-05-02", "2030-05-30", "weeks"),
        ),
        (
            "Who owns the Quillmesh design?",
            "2030-05-30",
            ("0000", "2030-05-30", "any"),
        ),
        (
            "What did Orla say on 2/30 today?",
            "2030-03-20",
            ("2030-03-18", "2030-03-20", "day"),
        ),
    ];
    let mut bad = Vec::new();
    for (q, asof, (lo, hi, kind)) in cases {
        let got = window(q, day(asof));
        if got != (lo.to_string(), hi.to_string(), kind) {
            bad.push(format!("{q:?} @ {asof}: {got:?}, want ({lo}, {hi}, {kind})"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// v5.1 (G1P-4): a time-zone token inside a time expression (a clock before it, an hour with am/pm, a date-time, an offset or
/// clock after it), in titles, table cells and prose; the near misses name the region or another word and are no time zone.
#[test]
fn class_topic_block_timezone_not_region() {
    let tz = [
        "Fri, October 9 | 11:30 AM - 01:30 PM PDT",
        "Standup at 9am PDT sharp",
        "| 2030-06-04 14:00 PDT | deploy |",
        "Bridge opens 10:15 PDT.",
        "Office hours (3 p.m. PDT)",
        "Window starts PDT-07:00 today",
        "Logs (05:42:10.123 UTC) below",
        "Paged at 23:33 UTC, acked later",
        "Retro [11:34 AM - 12:29 PM PDT]",
        "The 10 am UTC job",
    ];
    let region = [
        "EDT prod rollout",
        "QRX/EDT expansion plan",
        "Ramp in EDT tomorrow at noon",
        "| EDT | 99.9 |",
        "Timeline (UTC, from Lumenlog)",
        "EDT: 99.9 availability",
        "SPDT relay rated 10 A",
        "Step 3: EDT host groups cleanup",
    ];
    let find = |t: &str| {
        ["PDT", "EDT", "UTC"].iter().find_map(|w| {
            t.match_indices(w)
                .find(|(i, _)| !t[..*i].ends_with('S'))
                .map(|(i, w)| (i, i + w.len()))
        })
    };
    let mut bad = Vec::new();
    for t in tz {
        let (s, e) = find(t).unwrap_or((0, 0));
        if !tz_use(t, s, e) {
            bad.push(format!("not a time zone: {t:?}"));
        }
    }
    for t in region {
        if let Some((s, e)) = find(t)
            && tz_use(t, s, e)
        {
            bad.push(format!("a time zone: {t:?}"));
        }
    }
    // a word that is no time-zone token is never one, whatever precedes it
    let t = "at 10:00 AM QRX";
    if tz_use(t, 12, 15) {
        bad.push(format!("{t:?}"));
    }
    // v5's own body test is kept: right after a clock time
    if !clock_before("Fri | 11:30 AM - 01:30 PM PDT", 26) || clock_before("QRX and EDT", 8) {
        bad.push("clock_before".into());
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
