//! Class-level regression tests (rust-port-common "CLASS-LEVEL REGRESSION TESTS"): generated surfaces, near-misses, invented names,
//! years 2029-2031; expected days come from an oracle in the test.
#![allow(
    clippy::format_push_string,
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::needless_pass_by_value,
    clippy::similar_names,
    clippy::items_after_statements,
    clippy::many_single_char_names,
    clippy::type_complexity,
    clippy::needless_range_loop,
    clippy::assert_is_empty,
    clippy::format_collect,
    clippy::single_match_else
)] // class tests: a test fails by panicking; tables and generated text

use crate::due_resolve::decide;
use chrono::{Datelike, NaiveDate};
use serde_json::{Value, json};
use tks_chunker::correspondence::correspondence_blocks;

fn d(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

/// The reading of a year-less month/day nearest to `anchor` (the year-less rule's "nearest reading").
fn nearest(month: u32, day: u32, anchor: NaiveDate) -> NaiveDate {
    (anchor.year() - 1..=anchor.year() + 1)
        .filter_map(|y| NaiveDate::from_ymd_opt(y, month, day))
        .min_by_key(|x| (*x - anchor).num_days().abs())
        .unwrap()
}

/// A document of `kind` that carries `sentence` in a message written on `written` (a thread), or on its own date (no thread).
fn doc_of(kind: &str, sentence: &str, written: NaiveDate, doc_date: NaiveDate) -> (String, Value, bool) {
    let meta = json!({"date": doc_date.to_string(), "file": format!("{kind}.md")});
    match kind {
        "ticket" => (
            format!(
                "Source: ticket\nId: 4471\nSubject: Feed lag on the Corvid importer\nDate: {doc_date}\n\nImporter lags behind.\n\n\
--- quella @ {written}T09:00:00Z (reply)\nLooking into it now.\n\n--- ivo.brandt @ {written}T15:30:00Z (reply)\n{sentence}\n\n\
--- quella @ {doc_date}T08:00:00Z (reply)\nThanks, following.\n"
            ),
            meta,
            false,
        ),
        "mail" => (
            format!(
                "Subject: RE: Halvard cutover\n\n--- Pell, Ansa <ansa@example.net> @ {written}T10:00:00Z\nHi team, {sentence}\n\n\
--- Marsh, Quella <qmarsh@example.net> @ {doc_date}T11:00:00Z\nNoted.\n"
            ),
            meta,
            false,
        ),
        "meeting" => (
            format!(
                "Tamsin weekly sync\nAttendees: Bram Oyelaran, Nell Fisk\n\nAction items\n- {sentence}\n"
            ),
            json!({"date": written.to_string(), "file": "sync.md"}),
            true,
        ),
        _ => (
            format!("# Design: Halvard storage tiers\n\n## Plan\n\n{sentence}\n\n## Risks\n\nNone yet.\n"),
            json!({"date": written.to_string(), "file": "design.md"}),
            false,
        ),
    }
}

fn run(text: &str, meta: &Value, meeting: bool, needle: &str) -> Value {
    let blocks = if meeting {
        Vec::new()
    } else {
        correspondence_blocks(text, meta)
    };
    let b = text
        .find(needle)
        .unwrap_or_else(|| panic!("{needle:?} not in {text}"));
    let s = text[..b].chars().count();
    let rec = json!({"kind": "milestone", "text": "x", "quote": needle, "due": null, "due_raw": null});
    decide(
        &rec,
        Some((s, s + needle.chars().count())),
        &blocks,
        meeting,
        meta,
        "",
    )
    .unwrap()
}

/// SW-5 (and RX-12's label set): a year-less day written right after a planned-date label (ECD, ETA, ETC, target / target date,
/// due date, completion / go-live / launch date, expected completion date, new date), with or without a joiner, resolves to the
/// reading nearest where it was WRITTEN (the message date in a thread, else the document date), confidence at most medium; every
/// label, joiner, day form and document kind, across year ends.
#[test]
fn class_a_yearless_day_after_a_target_label_is_a_due() {
    let labels = [
        "ECD",
        "ETA",
        "ETC",
        "Target",
        "target date",
        "Due date",
        "completion date",
        "go-live date",
        "Launch date",
        "expected completion date",
        "new due date",
        "New target date",
    ];
    let joiners = ["", ":", " -", " is", " now", " moved to", " pushed to"];
    // (form, month, day)
    let forms: [(&str, u32, u32); 6] = [
        ("12/20", 12, 20),
        ("1/5", 1, 5),
        ("Dec 20", 12, 20),
        ("January 5th", 1, 5),
        ("5 Jan", 1, 5),
        ("Mon 12/20", 12, 20),
    ];
    let mut n = 0;
    let mut bad = Vec::new();
    for (written, doc_date) in [
        (d("2029-12-11"), d("2030-06-25")),
        (d("2030-12-28"), d("2031-06-30")),
        (d("2031-01-03"), d("2031-07-02")),
    ] {
        for (li, label) in labels.iter().enumerate() {
            for (ji, joiner) in joiners.iter().enumerate() {
                let (form, m, day) = forms[(li + ji) % forms.len()];
                let kind = ["ticket", "mail", "meeting", "design"][(li + ji + n) % 4];
                let sentence = format!("Rollout of the Corvid importer fix, {label}{joiner} {form}.");
                let (text, meta, meeting) = doc_of(kind, &sentence, written, doc_date);
                let got = run(&text, &meta, meeting, &sentence);
                let want = nearest(m, day, written);
                if got["iso"] != json!(want.to_string())
                    || !matches!(got["confidence"].as_str(), Some("medium" | "low"))
                {
                    bad.push(format!(
                        "{kind}: {sentence:?} written {written}: want {want}, got {got}"
                    ));
                }
                n += 1;
            }
        }
    }
    assert!(bad.is_empty(), "{} of {n}:\n{}", bad.len(), bad.join("\n"));
    assert!(n >= 200);
}

/// SW-5 near-misses: a label not followed by a day (a duration, a version, TBD, another sentence), a day with no label, or a word
/// that only contains a label, is never resolved as a target day.
#[test]
fn class_a_target_label_near_miss_is_no_due() {
    for (written, doc_date) in [
        (d("2029-12-11"), d("2030-01-20")),
        (d("2031-03-02"), d("2031-03-09")),
    ] {
        for kind in ["ticket", "mail", "meeting", "design"] {
            for sentence in [
                "ETA 2 weeks after the vendor replies.",
                "Target 1.5 of the client ships later.",
                "ECD TBD, waiting on the vendor.",
                "The target audience is 12 teams.",
                "Estimated 12/20 by the vendor, not confirmed.",
                "The fix lands 12/20.",
                "Etan Velt joins 12/20.",
                "We have no ECD yet. Nell Fisk is out 12/20.",
            ] {
                let (text, meta, meeting) = doc_of(kind, sentence, written, doc_date);
                let got = run(&text, &meta, meeting, sentence);
                assert!(
                    got["rule"] != json!("absolute_target"),
                    "{kind}: {sentence:?} gave {got}"
                );
            }
        }
    }
}

/// RX-1 through the post-pass: an anchored phrase (a day relative to a holiday) is resolved from the day its MESSAGE was written,
/// not the document's later date, in every document kind; written before the holiday it is this year's occurrence.
#[test]
fn class_an_anchored_phrase_resolves_from_where_it_was_written() {
    // Labor Day: 2029-09-03, 2030-09-02, 2031-09-01 (first Monday of September)
    for (written, doc_date, labor) in [
        (d("2029-08-20"), d("2029-10-01"), d("2029-09-03")),
        (d("2030-08-14"), d("2030-09-30"), d("2030-09-02")),
        (d("2031-08-25"), d("2031-11-02"), d("2031-09-01")),
    ] {
        for kind in ["ticket", "mail", "meeting", "design"] {
            for (phrase, want) in [
                ("the Friday after Labor Day", labor + chrono::Duration::days(4)),
                ("the day before Labor Day", labor - chrono::Duration::days(1)),
                (
                    "the Wednesday of Labor Day week",
                    labor + chrono::Duration::days(2),
                ),
            ] {
                let sentence = format!("Ivo Brandt will finish the importer runbook by {phrase}.");
                let (text, meta, meeting) = doc_of(kind, &sentence, written, doc_date);
                let got = run(&text, &meta, meeting, &sentence);
                assert_eq!(
                    got["iso"],
                    json!(want.to_string()),
                    "{kind}: {sentence:?} written {written}: {got}"
                );
                assert_eq!(
                    got["rule"].as_str().map(|r| r.starts_with("anchored")),
                    Some(true),
                    "{got}"
                );
            }
        }
    }
}
