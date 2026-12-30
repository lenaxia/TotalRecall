//! `resolve` and `resolve_field` on the cases of the module documentation and on the impossible dates of D32.

use crate::{Resolution, resolve, resolve_field};
use chrono::NaiveDate;
use serde_json::{Value, json};

fn res(raw: &str, anchor: &str, text: &str, quote: &str, dir: Option<&str>) -> Option<Resolution> {
    resolve(raw, &json!({"date": anchor}), text, quote, dir).unwrap()
}

#[test]
fn year_choice_by_direction() {
    let r = res("Feb 12", "2026-12-10", "", "", Some("future")).unwrap();
    assert_eq!((r.iso.as_str(), r.confidence.as_str()), ("2027-02-12", "medium"));
    assert_eq!(r.basis, "doc-anchor:date(2026-12-10);direction=future(extractor)");
    let r = res("Feb 12", "2026-12-10", "", "", Some("past")).unwrap();
    assert_eq!(r.iso, "2026-02-12");
    let r = res("Feb 12", "2026-12-10", "", "", None).unwrap();
    assert_eq!(
        (r.direction.as_str(), r.direction_source.as_str()),
        ("unknown", "none")
    );
    // a cue in the quote decides when the extractor says nothing
    let r = res(
        "Mar 3",
        "2026-12-10",
        "was merged Mar 3",
        "was merged Mar 3",
        None,
    )
    .unwrap();
    assert_eq!(
        (r.iso.as_str(), r.direction_source.as_str()),
        ("2026-03-03", "cue")
    );
}

#[test]
fn explicit_years_and_periods() {
    let r = res("March 5, 2031", "2026-12-10", "", "", None).unwrap();
    assert_eq!(
        (r.iso.as_str(), r.confidence.as_str(), r.basis.as_str()),
        ("2031-03-05", "high", "explicit-year")
    );
    let r = res("Q3 2027", "2026-12-10", "", "", None).unwrap();
    assert_eq!(
        (r.iso.as_str(), r.end.as_deref(), r.period.as_deref()),
        ("2027-07-01", Some("2027-09-30"), Some("q3"))
    );
    let r = res("mid-March", "2026-12-10", "", "", Some("future")).unwrap();
    assert_eq!(
        (r.iso.as_str(), r.end.as_deref()),
        ("2027-03-11", Some("2027-03-20"))
    );
    assert_eq!(r.confidence, "medium");
    let r = res("March", "2026-12-10", "", "", Some("future")).unwrap();
    assert_eq!(
        (r.iso.as_str(), r.end.as_deref(), r.period.as_deref()),
        ("2027-03-01", Some("2027-03-31"), Some("march"))
    );
    assert!(r.basis.ends_with(";month-granularity"));
}

#[test]
fn weekday_picks_the_year() {
    let r = res("Mon Mar 2", "2026-12-10", "", "", None).unwrap();
    assert_eq!(r.iso, "2026-03-02");
    assert_eq!(r.confidence, "high");
    assert_eq!(
        r.basis,
        "weekday:mon;doc-anchor:date(2026-12-10);direction=unknown(none)"
    );
    // AS-2: a weekday never moves a `future` date more than DIRECTION_GUARD_DAYS before the anchor
    let r = res("Mon Mar 2", "2026-12-10", "", "", Some("future")).unwrap();
    assert_eq!(r.iso, "2027-03-02");
    assert_eq!(
        r.basis,
        "doc-anchor:date(2026-12-10);direction=future(extractor);weekday-mismatch=mon"
    );
    // a weekday that fits no nearby year is ignored and noted
    let r = res("Wed Mar 2", "2026-12-10", "", "", Some("future")).unwrap();
    assert_eq!(r.iso, "2027-03-02");
    assert!(r.basis.ends_with(";weekday-mismatch=wed"), "{}", r.basis);
    assert_eq!(r.confidence, "medium");
}

#[test]
fn impossible_dates_are_unresolved_never_a_fault() {
    for raw in [
        "Feb 30",
        "Apr 31",
        "Mar 33",
        "0/5",
        "0/0",
        "13/13",
        "Jun 31",
        "2/30",
        "Feb 0",
        "99/99",
        "Feb 30, 2024",
        "Apr 31, 2026",
    ] {
        for dir in [None, Some("past"), Some("future"), Some("unknown")] {
            assert_eq!(res(raw, "2026-12-10", "", "", dir), None, "{raw} {dir:?}");
        }
    }
}

#[test]
fn day_zero_with_an_explicit_year_is_unresolved() {
    // D38: `p.day is None` means "a month, no day"; a written day 0 is a day that does not exist
    for raw in ["Jan 0, 2026", "0 Jan 2026", "1/0/2026"] {
        assert_eq!(res(raw, "2026-12-10", "", "", None), None, "{raw}");
    }
    assert_eq!(
        res("Jan 0", "2026-12-10", "", "", None),
        None,
        "without a year too"
    );
    let r = res("Jan 2026", "2026-12-10", "", "", None).unwrap();
    assert_eq!(
        (r.iso.as_str(), r.period.as_deref()),
        ("2026-01-01", Some("january"))
    );
}

#[test]
fn feb_29_widens_in_bounded_steps() {
    // a non-leap anchor window: the next leap year is found by widening
    let r = res("Feb 29", "2026-12-10", "", "", Some("future")).unwrap();
    assert_eq!(r.iso, "2028-02-29");
    let r = res("Feb 29", "2026-12-10", "", "", Some("past")).unwrap();
    assert_eq!(r.iso, "2024-02-29");
    // across the 2100 gap (not a leap year) the window needs 12 years
    let r = res("Feb 29", "2097-06-01", "", "", Some("future")).unwrap();
    assert_eq!(r.iso, "2104-02-29");
    assert_eq!(
        res("Feb 29, 2026", "2026-12-10", "", "", None),
        None,
        "explicit non-leap year"
    );
}

#[test]
fn the_ends_of_the_calendar_do_not_overflow() {
    // `anchor - 3 days` leaves the calendar: the reference's OverflowError is swallowed into `unresolved`
    assert_eq!(res("Mar 1", "0001-01-01", "", "", Some("future")), None);
    assert_eq!(res("Mar 1", "9999-12-31", "", "", Some("past")), None);
    assert!(res("Mar 1", "0001-01-10", "", "", Some("future")).is_some());
    assert_eq!(
        res("Dec 31", "9999-12-31", "", "", Some("unknown")).map(|r| r.iso),
        Some("9998-12-31".into())
    );
}

#[test]
fn year_token_quirk_is_reproduced() {
    // a year outside 0001..9999 is not matched by the date patterns, so the rest resolves against the anchor
    // (quarantined conformance cases pin this accident; `--run-quarantined` shows Rust reproduces it)
    let r = res("Dec 31, 10000", "2026-12-10", "", "", Some("future")).unwrap();
    assert_eq!(r.iso, "2026-12-31");
    assert!(!r.basis.contains("explicit-year"));
}

#[test]
fn resolve_field_reports_unresolved_without_a_fault() {
    let meta = json!({"date": "2026-12-10"});
    let (iso, info) = resolve_field(
        &Value::Null,
        &json!("Feb 30"),
        &meta,
        "",
        "",
        Some("future"),
        &Value::Null,
    )
    .unwrap();
    assert_eq!(iso, None);
    assert_eq!(info["basis"], "unresolved");
    assert_eq!(info["confidence"], "low");
    assert_eq!(info["direction_source"], "extractor");
    let (iso, info) = resolve_field(
        &json!("2027-03-01"),
        &json!("Apr 31"),
        &meta,
        "",
        "",
        None,
        &Value::Null,
    )
    .unwrap();
    assert_eq!(iso.as_deref(), Some("2027-03-01"));
    assert_eq!(info["basis"], "llm-iso-unverified");
    assert_eq!(info["direction_source"], "none");
    // a bare year is a year-wide span
    let (iso, info) = resolve_field(
        &json!("2029-06-01"),
        &json!("2029"),
        &meta,
        "",
        "",
        None,
        &Value::Null,
    )
    .unwrap();
    assert_eq!(iso.as_deref(), Some("2029-01-01"));
    assert_eq!(
        (
            info["end"].as_str(),
            info["precision"].as_str(),
            info["llm_iso"].as_str()
        ),
        (Some("2029-12-31"), Some("year"), Some("2029-06-01"))
    );
    // a phrase that is no date keeps the LLM value untouched
    let (iso, info) = resolve_field(
        &json!("2026-05-01"),
        &json!("next Friday"),
        &meta,
        "",
        "",
        None,
        &Value::Null,
    )
    .unwrap();
    assert_eq!((iso.as_deref(), info), (Some("2026-05-01"), Value::Null));
}

#[test]
fn display_and_precision() {
    use crate::{display, info_precision, precision_of};
    assert_eq!(precision_of(&json!("march")), "month");
    assert_eq!(precision_of(&json!("Q3")), "quarter");
    assert_eq!(precision_of(&json!("h2")), "half");
    assert_eq!(precision_of(&json!("2029")), "year");
    assert_eq!(precision_of(&json!("mid-march")), "period");
    assert_eq!(precision_of(&Value::Null), "day");
    assert_eq!(
        info_precision(&json!({"end": "2027-09-30", "period": "q3"})),
        "quarter"
    );
    assert_eq!(
        display(
            &json!("2027-07-01"),
            &json!({"end": "2027-09-30", "period": "q3"})
        ),
        json!("Q3 2027 (quarter)")
    );
    assert_eq!(
        display(&json!("2027-06-01"), &json!({"precision": "month"})),
        json!("Jun 2027 (month)")
    );
    assert_eq!(display(&json!("2027-06-01"), &Value::Null), json!("2027-06-01"));
    let _ = NaiveDate::from_ymd_opt(2027, 1, 1);
}

#[test]
fn message_anchor_beats_a_date_the_message_talks_about() {
    // AS-1: the prose date 7/31/2026 is what the message is about; the block's own timestamp is when it was written
    let t = "Priya @ 2026-03-02T10:00:00Z\nThe original ask was 7/31/2026; ship by Dec 1.\n\nDana @ 2026-03-04T10:00:00Z\nok\n";
    let r = res("Dec 1", "2026-03-05", t, "ship by Dec 1", Some("future")).unwrap();
    assert_eq!(r.iso, "2026-12-01");
    assert_eq!(r.basis, "message-anchor:2026-03-02;direction=future(extractor)");
}

#[test]
fn xf2_end_of_year_and_year_from_quote() {
    let m = json!({"date": "2026-03-05"});
    let (iso, info) = resolve_field(
        &Value::Null,
        &json!("end of 2027"),
        &m,
        "",
        "",
        None,
        &Value::Null,
    )
    .unwrap();
    assert_eq!(iso.as_deref(), Some("2027-12-31"));
    assert_eq!(info["basis"], "explicit-year;end-of-year");
    assert_eq!(info["precision"], "day");
    let m = json!({"date": "2026-11-20"});
    let q = "on track for December 1";
    let (iso, info) = resolve_field(
        &json!("2027-12-01"),
        &Value::Null,
        &m,
        "we are on track for December 1",
        q,
        None,
        &Value::Null,
    )
    .unwrap();
    assert_eq!(iso.as_deref(), Some("2026-12-01"));
    assert_eq!(
        info["basis"],
        "doc-anchor:date(2026-11-20);direction=future(cue);year-from-quote"
    );
    assert_eq!(info["llm_iso"], "2027-12-01");
}
