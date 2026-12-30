use super::*;
use serde_json::json;

fn d(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

#[test]
fn ordinals_match_python() {
    // date(1, 1, 1).toordinal() == 1; date(2026, 12, 10).toordinal() == 740_000 + ...: spot values from Python 3.9
    assert_eq!(ordinal(d("0001-01-01")), 1);
    assert_eq!(ordinal(d("1970-01-01")), 719_163);
    assert_eq!(ordinal(d("2000-03-01")), 730_180);
    assert_eq!(from_ordinal(730_180), Some(d("2000-03-01")));
}

#[test]
fn parse_values() {
    assert_eq!(
        parse_date_value(&json!("2026-03-01T23:59:59-08:00")),
        Some(d("2026-03-01"))
    );
    assert_eq!(parse_date_value(&json!("   2026-03-01")), Some(d("2026-03-01")));
    assert_eq!(parse_date_value(&json!("2026-02-30")), None);
    assert_eq!(parse_date_value(&json!("0000-01-01")), None);
    assert_eq!(parse_date_value(&json!(253_402_300_800_i64)), None, "year 10000");
    assert_eq!(
        parse_date_value(&json!(253_402_214_400_i64)),
        Some(d("9999-12-31"))
    );
    assert_eq!(parse_date_value(&json!(0)), Some(d("1970-01-01")));
    assert_eq!(parse_date_value(&json!(-1)), Some(d("1969-12-31")));
    assert_eq!(parse_date_value(&json!("1772323200")), Some(d("2026-03-01")));
    assert_eq!(parse_date_value(&json!(" 1772323200.5 ")), Some(d("2026-03-01")));
    assert_eq!(
        parse_date_value(&json!("12345678")),
        None,
        "8 digits are not an epoch"
    );
    assert_eq!(parse_date_value(&json!(true)), None);
    assert_eq!(parse_date_value(&json!(null)), None);
    // Arabic-Indic digits are not accepted by the explicit [0-9] classes
    assert_eq!(
        parse_date_value(&json!("\u{662}\u{660}\u{662}\u{666}-03-01")),
        None
    );
}

#[test]
fn iso_dates() {
    assert!(is_iso_date(&json!("9999-12-31")));
    assert!(!is_iso_date(&json!("0000-01-01")));
    assert!(!is_iso_date(&json!("2026-03-01T10:00:00Z")));
    assert!(
        !is_iso_date(&json!("2026-03-01\n")),
        "fullmatch: nothing may follow"
    );
    assert!(!is_iso_date(&json!(20_260_301)));
}

#[test]
fn anchors() {
    let a =
        doc_anchor(&json!({"edit_dates": ["2026-03-01", "2026-03-03", "2026-03-09", "2026-03-30"]})).unwrap();
    assert_eq!((a.0, a.1), (d("2026-03-06"), "edit_dates-median"));
    let a = doc_anchor(&json!({"created": "2026-01-01", "modified": "2026-01-04", "date": "2026-05-05"}))
        .unwrap();
    assert_eq!((a.0, a.1), (d("2026-01-02"), "created-modified-midpoint"));
    assert_eq!(doc_anchor(&json!({"date": "2026-05-05"})).unwrap().1, "date");
    assert_eq!(
        doc_anchor(&json!({"edit_dates": ["2026-03-01", "2026-03-04"]}))
            .unwrap()
            .1,
        "edit_dates-midpoint"
    );
    assert!(doc_anchor(&json!({})).is_none());
}

#[test]
fn year_choice() {
    let anchor = d("2026-12-10");
    assert_eq!(
        pick_year(3, Some(3), anchor, "unknown").unwrap(),
        (d("2027-03-03"), 83, false)
    );
    assert_eq!(
        pick_year(6, Some(10), anchor, "unknown").unwrap(),
        (d("2027-06-10"), 182, true)
    );
    assert_eq!(
        pick_year(3, Some(3), anchor, "past").unwrap(),
        (d("2026-03-03"), 282, false)
    );
    // Feb 29 widens the window to find a leap year
    assert_eq!(
        pick_year(2, Some(29), d("2026-12-10"), "future").unwrap().0,
        d("2028-02-29")
    );
    assert!(
        pick_year(4, Some(31), anchor, "future").is_err(),
        "no year has April 31"
    );
}

#[test]
fn proximity() {
    let anchor = d("2026-12-10");
    let c = [
        (d("2026-11-10"), d("2026-11-10")),
        (d("2026-11-11"), d("2026-11-11")),
    ];
    let best = (d("2027-06-10"), d("2027-06-10"));
    assert_eq!(
        proximity_alternative(&c, best, anchor, "future"),
        Some((d("2026-11-11"), d("2026-11-11")))
    );
    assert_eq!(
        proximity_alternative(
            &[(d("2026-12-20"), d("2026-12-20"))],
            (d("2026-12-20"), d("2026-12-20")),
            anchor,
            "future"
        ),
        None
    );
}

#[test]
fn resolve_field_without_a_raw_text_keeps_the_valid_llm_iso() {
    let meta = json!({});
    let (iso, info) = resolve_field(
        &json!("2026-03-01"),
        &Value::Null,
        &meta,
        "",
        "",
        None,
        &Value::Null,
    )
    .unwrap();
    assert_eq!((iso.as_deref(), info), (Some("2026-03-01"), Value::Null));
    let (iso, info) = resolve_field(
        &json!("2026-02-30"),
        &json!("  "),
        &meta,
        "",
        "",
        None,
        &Value::Null,
    )
    .unwrap();
    assert_eq!((iso, info), (None, Value::Null));
    // not a string: treated as no raw text
    let (iso, info) =
        resolve_field(&json!("2026-03-01"), &json!(5), &meta, "", "", None, &Value::Null).unwrap();
    assert_eq!((iso.as_deref(), info), (Some("2026-03-01"), Value::Null));
}
