//! Tests of `stated` (RX-10): synthetic tables, lists and sentences, invented projects and years 2027-2031.

use crate::stated::{parse_span, restate, stated_on};
use chrono::NaiveDate;

fn d(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

fn on(
    text: &str,
    quote: &str,
    value: Option<&str>,
    anchor: &str,
) -> Option<(String, &'static str, &'static str)> {
    stated_on(text, quote, value.map(d), d(anchor), Some("MDY"))
        .map(|s| (s.iso.format("%Y-%m-%d").to_string(), s.basis, s.confidence))
}

const HISTORY: &str = "# Retro of the Lantern migration\n\n## How the target moved\n\n| When set | Target | Source |\n| --- | --- | --- |\n\
| 2/14/2028 | Finish 6/30/2028 | kickoff deck |\n| Late 2028 | Launch moves to **3/15/2029** | plan (rev 4) |\n| ~2/2029 | Launch 5/20/2029 | status mail |\n\
| 4-5/2029 | Launch 7/1/2029 | plan update |\n\n## Summary\n\n- **Planned:** 12 weeks, launch **3/15/2029**.\n";

#[test]
fn a_when_column_dates_its_row() {
    let q = "| 2/14/2028 | Finish 6/30/2028 | kickoff deck |";
    assert_eq!(
        on(HISTORY, q, Some("2028-06-30"), "2030-01-10"),
        Some(("2028-02-14".into(), "when_column", "high"))
    );
    // an approximate row: the middle of its span, a month is medium, a range of months too
    let q = "| ~2/2029 | Launch 5/20/2029 | status mail |";
    assert_eq!(
        on(HISTORY, q, Some("2029-05-20"), "2030-01-10"),
        Some(("2029-02-14".into(), "when_column", "low"))
    );
    let q = "| 4-5/2029 | Launch 7/1/2029 | plan update |";
    assert_eq!(
        on(HISTORY, q, Some("2029-07-01"), "2030-01-10"),
        Some(("2029-05-01".into(), "when_column", "low"))
    );
    let q = "| Late 2028 | Launch moves to **3/15/2029** | plan (rev 4) |";
    assert_eq!(
        on(HISTORY, q, Some("2029-03-15"), "2030-01-10"),
        Some(("2028-10-31".into(), "when_column", "low"))
    );
}

#[test]
fn a_restatement_without_its_own_date_takes_the_date_its_value_was_set() {
    // the summary line restates the late-2028 value: it is history, not the newest statement
    let q = "- **Planned:** 12 weeks, launch **3/15/2029**.";
    let got = on(HISTORY, q, Some("2029-03-15"), "2030-01-10").unwrap();
    assert_eq!((got.0.as_str(), got.1), ("2028-10-31", "value_dated_in_document"));
    assert_eq!(got.2, "low");
    // and it orders before the later rows
    assert!(got.0.as_str() < "2029-02-14");
}

#[test]
fn approximate_rows_keep_the_table_order() {
    let t = "| When | Estimate | Note |\n|---|---|---|\n| 12/20/2028 | 9/1/2029 | a |\n| Late 2028 | 10/1/2029 | b |\n| 3/1/2029 | 11/1/2029 | c |\n";
    // late 2028's middle (10/31) lies before the row above it: it is kept at that row's day
    assert_eq!(
        on(
            t,
            "| Late 2028 | 10/1/2029 | b |",
            Some("2029-10-01"),
            "2029-06-01"
        )
        .unwrap()
        .0,
        "2028-12-20"
    );
}

#[test]
fn a_timeline_date_column_is_not_the_value_and_a_value_column_is_not_a_when_column() {
    let t = "| Date | Event |\n|---|---|\n| 3/1/2029 | Planned launch |\n| 1/5/2029 | Kickoff; launch set for 3/1/2029 |\n\n\
| Milestone | Owner | Date |\n|---|---|---|\n| Beta | Rowan | 2/2/2029 |\n";
    // the row's date IS the value: the statement is dated by the row that set it
    assert_eq!(
        on(
            t,
            "| 3/1/2029 | Planned launch |",
            Some("2029-03-01"),
            "2029-06-01"
        )
        .unwrap()
        .1,
        "value_dated_in_document"
    );
    assert_eq!(
        on(
            t,
            "| 1/5/2029 | Kickoff; launch set for 3/1/2029 |",
            Some("2029-03-01"),
            "2029-06-01"
        )
        .unwrap()
        .0,
        "2029-01-05"
    );
    // a trailing Date column is a value column
    assert_eq!(on(t, "| Beta | Rowan | 2/2/2029 |", None, "2029-06-01"), None);
}

#[test]
fn sentences_with_their_own_dates() {
    let anchor = "2030-03-01";
    let t = "Notes.\n\n- 6/2029: the ship date moved to 11/15/2029.\n\nIn August 2029, the owner became Quill.\n\
The date was set on 9/12/2029 after review. Ownership moves to Tarn as of December 2, 2029. We ship on 4/1/2030.\n";
    assert_eq!(
        on(t, "the ship date moved to 11/15/2029", Some("2029-11-15"), anchor)
            .unwrap()
            .1,
        "leading_date"
    );
    assert_eq!(
        on(t, "the ship date moved to 11/15/2029", Some("2029-11-15"), anchor)
            .unwrap()
            .0,
        "2029-06-15"
    );
    assert_eq!(
        on(t, "the owner became Quill", None, anchor).unwrap().0,
        "2029-08-16"
    );
    assert_eq!(
        on(t, "The date was set on 9/12/2029 after review", None, anchor).unwrap(),
        ("2029-09-12".into(), "change_verb", "high")
    );
    assert_eq!(
        on(t, "Ownership moves to Tarn as of December 2, 2029", None, anchor).unwrap(),
        ("2029-12-02".into(), "as_of", "high")
    );
    // a date that is not before the document is not a stated-on date
    assert_eq!(on(t, "We ship on 4/1/2030", Some("2030-04-01"), anchor), None);
}

#[test]
fn previously_x_now_y_makes_x_history() {
    let t = "Status: the launch is now 9/9/2029 (previously 7/7/2029).\n";
    let old = on(
        t,
        "the launch is now 9/9/2029 (previously 7/7/2029)",
        Some("2029-07-07"),
        "2029-05-01",
    )
    .unwrap();
    assert_eq!(old, ("2029-04-30".into(), "replaced_in_sentence", "low"));
    assert_eq!(
        on(
            t,
            "the launch is now 9/9/2029 (previously 7/7/2029)",
            Some("2029-09-09"),
            "2029-05-01"
        ),
        None
    );
    let t2 = "The date slipped from 7/7/2029 to 9/9/2029.\n";
    assert_eq!(
        on(
            t2,
            "The date slipped from 7/7/2029 to 9/9/2029",
            Some("2029-07-07"),
            "2029-05-01"
        )
        .unwrap()
        .1,
        "replaced_in_sentence"
    );
    // a plain range is not a replacement
    let t3 = "The rollout window is 7/7/2029 to 9/9/2029.\n";
    assert_eq!(
        on(
            t3,
            "The rollout window is 7/7/2029 to 9/9/2029",
            Some("2029-07-07"),
            "2029-05-01"
        ),
        None
    );
}

#[test]
fn spans() {
    let a = d("2031-01-01");
    let p = |s: &str| {
        parse_span(s, a, Some("MDY")).map(|x| {
            (
                x.start.to_string(),
                x.end.to_string(),
                x.precision,
                x.confidence(),
            )
        })
    };
    assert_eq!(
        p("late 2029"),
        Some(("2029-09-01".into(), "2029-12-31".into(), "period", "low"))
    );
    assert_eq!(
        p("~2/2030"),
        Some(("2030-02-01".into(), "2030-02-28".into(), "month", "low"))
    );
    assert_eq!(
        p("4–5/2030"),
        Some(("2030-04-01".into(), "2030-05-31".into(), "month", "low"))
    );
    assert_eq!(
        p("Q3 2029"),
        Some(("2029-07-01".into(), "2029-09-30".into(), "quarter", "low"))
    );
    assert_eq!(
        p("H2 2029"),
        Some(("2029-07-01".into(), "2029-12-31".into(), "half", "low"))
    );
    assert_eq!(
        p("mid-March 2030"),
        Some(("2030-03-11".into(), "2030-03-20".into(), "period", "medium"))
    );
    assert_eq!(
        p("12/2029 – mid-1/2030"),
        Some(("2029-12-01".into(), "2030-01-20".into(), "period", "low"))
    );
    assert_eq!(
        p("~2/25 – 3/4/2030"),
        Some(("2030-02-25".into(), "2030-03-04".into(), "period", "low"))
    );
    assert_eq!(
        p("2029"),
        Some(("2029-01-01".into(), "2029-12-31".into(), "year", "low"))
    );
    assert_eq!(
        p("Second half of May 2029"),
        Some(("2029-05-16".into(), "2029-05-31".into(), "period", "medium"))
    );
    assert_eq!(
        p("9/30"),
        Some(("2030-09-30".into(), "2030-09-30".into(), "day", "high"))
    );
    assert_eq!(p("Retro baseline"), None);
    assert_eq!(p("Actual"), None);
    // the document's order: DMY reads day first
    assert_eq!(
        parse_span("3/4/2030", a, Some("DMY")).map(|x| x.start.to_string()),
        Some("2030-04-03".into())
    );
}

#[test]
fn restate_only_touches_a_value_dated_by_its_document() {
    let q = "| 2/14/2028 | Finish 6/30/2028 | kickoff deck |";
    assert!(
        restate(
            HISTORY,
            q,
            "target_date",
            "2028-06-30",
            Some("2030-01-10"),
            "2030-01-10",
            Some("MDY")
        )
        .is_some()
    );
    // the extraction already gave its own date
    assert!(
        restate(
            HISTORY,
            q,
            "target_date",
            "2028-06-30",
            Some("2028-02-01"),
            "2030-01-10",
            Some("MDY")
        )
        .is_none()
    );
    let info = restate(
        HISTORY,
        q,
        "target_date",
        "2028-06-30",
        Some("2030-01-10"),
        "2030-01-10",
        Some("MDY"),
    )
    .unwrap()
    .info("2030-01-10", Some("2030-01-10"));
    assert_eq!(info["reported_on"], "2030-01-10");
    assert_eq!(info["extracted_valid_from"], "2030-01-10");
    assert_eq!(info["iso"], "2028-02-14");
}

#[test]
fn the_new_value_of_a_move_is_not_history() {
    let t = "The pilot moved from 7/7/2029 to 9/9/2029.\n";
    assert_eq!(
        on(
            t,
            "The pilot moved from 7/7/2029 to 9/9/2029",
            Some("2029-09-09"),
            "2029-05-01"
        ),
        None
    );
    assert!(
        on(
            t,
            "The pilot moved from 7/7/2029 to 9/9/2029",
            Some("2029-07-07"),
            "2029-05-01"
        )
        .is_some()
    );
}

#[test]
fn a_date_of_another_sentence_or_clause_is_not_the_stated_date() {
    // sentences glued without a space after the stop
    let t = "Record your status in the tracker.[Change window] Ops confirmed on 4/2/2029 that deploys may proceed.\n";
    assert_eq!(
        on(t, "Record your status in the tracker.", None, "2029-04-20"),
        None
    );
    // a month-number year (`07/2028`) is one date, and `updated` is not a change of the statement
    let t2 = "they were last updated in 07/2028, we can proceed with the purge.\n";
    assert_eq!(on(t2, "we can proceed with the purge", None, "2029-03-01"), None);
    // a year-less date far before the document is not read as last year's
    let t3 = "Mid-October: the pipeline carries live data.\n";
    assert_eq!(
        on(
            t3,
            "Mid-October: the pipeline carries live data.",
            Some("2029-10-15"),
            "2029-09-20"
        ),
        None
    );
}

#[test]
fn a_value_elsewhere_counts_only_when_the_row_is_about_the_same_thing() {
    let t = "| When | Change |\n|---|---|\n| 1/3/2029 | Vendor invoice due 6/1/2029 |\n\nThe gateway cutover is planned for 6/1/2029.\n";
    assert_eq!(
        on(
            t,
            "The gateway cutover is planned for 6/1/2029.",
            Some("2029-06-01"),
            "2029-02-01"
        ),
        None
    );
    let t2 = "| When | Change |\n|---|---|\n| 1/3/2029 | Gateway cutover set to 6/1/2029 |\n\nThe gateway cutover is planned for 6/1/2029.\n";
    assert_eq!(
        on(
            t2,
            "The gateway cutover is planned for 6/1/2029.",
            Some("2029-06-01"),
            "2029-02-01"
        )
        .unwrap()
        .0,
        "2029-01-03"
    );
}
