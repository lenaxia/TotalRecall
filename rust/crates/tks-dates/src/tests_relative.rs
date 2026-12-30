//! `resolve_relative`, `resolve_field(anchor=)` and the engine features the owner2 patterns need (named groups, scoped flags,
//! `\uXXXX` escapes, plain Python `re.I` folding). Expected values were produced by the reference (Python 3.9).

use crate::pyre::Regex;
use crate::{resolve_field, resolve_relative, resolve_week_of};
use serde_json::{Value, json};

/// `(iso, confidence, basis, end, period)`
type Row = (String, String, String, Option<String>, Option<String>);

fn rel(raw: &str, anchor: &str) -> Option<Row> {
    resolve_relative(&json!(raw), &json!(anchor))
        .unwrap()
        .map(|r| (r.iso, r.confidence, r.basis, r.end, r.period))
}

fn row(iso: &str, conf: &str, basis: &str) -> Row {
    (iso.into(), conf.into(), basis.into(), None, None)
}

#[test]
fn weekdays_and_times_of_day() {
    assert_eq!(
        rel("next Friday", "2026-04-10"),
        Some(row(
            "2026-04-17",
            "medium",
            "relative:next_weekday;anchor=2026-04-10"
        ))
    );
    assert_eq!(
        rel("Friday", "2026-04-10"),
        Some(row("2026-04-17", "high", "relative:weekday;anchor=2026-04-10"))
    );
    assert_eq!(
        rel("this Friday", "2026-04-10"),
        Some(row(
            "2026-04-10",
            "high",
            "relative:this_weekday;anchor=2026-04-10"
        ))
    );
    assert_eq!(
        rel("by EOD", "2026-04-10"),
        Some(row("2026-04-10", "high", "relative:today;anchor=2026-04-10"))
    );
    assert_eq!(
        rel("tomorrow at 5pm", "2026-04-10"),
        Some(row("2026-04-11", "high", "relative:tomorrow;anchor=2026-04-10"))
    );
}

#[test]
fn periods_and_calendar_ends() {
    assert_eq!(
        rel("in two weeks", "2026-12-20"),
        Some(row("2027-01-03", "high", "relative:in_n;anchor=2026-12-20"))
    );
    let next_month = rel("next month", "2026-12-31").unwrap();
    assert_eq!(
        (
            next_month.0.as_str(),
            next_month.3.as_deref(),
            next_month.4.as_deref()
        ),
        ("2027-01-01", Some("2027-01-31"), Some("january"))
    );
    // a weekend day belongs to the week that ended: the Friday of "this week" is before the anchor, so it is unresolved
    assert_eq!(rel("end of this week", "2026-04-11"), None);
    assert!(rel("end of this week", "2026-04-10").is_some());
}

#[test]
fn absolute_dates_junk_and_bad_anchors_are_none() {
    for raw in ["Feb 12", "3/4", "Q3", "mid March", "2026-05-01", "soon", ""] {
        assert_eq!(rel(raw, "2026-04-10"), None, "{raw}");
    }
    assert_eq!(rel("tomorrow", "2026-02-30"), None);
    assert_eq!(rel("tomorrow", "9999-12-31"), None, "the calendar ends");
    assert_eq!(resolve_relative(&json!(5), &json!("2026-04-10")).unwrap(), None);
    assert_eq!(resolve_relative(&json!("tomorrow"), &Value::Null).unwrap(), None);
}

#[test]
fn resolve_field_uses_the_anchor_only_for_relative_phrases() {
    let meta = json!({"date": "2026-04-10", "file": "x"});
    let (iso, info) = resolve_field(
        &json!("2026-04-11"),
        &json!("tomorrow"),
        &meta,
        "",
        "",
        None,
        &json!("2026-04-13"),
    )
    .unwrap();
    assert_eq!(iso.as_deref(), Some("2026-04-14"));
    assert_eq!(info["basis"], "relative_to_block");
    assert_eq!(
        (
            info["relative_rule"].as_str(),
            info["anchor"].as_str(),
            info["llm_iso"].as_str()
        ),
        (Some("tomorrow"), Some("2026-04-13"), Some("2026-04-11"))
    );
    // without an anchor the extractor's day is kept
    let (iso, info) = resolve_field(
        &json!("2026-04-11"),
        &json!("tomorrow"),
        &meta,
        "",
        "",
        None,
        &Value::Null,
    )
    .unwrap();
    assert_eq!((iso.as_deref(), info), (Some("2026-04-11"), Value::Null));
    // an absolute date is never read relatively
    let (_, info) = resolve_field(
        &Value::Null,
        &json!("Mar 3"),
        &meta,
        "",
        "",
        None,
        &json!("2026-04-13"),
    )
    .unwrap();
    assert_ne!(info["basis"], "relative_to_block");
    // a span carries end, period and precision
    let (iso, info) = resolve_field(
        &Value::Null,
        &json!("next week"),
        &meta,
        "",
        "",
        None,
        &json!("2026-04-13"),
    )
    .unwrap();
    assert_eq!(
        (iso.as_deref(), info["end"].as_str(), info["precision"].as_str()),
        (Some("2026-04-20"), Some("2026-04-26"), Some("period"))
    );
}

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

#[test]
fn engine_named_groups_scoped_flags_and_escapes() {
    let rx = Regex::new_py(r"^(?P<a>[a-z]+)\s*(?i:(?P<b>x))(?-i:y)\u2019$", false).unwrap();
    let t = chars("ab X\u{2019}").into_iter().collect::<Vec<_>>();
    // `(?-i:y)` is case sensitive and the pattern has no `y` in the text: no match
    assert!(rx.search(&t).is_none());
    let t = chars("ab Xy\u{2019}");
    let m = rx.search(&t).unwrap();
    assert_eq!(
        (rx.named(&t, &m, "a").as_deref(), rx.named(&t, &m, "b").as_deref()),
        (Some("ab"), Some("X"))
    );
    let esc = Regex::new(r"[\u2014\u2013\n]x\t", false).unwrap();
    assert!(esc.search(&chars("\u{2014}x\t")).is_some() && esc.search(&chars("\nx\t")).is_some());
    assert!(Regex::new(r"\q", false).is_err() && Regex::new(r"(?P<a>x)(?P<a>y)", false).is_err());
}

#[test]
fn plain_python_folding_versus_the_date_module_guard() {
    // `re.compile("assigned", re.I)` matches U+017F (long s) and the Kelvin sign; the date module's `_Rx` guard (D40) does not
    let long_s = chars("a\u{17f}signed");
    assert!(Regex::new_py("assigned", true).unwrap().search(&long_s).is_some());
    assert!(Regex::new("assigned", true).unwrap().search(&long_s).is_none());
    assert!(
        Regex::new_py("unknown", true)
            .unwrap()
            .search(&chars("un\u{212a}nown"))
            .is_some()
    );
    assert!(
        Regex::new_py("[a-z]+", true)
            .unwrap()
            .fullmatch(&chars("\u{17f}\u{131}"))
            .is_some()
    );
}

// ------------------------------------------------------------------------------------------------ due3 (D67)

#[test]
fn time_of_day_leads_are_dropped_in_front_of_a_day_word() {
    let day = |iso: &str, rule: &str| Some(row(iso, "high", &format!("relative:{rule};anchor=2026-06-03")));
    assert_eq!(rel("EOD today", "2026-06-03"), day("2026-06-03", "today"));
    assert_eq!(rel("COB Friday", "2026-06-03"), day("2026-06-05", "weekday"));
    assert_eq!(
        rel("early tomorrow morning", "2026-06-03"),
        day("2026-06-04", "tomorrow")
    );
    assert_eq!(
        rel("first thing tomorrow", "2026-06-03"),
        day("2026-06-04", "tomorrow")
    );
    assert_eq!(
        rel("bright and early Monday", "2026-06-03"),
        day("2026-06-08", "weekday")
    );
    assert_eq!(rel("close of play", "2026-06-03"), day("2026-06-03", "today"));
    assert_eq!(rel("later today", "2026-06-03"), day("2026-06-03", "today"));
    assert_eq!(
        rel("end of the current week", "2026-06-03"),
        Some(row(
            "2026-06-05",
            "medium",
            "relative:end_of_week;anchor=2026-06-03"
        ))
    );
}

#[test]
fn a_lone_lead_word_is_not_a_day() {
    assert_eq!(rel("early", "2026-06-03"), None);
    assert_eq!(rel("late", "2026-06-03"), None);
    assert_eq!(rel("EOD sometime", "2026-06-03"), None);
}

fn week_of(raw: &str, anchor: &str) -> Option<Row> {
    resolve_week_of(&json!(raw), &json!(anchor))
        .unwrap()
        .map(|r| (r.iso, r.confidence, r.basis, r.end, r.period))
}

#[test]
fn week_of_is_the_monday_of_the_named_day() {
    let mon = |iso: &str| Some(row(iso, "medium", "relative:week_of;anchor=2026-06-03"));
    assert_eq!(week_of("week of 2/23", "2026-06-03"), mon("2027-02-22"));
    assert_eq!(week_of("week of March 2nd", "2026-06-03"), mon("2027-03-01"));
    assert_eq!(
        week_of("week starting 2026-06-14", "2026-06-03"),
        mon("2026-06-08")
    ); // a Sunday belongs to the week that ended
    assert_eq!(week_of("the week of June 14.", "2026-06-03"), mon("2026-06-08"));
    assert_eq!(week_of("WEEK  OF   June 14", "2026-06-03"), mon("2026-06-08"));
}

#[test]
fn week_of_refuses_what_it_cannot_resolve() {
    for raw in [
        "week of 2/30",
        "week of March",
        "week of the 23rd",
        "week of",
        "next week",
        "",
    ] {
        assert_eq!(week_of(raw, "2026-06-03"), None, "{raw}");
    }
    assert_eq!(week_of("week of June 14", "not a date"), None);
    assert!(
        resolve_week_of(&json!(5), &json!("2026-06-03"))
            .unwrap()
            .is_none()
    );
    // the Monday of the first week of the calendar does not exist before 0001-01-01: the reference's OverflowError is `None`
    assert_eq!(
        week_of("week of 0001-01-03", "2026-06-03"),
        Some(row("0001-01-01", "medium", "relative:week_of;anchor=2026-06-03"))
    );
}
