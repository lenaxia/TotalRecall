//! `resolve_relative`: relative due phrases (`tomorrow`, `by EOD`, `next Friday`, `end of next week`, `in two weeks`) against an
//! explicit anchor, the day of the correspondence block the phrase was written in (D59 / D61, `tks/dates.py`).
//!
//! Pure and deterministic. A phrase that carries an absolute date (a full date, `Feb 12`, `3/4`, `Q3`, `mid March`) and anything the
//! rules do not know is `None`; so is every `OverflowError` / `ValueError` of the reference (a result outside 0001-01-01..9999-12-31).
//! Weeks are ISO weeks; a weekend day belongs to the week that just ended; a result before the anchor is unresolved, not guessed.

use crate::parse::{MONTH_NAMES, WEEKDAYS, full_dates, parse_partial, pats};
use crate::pyre::{Caps, Regex};
use crate::{Resolution, month_end, parse_date_value, shift_days, valid_date};
use chrono::{Datelike, NaiveDate};
use serde_json::Value;
use std::sync::OnceLock;
use tks_core::SortDyn;
use tks_core::{Fault, FaultKind};
use tks_textnorm::{collapse_ws, is_py_space};

/// `_REL_NUMBERS`.
fn number_word(w: &str) -> Option<i64> {
    Some(match w {
        "a" | "an" | "one" => 1,
        "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "eight" => 8,
        "nine" => 9,
        "ten" => 10,
        "eleven" => 11,
        "twelve" => 12,
        _ => return None,
    })
}

struct Rx {
    lead: Regex,
    tail: Regex,
    eod_lead: Regex,
    week_of: Regex,
    today: Regex,
    tomorrow: Regex,
    day_after: Regex,
    eow: Regex,
    week: Regex,
    weekday: Regex,
    in_n: Regex,
    eom: Regex,
    month: Regex,
}

fn rx() -> &'static Rx {
    static CELL: OnceLock<Rx> = OnceLock::new();
    CELL.get_or_init(|| {
        let c = |p: &str, i: bool| Regex::new_py(p, i).unwrap_or_else(|_| Regex::never());
        // `_Rx` of the reference: ASCII-only case folding (D40, row 29: a phrase lookup must not match `\u{131}deally Friday`)
        let a = |p: &str| Regex::new(p, true).unwrap_or_else(|_| Regex::never());
        let mut keys: Vec<&str> = WEEKDAYS.iter().map(|(k, _)| *k).collect();
        keys.sort_by_key_dyn(|k| std::cmp::Reverse(k.chars().count())); // stable: equal lengths keep insertion order
        let wd = keys.join("|");
        Rx {
            lead: a(
                r"^(?:\(|by|on|before|until|till|due|due by|no later than|latest|ideally|hopefully|probably|sometime|the|this coming)\b[\s,:-]*",
            ),
            tail: a(
                r"[\s,.;:)!]*(?:(?:\b(?:at|around|about|by)\s+)?\b[0-9]{1,2}(?::[0-9]{2})?\s*(?:am|pm)\b|\b(?:eod|cob|morning|afternoon|evening|noon|midday|night|latest|at the latest)\b)$",
            ),
            eod_lead: c(
                r"^(?:eod|cob|end of (?:the )?(?:work )?day|end of business|close of business|close of play|early|late|first thing|bright and early)\s+(?P<rest>\S.*)$",
                false,
            ),
            week_of: a(r"^(?:the )?week (?:of|starting|beginning|commencing|of the)\s+(?P<d>\S.*)$"),
            today: c(
                r"^(?:today|tonight|later today|later tonight|end of today|eod|cob|end of (?:the )?(?:work )?day|end of business|close of business|close of play|this (?:evening|afternoon|morning))$",
                false,
            ),
            tomorrow: c(r"^(?:tomorrow|tmrw|tmw|2morrow)$", false),
            day_after: c(r"^(?:the )?day after tomorrow$", false),
            eow: c(
                r"^(?:eow|(?:the )?end of (?:the )?(?:(?P<w>this|next|the coming|coming|current) )?(?:work )?week|(?:the )?(?:(?P<w2>this|next) )?week'?s end)$",
                false,
            ),
            week: c(r"^(?:(?P<w>this|next|the coming|coming|the following|following) week)$", false),
            weekday: c(
                &format!(
                    r"^(?:(?P<m>this|next|coming|upcoming|following|the coming|the next) )?(?P<d>{wd})\.?$"
                ),
                false,
            ),
            in_n: c(
                r"^in (?P<n>[0-9]{1,3}|a|an|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve) (?P<u>day|days|week|weeks)$",
                false,
            ),
            eom: c(
                r"^(?:eom|(?:the )?end of (?:the )?(?:(?P<w>this|next|the coming|coming) )?month)$",
                false,
            ),
            month: c(r"^(?:(?P<w>this|next|the coming|coming|the following|following) month)$", false),
        }
    })
}

/// `s.strip()` of Python.
fn strip(s: &str) -> &str {
    s.trim_matches(is_py_space)
}

/// `rx.sub("", s, count=1)`: remove the first (leftmost) match.
fn sub_first(rx: &Regex, s: &str) -> String {
    let t: Vec<char> = s.chars().collect();
    match rx.search(&t) {
        Some(m) => t[..m.start()].iter().chain(t[m.end()..].iter()).collect(),
        None => s.to_string(),
    }
}

/// `_rel_phrases`: the phrase as written (lower case, `by` / `on` / `the` removed), then without a time-of-day lead in front of a day
/// word (`EOD today`, `COB Friday`, `early tomorrow morning`: up to two), then without a trailing time of day (`EOD`, `at 5pm`,
/// `morning`: up to three).
fn rel_phrases(raw: &str) -> Vec<String> {
    let r = rx();
    let mut s = strip(&collapse_ws(raw).to_lowercase()).to_string();
    for _ in 0..3 {
        let t = strip(&sub_first(&r.lead, &s)).to_string();
        if t == s {
            break;
        }
        s = t;
    }
    let mut out = vec![
        s.trim_end_matches([' ', '.', ',', ';', ':', ')', '!'])
            .to_string(),
    ];
    for _ in 0..2 {
        let last: Vec<char> = out.last().map(|x| x.chars().collect()).unwrap_or_default();
        let Some(m) = r.eod_lead.search(&last) else {
            break;
        };
        let rest = r.eod_lead.named(&last, &m, "rest").unwrap_or_default();
        out.push(strip(&rest).to_string());
    }
    for _ in 0..3 {
        let last = out.last().cloned().unwrap_or_default();
        let t = strip(&sub_first(&r.tail, &last)).to_string();
        if t == last {
            break;
        }
        out.push(t);
    }
    out.into_iter().filter(|x| !x.is_empty()).collect()
}

fn rel_res(
    d: NaiveDate,
    rule: &str,
    anchor: NaiveDate,
    conf: &str,
    end: Option<NaiveDate>,
    period: Option<&str>,
) -> Resolution {
    Resolution {
        iso: d.to_string(),
        confidence: conf.to_string(),
        basis: format!("relative:{rule};anchor={anchor}"),
        direction: "future".into(),
        direction_source: "none".into(),
        end: end.map(|e| e.to_string()),
        period: period.map(str::to_string),
    }
}

/// An `OverflowError` / `ValueError` of the reference (a date outside the calendar): the whole result is `None`.
struct Out;

fn shift(d: NaiveDate, n: i64) -> Result<NaiveDate, Out> {
    shift_days(d, n).map_err(|_| Out)
}

/// Resolve a RELATIVE due phrase against `anchor` (the day the phrase was written: `YYYY-MM-DD` or a manifest date value) -> the
/// resolution or `None`. See the module doc for the rules; the `relative:<rule>` part of `Resolution.basis` is one of `today`,
/// `tomorrow`, `day_after_tomorrow`, `weekday`, `this_weekday`, `next_weekday`, `end_of_week`, `week`, `in_n`, `end_of_month`, `month` (and `week_of` from [`resolve_week_of`]).
/// A fault other than the reference's `ValueError` (an exotic case-folded spelling in the date parsers) is returned as it is.
pub fn resolve_relative(raw: &Value, anchor: &Value) -> Result<Option<Resolution>, Fault> {
    match parse_date_value(anchor) {
        Some(a) => resolve_relative_on(raw, a),
        None => Ok(None),
    }
}

/// [`resolve_relative`] with the anchor already a date.
pub fn resolve_relative_on(raw: &Value, a: NaiveDate) -> Result<Option<Resolution>, Fault> {
    let Some(raw) = raw.as_str() else {
        return Ok(None);
    };
    if strip(raw).is_empty() || raw.chars().count() > 120 {
        return Ok(None);
    }
    let absolute = || -> Result<bool, Fault> {
        if !full_dates(raw, None)?.is_empty() || parse_partial(raw, None)?.is_some() {
            return Ok(true);
        }
        let t: Vec<char> = raw.chars().collect();
        Ok(pats().num_any.search(&t).is_some())
    };
    match absolute() {
        Ok(true) => return Ok(None),
        Ok(false) => {}
        Err(f) if f.kind == FaultKind::InvalidValue => return Ok(None),
        Err(f) => return Err(f),
    }
    let phrases = rel_phrases(raw);
    let monday = a - chrono::Duration::days(i64::from(a.weekday().num_days_from_monday()));
    for s in &phrases {
        match match_relative(s, a, monday) {
            Ok(Some(r)) => return Ok(Some(r)),
            Ok(None) => {}
            Err(Out) => return Ok(None),
        }
    }
    Ok(None)
}

fn group(rx: &Regex, t: &[char], m: &Caps, name: &str) -> Option<String> {
    rx.named(t, m, name)
}

#[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one branch per rule, in the order of the reference; names as in the reference
fn match_relative(s: &str, a: NaiveDate, monday: NaiveDate) -> Result<Option<Resolution>, Out> {
    let r = rx();
    let t: Vec<char> = s.chars().collect();
    let weekday = i64::from(a.weekday().num_days_from_monday());
    if r.today.search(&t).is_some() {
        return Ok(Some(rel_res(a, "today", a, "high", None, None)));
    }
    if r.tomorrow.search(&t).is_some() {
        return Ok(Some(rel_res(shift(a, 1)?, "tomorrow", a, "high", None, None)));
    }
    if r.day_after.search(&t).is_some() {
        return Ok(Some(rel_res(
            shift(a, 2)?,
            "day_after_tomorrow",
            a,
            "high",
            None,
            None,
        )));
    }
    if let Some(m) = r.eow.search(&t) {
        let which = group(&r.eow, &t, &m, "w")
            .or_else(|| group(&r.eow, &t, &m, "w2"))
            .unwrap_or_else(|| "this".into());
        let next = matches!(which.as_str(), "next" | "the coming" | "coming");
        let fri = shift(monday, if next { 7 } else { 0 } + 4)?;
        return Ok((fri >= a).then(|| rel_res(fri, "end_of_week", a, "medium", None, None)));
    }
    if let Some(m) = r.week.search(&t) {
        let this = group(&r.week, &t, &m, "w").as_deref() == Some("this");
        let wk = shift(monday, if this { 0 } else { 7 })?;
        let end = shift(wk, 6)?;
        return Ok(Some(rel_res(wk, "week", a, "medium", Some(end), Some("week"))));
    }
    if let Some(m) = r.in_n.search(&t) {
        let n_txt = group(&r.in_n, &t, &m, "n").unwrap_or_default();
        let n = if !n_txt.is_empty() && n_txt.chars().all(|c| c.is_ascii_digit()) {
            n_txt.parse::<i64>().unwrap_or(0)
        } else {
            number_word(&n_txt).unwrap_or(0)
        };
        let weeks = group(&r.in_n, &t, &m, "u").is_some_and(|u| u.starts_with("week"));
        return Ok(Some(rel_res(
            shift(a, n * if weeks { 7 } else { 1 })?,
            "in_n",
            a,
            "high",
            None,
            None,
        )));
    }
    if let Some(m) = r.weekday.search(&t) {
        let key = group(&r.weekday, &t, &m, "d").unwrap_or_default();
        let wd = WEEKDAYS.iter().find(|(k, _)| *k == key).map_or(0, |(_, v)| *v);
        return match group(&r.weekday, &t, &m, "m").as_deref() {
            Some("this") => {
                let d = shift(a, (wd - weekday).rem_euclid(7))?;
                Ok(Some(rel_res(d, "this_weekday", a, "high", None, None)))
            }
            Some("next" | "the next" | "following") => {
                let d = shift(monday, 7 + wd)?;
                Ok(Some(rel_res(d, "next_weekday", a, "medium", None, None)))
            }
            _ => {
                let d = shift(a, (wd - weekday - 1).rem_euclid(7) + 1)?;
                Ok(Some(rel_res(d, "weekday", a, "high", None, None)))
            }
        };
    }
    if let Some(m) = r.eom.search(&t) {
        let which = group(&r.eom, &t, &m, "w").unwrap_or_else(|| "this".into());
        let (mut y, mut mo) = (i64::from(a.year()), i64::from(a.month()));
        if matches!(which.as_str(), "next" | "the coming" | "coming") {
            (y, mo) = if mo == 12 { (y + 1, 1) } else { (y, mo + 1) };
        }
        let last = month_end(y, mo).map_err(|_| Out)?;
        return Ok((last >= a).then(|| rel_res(last, "end_of_month", a, "medium", None, None)));
    }
    if let Some(m) = r.month.search(&t) {
        let this = group(&r.month, &t, &m, "w").as_deref() == Some("this");
        let (mut y, mut mo) = (i64::from(a.year()), i64::from(a.month()));
        if !this {
            (y, mo) = if mo == 12 { (y + 1, 1) } else { (y, mo + 1) };
        }
        let first = valid_date(y, mo, 1).ok_or(Out)?;
        let last = month_end(y, mo).map_err(|_| Out)?;
        let name = MONTH_NAMES[usize::try_from(mo - 1).unwrap_or(0)];
        return Ok(Some(rel_res(first, "month", a, "medium", Some(last), Some(name))));
    }
    Ok(None)
}

/// `resolve_week_of`: `week of 2/23`, `week of March 2nd`, `week starting 2026-03-02`: the MONDAY of the ISO week of the named day (a
/// weekend day belongs to the week that just ended) -> a resolution (rule `week_of`, a day, confidence `medium`) or `None`. The named
/// day is resolved like any year-less date ([`crate::resolve`], direction `future`) against `anchor` (the day the phrase was written);
/// a phrase whose date is a period (`week of March`), cannot be resolved, or is not of this shape is `None`. Never fails on its input
/// (the reference's `ValueError` / `OverflowError` are `None`); a fault other than that is returned as it is.
#[allow(clippy::many_single_char_names)] // names as in the reference
pub fn resolve_week_of(raw: &Value, anchor: &Value) -> Result<Option<Resolution>, Fault> {
    let Some(a) = parse_date_value(anchor) else {
        return Ok(None);
    };
    let Some(raw) = raw.as_str().filter(|r| r.chars().count() <= 120) else {
        return Ok(None);
    };
    let flat = collapse_ws(raw);
    let t: Vec<char> = strip(&flat)
        .trim_end_matches([' ', '.', ',', ';', ':', ')', '!'])
        .chars()
        .collect();
    let r = rx();
    let Some(m) = r.week_of.search(&t) else {
        return Ok(None);
    };
    let d_text = r.week_of.named(&t, &m, "d").unwrap_or_default();
    let d_text = strip(&d_text);
    let meta = serde_json::json!({"date": a.to_string(), "file": "week_of"});
    let res = match crate::resolve(d_text, &meta, "", d_text, Some("future")) {
        Ok(res) => res,
        Err(f) if f.kind == FaultKind::InvalidValue => return Ok(None),
        Err(f) => return Err(f),
    };
    let Some(res) = res.filter(|x| x.end.is_none()) else {
        return Ok(None);
    };
    let Some(d) = parse_date_value(&Value::String(res.iso)) else {
        return Ok(None);
    };
    let back = i64::from(d.weekday().num_days_from_monday());
    let Ok(monday) = shift_days(d, -back) else {
        return Ok(None);
    };
    Ok(Some(rel_res(monday, "week_of", a, "medium", None, None)))
}
