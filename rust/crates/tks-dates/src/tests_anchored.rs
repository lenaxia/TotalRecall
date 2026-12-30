//! Tests of `anchored` (RX-1): synthetic phrases, several years, the default calendar and a replaced one.

use crate::anchored::{Calendar, parse_day_of};
use chrono::NaiveDate;

fn d(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

fn res(phrase: &str, anchor: &str) -> Option<(String, Option<String>, &'static str, String)> {
    Calendar::default_calendar()
        .resolve(phrase, d(anchor))
        .map(|r| (r.iso, r.end, r.confidence, r.rule))
}

fn iso(phrase: &str, anchor: &str) -> Option<String> {
    res(phrase, anchor).map(|r| r.0)
}

#[test]
fn shipped_calendar_parses() {
    let c = Calendar::from_json(crate::anchored::DEFAULT_CALENDAR_JSON).unwrap();
    assert!(c.holidays.len() >= 8);
    assert!(c.holidays.iter().any(|h| h.major));
}

#[test]
fn day_rules_are_rules_not_years() {
    let t = parse_day_of("4th thu of nov").unwrap();
    assert_eq!(t.in_year(2027), Some(d("2027-11-25")));
    assert_eq!(t.in_year(2031), Some(d("2031-11-27")));
    assert_eq!(
        parse_day_of("last mon of may").unwrap().in_year(2029),
        Some(d("2029-05-28"))
    );
    assert_eq!(
        parse_day_of("1st mon of sep +1").unwrap().in_year(2028),
        Some(d("2028-09-05"))
    );
    assert_eq!(
        parse_day_of("12-25").unwrap().in_year(2030),
        Some(d("2030-12-25"))
    );
    assert!(parse_day_of("13-01").is_err());
    assert!(parse_day_of("6th mon of may").is_err());
    assert_eq!(parse_day_of("5th mon of feb").unwrap().in_year(2027), None);
}

#[test]
fn weekday_after_a_holiday_week() {
    // Thanksgiving 2027 is Thursday 11-25; its week is 11-22..11-28; the Monday after it 11-29
    assert_eq!(
        iso("the Monday after the holiday week", "2027-11-12"),
        Some("2027-11-29".into())
    );
    assert_eq!(
        iso("Wednesday following Thanksgiving week", "2027-11-01"),
        Some("2027-12-01".into())
    );
    // the day itself: the Friday after Thanksgiving is the next day
    assert_eq!(
        iso("the Friday after Thanksgiving", "2027-11-01"),
        Some("2027-11-26".into())
    );
    // a later year, a different weekday layout
    assert_eq!(
        iso("the Tuesday after the holiday week", "2031-11-14"),
        Some("2031-12-02".into())
    );
}

#[test]
fn weekday_before_and_of() {
    assert_eq!(
        iso("the Thursday before Labor Day", "2028-08-20"),
        Some("2028-08-31".into())
    );
    assert_eq!(
        iso("the Wednesday of Thanksgiving week", "2027-11-10"),
        Some("2027-11-24".into())
    );
    // the neighbouring day itself
    assert_eq!(
        iso("the day before Independence Day", "2028-06-01"),
        Some("2028-07-03".into())
    );
    assert_eq!(
        iso("the day after Labor Day", "2028-08-01"),
        Some("2028-09-05".into())
    );
}

#[test]
fn weeks_around_a_reference_are_spans() {
    let r = res("the week after Thanksgiving", "2027-11-03").unwrap();
    assert_eq!((r.0.as_str(), r.1.as_deref()), ("2027-11-29", Some("2027-12-05")));
    let r = res("end of the week after Memorial Day", "2029-05-10").unwrap();
    assert_eq!((r.0.as_str(), r.1), ("2029-06-08", None));
    let r = res("the week before Christmas", "2029-12-03").unwrap();
    assert_eq!(r.0, "2029-12-17");
}

#[test]
fn the_holidays_is_the_whole_major_period() {
    // Christmas 2028 is a Monday; New Year's Day 2029 a Monday: the period runs 12-25 .. 2029-01-07
    let r = res("after the holidays", "2028-12-11").unwrap();
    assert_eq!((r.0.as_str(), r.2), ("2029-01-08", "low"));
    let r = res("before the holiday break", "2028-12-11").unwrap();
    assert_eq!((r.0.as_str(), r.2), ("2028-12-22", "low"));
    // a season word means the season even when a shorter major holiday comes first
    assert_eq!(
        iso("after the holiday season", "2028-11-10"),
        Some("2029-01-08".into())
    );
    // the singular `holiday week` is the nearest major holiday's week
    assert_eq!(
        iso("the Friday after the holiday week", "2028-11-10"),
        Some("2028-12-01".into())
    );
}

#[test]
fn generic_reference_confidence() {
    // mid November: Thanksgiving week is next, Christmas well after it -> medium
    assert_eq!(
        res("the Friday after the holiday week", "2029-11-09").unwrap().2,
        "medium"
    );
    // early November three years on: the same rule, another calendar day
    assert_eq!(
        iso("the Friday after the holiday week", "2029-11-09"),
        Some("2029-11-30".into())
    );
    // in the summer the nearest major holiday is months away -> low
    assert_eq!(
        res("the Monday after the holiday week", "2027-07-01").unwrap().2,
        "low"
    );
    // named references are high
    assert_eq!(res("the Monday after Labor Day", "2027-08-01").unwrap().2, "high");
}

#[test]
fn relative_week_shapes() {
    // anchor Wednesday 2027-03-10
    assert_eq!(
        iso("the Friday after next", "2027-03-10"),
        Some("2027-03-26".into())
    );
    let r = res("the week after next", "2027-03-10").unwrap();
    assert_eq!((r.0.as_str(), r.1.as_deref()), ("2027-03-22", Some("2027-03-28")));
    assert_eq!(
        iso("end of the following week", "2027-03-10"),
        Some("2027-03-19".into())
    );
    assert_eq!(iso("a week from Monday", "2027-03-10"), Some("2027-03-22".into()));
    assert_eq!(
        iso("the Tuesday after next week", "2027-03-10"),
        Some("2027-03-23".into())
    );
}

#[test]
fn the_occurrence_not_over_at_the_anchor() {
    // written after this year's Labor Day: next year's
    assert_eq!(
        iso("the Monday after Labor Day", "2027-09-20"),
        Some("2028-09-11".into())
    );
}

#[test]
fn not_this_shape() {
    for p in [
        "Friday",
        "next week",
        "after lunch",
        "the holiday party",
        "by 12/04",
    ] {
        assert_eq!(iso(p, "2027-11-12"), None, "{p}");
    }
}

#[test]
fn find_spans_prefer_the_longest_at_a_position() {
    let c = Calendar::default_calendar();
    let t: Vec<char> = "Ship it by the Friday following the holiday week, then rest."
        .chars()
        .collect();
    let f = c.find(&t);
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].2, crate::anchored::SHAPE_DAY);
    let s: String = t[f[0].0..f[0].1].iter().collect();
    assert_eq!(s, "the Friday following the holiday week");
}

#[test]
fn a_replaced_calendar() {
    let c = Calendar::from_json(
        r#"{"holidays": [{"name": "Founders Day", "aliases": ["founders day"], "date": "2nd fri of oct", "major": true}]}"#,
    )
    .unwrap();
    // 2nd Friday of October 2027 = 10-08; its week 10-04..10-10; the Monday after 10-11
    assert_eq!(
        c.resolve("the Monday after Founders Day week", d("2027-09-15"))
            .unwrap()
            .iso,
        "2027-10-11"
    );
    assert_eq!(
        c.resolve("the Monday after the holiday week", d("2027-09-15"))
            .unwrap()
            .iso,
        "2027-10-11"
    );
    // the default holidays are gone
    assert!(
        c.resolve("the Friday after Thanksgiving", d("2027-11-01"))
            .is_none()
    );
    assert!(Calendar::from_json(r#"{"holidays": [{"name": "x", "date": "nonsense"}]}"#).is_err());
}
