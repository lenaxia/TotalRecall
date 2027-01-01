//! Reading dates out of text: the regex table of `tks/dates.py`, `full_dates`, `order_hint`, `parse_partial`, `explicit_year`.
//!
//! All patterns are the reference's pattern strings (Python syntax) compiled by [`crate::pyre`]. Offsets are code points.

use crate::pyre::{Caps, Regex};
use crate::valid_date;
use chrono::{Datelike, NaiveDate};
use serde_json::Value;
use std::sync::OnceLock;
use tks_core::Fault;
use tks_core::SortDyn;
use tks_textnorm::collapse_ws;

/// `_MONTH_NAMES`.
pub const MONTH_NAMES: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// A month name or a prefix of one of three letters or more (`dec`, `sept`, `janu`): the date-word test of recall (RC-11) and the MCP
/// text (RC-22).
#[must_use]
pub fn is_month_prefix(w: &str) -> bool {
    w.len() >= 3 && MONTH_NAMES.iter().any(|m| m.starts_with(w))
}

/// A weekday name or a prefix of one of three letters or more (`wed`, `thurs`).
#[must_use]
pub fn is_weekday_prefix(w: &str) -> bool {
    const NAMES: [&str; 7] = [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ];
    w.len() >= 3 && NAMES.iter().any(|d| d.starts_with(w))
}

/// The `MONTHS` dict in insertion order: each full name followed by its 3-letter abbreviation (unless it is the name), then `sept`.
fn months_in_order() -> Vec<(String, i64)> {
    let mut out: Vec<(String, i64)> = Vec::new();
    for (i, name) in MONTH_NAMES.iter().enumerate() {
        let n = i64::try_from(i + 1).unwrap_or(0);
        out.push(((*name).to_string(), n));
        let short: String = name.chars().take(3).collect();
        if !out.iter().any(|(k, _)| *k == short) {
            out.push((short, n));
        }
    }
    out.push(("sept".to_string(), 9));
    out
}

/// `_month`: `MONTHS.get(name.lower(), 0)`; 0 (no such month) is read as unresolved by every caller.
pub fn month_of(name: &str) -> i64 {
    months_in_order()
        .into_iter()
        .find(|(k, _)| k == name)
        .map_or(0, |(_, n)| n)
}

/// `"|".join(sorted(keys, key=len, reverse=True))`: stable, so equal lengths keep insertion order.
fn alternation(keys: &[String]) -> String {
    let mut v: Vec<&String> = keys.iter().collect();
    v.sort_by_key_dyn(|k| std::cmp::Reverse(k.chars().count()));
    v.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("|")
}

const ORD: &str = "(?:st|nd|rd|th)?";
const PREFIX_WORDS: &str =
    r"(?:in|by|during|early|mid|late|end\s+of|the\s+end\s+of|before|until|of|the|around|about)";

/// `_WEEKDAYS` in insertion order.
pub const WEEKDAYS: [(&str, i64); 17] = [
    ("mon", 0),
    ("monday", 0),
    ("tue", 1),
    ("tues", 1),
    ("tuesday", 1),
    ("wed", 2),
    ("wednesday", 2),
    ("thu", 3),
    ("thur", 3),
    ("thurs", 3),
    ("thursday", 3),
    ("fri", 4),
    ("friday", 4),
    ("sat", 5),
    ("saturday", 5),
    ("sun", 6),
    ("sunday", 6),
];

/// Every compiled pattern of the date module.
#[derive(Debug)]
pub struct Pats {
    pub iso: Regex,
    pub ymd_slash: Regex,
    pub mdy_name: Regex,
    pub dmy_name: Regex,
    pub num_full: Regex,
    pub num_any: Regex,
    pub period_month: Regex,
    pub period_q: Regex,
    pub year_q: Regex,
    pub mon_day: Regex,
    pub day_mon: Regex,
    pub mon_year: Regex,
    pub month_only: Regex,
    pub year_only: Regex,
    pub weekday: Regex,
    pub meta_line: Regex,
    pub qprefix: Regex,
    pub hdr_from: Regex,
    pub hdr_date: Regex,
    pub hdr_field: Regex,
    pub wrote: Regex,
    pub on_line: Regex,
    pub source_line: Regex,
    pub yearless_mon: Regex,
    pub yearless_num: Regex,
}

/// The source text of every pattern: `(name, pattern, ignore case)`. A unit test compiles each of them.
#[must_use]
pub fn pattern_table() -> Vec<(&'static str, String, bool)> {
    let mon_keys: Vec<String> = months_in_order().into_iter().map(|(k, _)| k).collect();
    let mon = alternation(&mon_keys);
    let wd_keys: Vec<String> = WEEKDAYS.iter().map(|(k, _)| (*k).to_string()).collect();
    let wd = alternation(&wd_keys);
    vec![
        (
            "iso",
            r"(?<![0-9-])([0-9]{4})-([0-9]{2})-([0-9]{2})(?![0-9])".into(),
            false,
        ),
        (
            "ymd_slash",
            r"(?<![0-9/])([0-9]{4})/([0-9]{1,2})/([0-9]{1,2})(?![0-9/])".into(),
            false,
        ),
        (
            "mdy_name",
            format!(r"\b({mon})\.?\s+([0-9]{{1,2}}){ORD},?\s+([0-9]{{4}})\b"),
            true,
        ),
        (
            "dmy_name",
            format!(r"\b([0-9]{{1,2}}){ORD}\s+(?:of\s+)?({mon})\.?,?\s+([0-9]{{4}})\b"),
            true,
        ),
        (
            "num_full",
            r"(?<![0-9/.])([0-9]{1,2})/([0-9]{1,2})/([0-9]{4})(?![0-9/])".into(),
            false,
        ),
        (
            "num_any",
            r"(?<![0-9/.])([0-9]{1,2})/([0-9]{1,2})(?:/([0-9]{4}|[0-9]{2}))?(?![0-9/])".into(),
            false,
        ),
        (
            "period_month",
            format!(
                r"\b(early|mid|late|end|beginning|start)(?:\s+of|[\s-]+)?\s*(?:the\s+)?(?:month\s+of\s+)?({mon})\b\.?(?!\s+[0-9]{{1,2}}{ORD}\b)(?:,?\s+([0-9]{{4}}))?"
            ),
            true,
        ),
        (
            "period_q",
            r"(?<![A-Za-z0-9])([QH])\s?([1-4])(?![A-Za-z0-9])(?:[\s,'-]*([0-9]{4}))?".into(),
            true,
        ),
        (
            "year_q",
            r"(?<![0-9-])([0-9]{4})\s+([QH])\s?([1-4])(?![A-Za-z0-9])".into(),
            true,
        ),
        (
            "mon_day",
            format!(r"\b({mon})\.?\s+(?<![0-9])([0-9]{{1,2}})(?![0-9]){ORD}\b"),
            true,
        ),
        (
            "day_mon",
            format!(r"(?<![0-9])([0-9]{{1,2}}){ORD}\s+(?:of\s+)?({mon})\b\.?"),
            true,
        ),
        ("mon_year", format!(r"\b({mon})\.?,?\s+([0-9]{{4}})\b"), true),
        (
            "month_only",
            format!(r"\s*(?:{PREFIX_WORDS}\s+)*({mon})\.?\s*"),
            true,
        ),
        (
            "year_only",
            format!(r"\s*(?:{PREFIX_WORDS}\s+)*((?:19|20)[0-9]{{2}})\s*"),
            true,
        ),
        ("weekday", format!(r"(?<![A-Za-z])({wd})(?![A-Za-z])\.?"), true),
        ("meta_line", r"^[A-Za-z][A-Za-z0-9 _-]{0,40}:(\s|$)".into(), false),
        ("qprefix", r"^\s*>".into(), false),
        ("hdr_from", r"^\s*(?:>+\s*)*from\s*:".into(), true),
        ("hdr_date", r"^\s*(?:>+\s*)*(?:sent|date)\s*:".into(), true),
        (
            "hdr_field",
            r"^\s*(?:>+\s*)*(?:from|sent|date|to|cc|bcc|subject|importance|reply-to)\s*:".into(),
            true,
        ),
        ("wrote", r"\bwrote\s*:".into(), true),
        ("on_line", r"^\s*(?:>+\s*)*on\s+\S".into(), true),
        ("source_line", r"^source\s*:\s*(\S[^\n]*)$".into(), true),
        (
            "yearless_mon",
            format!(r"(?<![\w])(?:{mon})\.?\s+[0-9]{{1,2}}(?:st|nd|rd|th)?(?![0-9/])(?!,?\s*[0-9]{{4}})"),
            true,
        ),
        (
            "yearless_num",
            r"(?<![\w/.-])[0-9]{1,2}/[0-9]{1,2}(?![0-9/])".into(),
            true,
        ),
    ]
}

/// The compiled patterns (built once).
#[must_use]
pub fn pats() -> &'static Pats {
    static CELL: OnceLock<Pats> = OnceLock::new();
    CELL.get_or_init(|| {
        let table = pattern_table();
        let get = |name: &str| -> Regex {
            table
                .iter()
                .find(|(n, _, _)| *n == name)
                .and_then(|(_, p, i)| Regex::new(p, *i).ok())
                .unwrap_or_else(Regex::never)
        };
        Pats {
            iso: get("iso"),
            ymd_slash: get("ymd_slash"),
            mdy_name: get("mdy_name"),
            dmy_name: get("dmy_name"),
            num_full: get("num_full"),
            num_any: get("num_any"),
            period_month: get("period_month"),
            period_q: get("period_q"),
            year_q: get("year_q"),
            mon_day: get("mon_day"),
            day_mon: get("day_mon"),
            mon_year: get("mon_year"),
            month_only: get("month_only"),
            year_only: get("year_only"),
            weekday: get("weekday"),
            meta_line: get("meta_line"),
            qprefix: get("qprefix"),
            hdr_from: get("hdr_from"),
            hdr_date: get("hdr_date"),
            hdr_field: get("hdr_field"),
            wrote: get("wrote"),
            on_line: get("on_line"),
            source_line: get("source_line"),
            yearless_mon: get("yearless_mon"),
            yearless_num: get("yearless_num"),
        }
    })
}

/// `int(m[g])` of an all-ASCII-digit group (the patterns guarantee 1 to 4 digits).
pub(crate) fn num(t: &[char], m: &Caps, g: usize) -> i64 {
    m.text(t, g).and_then(|s| s.parse().ok()).unwrap_or(0)
}

/// FR-4: the 4 digits of group `g` read as a year. They are not one when a clock word follows them (`1030 AM`, `0930 a.m.`,
/// `2030 hrs`, `1415 PT`): a time written without its colon. (A number outside 1970..=2100 with no clock word stays a year here, as in
/// the reference: `Dec 31, 9999`; `full_dates` keeps its own range.)
pub(crate) fn year_ok(t: &[char], m: &Caps, g: usize) -> bool {
    let Some((_, e)) = m.span(g) else { return true };
    let rest: String = t[e.min(t.len())..]
        .iter()
        .take(12)
        .collect::<String>()
        .to_lowercase();
    let rest = rest.trim_start();
    let word: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphabetic() || *c == '.' || *c == '\'')
        .collect();
    let word = word.trim_end_matches('.');
    !CLOCK_WORDS.contains(&word)
}

/// The words after a colon-less clock time (FR-4).
const CLOCK_WORDS: [&str; 22] = [
    "am", "pm", "a.m", "p.m", "h", "hr", "hrs", "hours", "o'clock", "pt", "pst", "pdt", "et", "est", "edt",
    "ct", "cst", "cdt", "mt", "utc", "gmt", "z",
];

// ------------------------------------------------------------------------------------------------ order hint

/// `'MDY'` / `'DMY'` from the manifest `date_order`, else from unambiguous slash dates in the texts; `'CONFLICT'` when the texts use both.
///
/// Only a string `date_order` counts, `MDY` / `DMY` in any case and without trimming; a non-string or unknown order, and a `meta`
/// that is not a mapping, is no order and the text decides (D39, the reference's `_order_hint`).
/// `(mdy, dmy)`: how many slash dates of `text` can only be month-first / day-first.
fn slash_counts(text: &str) -> (usize, usize) {
    let (mut mdy, mut dmy) = (0, 0);
    let t: Vec<char> = text.chars().collect();
    for m in pats().num_any.find_all(&t) {
        let (a, b) = (num(&t, &m, 1), num(&t, &m, 2));
        if a > 12 && b <= 12 {
            dmy += 1;
        } else if b > 12 && a <= 12 {
            mdy += 1;
        }
    }
    (mdy, dmy)
}

type SlashMemo = Vec<(String, (usize, usize))>;

thread_local! {
    /// The last few long texts and their counts: the extraction of one document resolves dozens of dates against the same text,
    /// and the scan of a whole document with the pattern engine is the dearest part of `resolve_field`. A pure function of the
    /// text, so the memo cannot change a result.
    static SLASH_MEMO: std::cell::RefCell<SlashMemo> = const { std::cell::RefCell::new(Vec::new()) };
}

fn slash_counts_memo(text: &str) -> (usize, usize) {
    if text.len() < 2048 {
        return slash_counts(text);
    }
    SLASH_MEMO.with(|m| {
        let mut m = m.borrow_mut();
        if let Some((_, c)) = m.iter().find(|(k, _)| k == text) {
            return *c;
        }
        let c = slash_counts(text);
        if m.len() >= 4 {
            m.remove(0);
        }
        m.push((text.to_string(), c));
        c
    })
}

pub fn order_hint(meta: &Value, texts: &[&str]) -> Result<Option<&'static str>, Fault> {
    let declared = match meta.get("date_order") {
        Some(Value::String(s)) => s.to_uppercase(),
        _ => String::new(),
    };
    match declared.as_str() {
        "MDY" => return Ok(Some("MDY")),
        "DMY" => return Ok(Some("DMY")),
        _ => {}
    }
    let (mut mdy, mut dmy) = (0, 0);
    for text in texts {
        let (m, d) = slash_counts_memo(text);
        mdy += m;
        dmy += d;
    }
    Ok(match (mdy > 0, dmy > 0) {
        (true, false) => Some("MDY"),
        (false, true) => Some("DMY"),
        (true, true) => Some("CONFLICT"),
        (false, false) => None,
    })
}

// ------------------------------------------------------------------------------------------------ full dates

/// A full (year-bearing) date found in text: `(start, end, date)` with code point offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FullDate {
    pub start: usize,
    pub end: usize,
    pub date: NaiveDate,
}

/// All full dates in `t`, sorted, years 1970..=2100 only.
#[allow(clippy::many_single_char_names)] // regex groups and date parts, named as in the reference
pub fn full_dates_chars(t: &[char], order: Option<&str>) -> Result<Vec<FullDate>, Fault> {
    let p = pats();
    let mut out: Vec<FullDate> = Vec::new();
    let mut push = |m: &Caps, d: Option<NaiveDate>| {
        if let Some(date) = d {
            out.push(FullDate {
                start: m.start(),
                end: m.end(),
                date,
            });
        }
    };
    for m in p.iso.find_all(t) {
        push(&m, valid_date(num(t, &m, 1), num(t, &m, 2), num(t, &m, 3)));
    }
    for m in p.ymd_slash.find_all(t) {
        push(&m, valid_date(num(t, &m, 1), num(t, &m, 2), num(t, &m, 3)));
    }
    for m in p.mdy_name.find_all(t).into_iter().filter(|m| year_ok(t, m, 3)) {
        let mo = month_of(&m.text(t, 1).unwrap_or_default().to_lowercase());
        push(&m, valid_date(num(t, &m, 3), mo, num(t, &m, 2)));
    }
    for m in p.dmy_name.find_all(t).into_iter().filter(|m| year_ok(t, m, 3)) {
        let mo = month_of(&m.text(t, 2).unwrap_or_default().to_lowercase());
        push(&m, valid_date(num(t, &m, 3), mo, num(t, &m, 1)));
    }
    for m in p.num_full.find_all(t) {
        let (a, b, y) = (num(t, &m, 1), num(t, &m, 2), num(t, &m, 3));
        let d = if a > 12 && b <= 12 {
            valid_date(y, b, a)
        } else if (b > 12 && a <= 12) || a == b || order == Some("MDY") {
            valid_date(y, a, b)
        } else if order == Some("DMY") {
            valid_date(y, b, a)
        } else {
            None
        };
        push(&m, d);
    }
    out.retain(|o| (1970..=2100).contains(&o.date.year()));
    out.sort_dyn();
    Ok(out)
}

/// `full_dates(text, order)` on a string.
pub fn full_dates(text: &str, order: Option<&str>) -> Result<Vec<FullDate>, Fault> {
    let t: Vec<char> = text.chars().collect();
    full_dates_chars(&t, order)
}

// ------------------------------------------------------------------------------------------------ partial dates

/// A period named by a phrase: label, start month and day, end month, end day (`None` = the month's last day).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Period {
    pub label: String,
    pub start_month: i64,
    pub start_day: i64,
    pub end_month: i64,
    pub end_day: Option<i64>,
}

/// The parse of a date-like reference (`dates.Partial`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Partial {
    pub month: Option<i64>,
    pub day: Option<i64>,
    pub year: Option<i64>,
    pub alts: Vec<(i64, i64)>,
    pub span: (usize, usize),
    pub assumed: bool,
    pub period: Option<Period>,
}

impl Partial {
    fn plain(month: i64, day: Option<i64>, year: Option<i64>, span: (usize, usize)) -> Self {
        Self {
            month: Some(month),
            day,
            year,
            alts: Vec::new(),
            span,
            assumed: false,
            period: None,
        }
    }
}

/// `_PART_OF_MONTH.get(kind)`.
fn part_of_month(kind: &str) -> Option<(i64, Option<i64>)> {
    match kind {
        "early" | "beginning" | "start" => Some((1, Some(10))),
        "mid" => Some((11, Some(20))),
        "late" | "end" => Some((21, None)),
        _ => None,
    }
}

fn parse_period(t: &[char]) -> Option<Partial> {
    let p = pats();
    if let Some(m) = p.period_month.search(t) {
        let mo = month_of(&m.text(t, 2).unwrap_or_default().to_lowercase());
        let kind = m.text(t, 1).unwrap_or_default().to_lowercase();
        if let (true, Some((a, b))) = (mo != 0, part_of_month(&kind)) {
            let shown = if kind == "end" { "end-of".to_string() } else { kind };
            let label = format!("{shown}-{}", MONTH_NAMES[usize::try_from(mo - 1).unwrap_or(0)]);
            let year = m.span(3).map(|_| num(t, &m, 3));
            let mut part = Partial::plain(mo, None, year, m.span(0).unwrap_or((0, 0)));
            part.period = Some(Period {
                label,
                start_month: mo,
                start_day: a,
                end_month: mo,
                end_day: b,
            });
            return Some(part);
        }
    }
    for year_first in [true, false] {
        let rx = if year_first { &p.year_q } else { &p.period_q };
        let Some(m) = rx.search(t) else { continue };
        let (kind, n, year) = if year_first {
            (m.text(t, 2), num(t, &m, 3), Some(num(t, &m, 1)))
        } else {
            (m.text(t, 1), num(t, &m, 2), m.span(3).map(|_| num(t, &m, 3)))
        };
        let kind = kind.unwrap_or_default().to_lowercase();
        let (sm, em, ed) = if kind == "h" {
            if n > 2 {
                continue;
            }
            if n == 1 {
                (1, 6, Some(30))
            } else {
                (7, 12, Some(31))
            }
        } else {
            (3 * n - 2, 3 * n, None)
        };
        let mut part = Partial::plain(sm, None, year, m.span(0).unwrap_or((0, 0)));
        part.period = Some(Period {
            label: format!("{kind}{n}"),
            start_month: sm,
            start_day: 1,
            end_month: em,
            end_day: ed,
        });
        return Some(part);
    }
    None
}

fn month_text(t: &[char], m: &Caps, g: usize) -> i64 {
    month_of(&m.text(t, g).unwrap_or_default().to_lowercase())
}

/// Parse the first date-like thing in `raw`: `None` when there is no month/day reference.
pub fn parse_partial(raw: &str, order: Option<&str>) -> Result<Option<Partial>, Fault> {
    if raw.trim_matches(tks_textnorm::is_py_space).is_empty() {
        return Ok(None);
    }
    let s: Vec<char> = collapse_ws(raw).chars().collect();
    let t = s.as_slice();
    let p = pats();
    if let Some(m) = p.iso.search(t) {
        return Ok(valid_date(num(t, &m, 1), num(t, &m, 2), num(t, &m, 3)).map(|d| {
            Partial::plain(
                i64::from(d.month()),
                Some(i64::from(d.day())),
                Some(i64::from(d.year())),
                m.span(0).unwrap_or((0, 0)),
            )
        }));
    }
    if let Some(m) = p.mdy_name.search(t).filter(|m| year_ok(t, m, 3)) {
        return Ok(Some(Partial::plain(
            month_text(t, &m, 1),
            Some(num(t, &m, 2)),
            Some(num(t, &m, 3)),
            m.span(0).unwrap_or((0, 0)),
        )));
    }
    if let Some(m) = p.dmy_name.search(t).filter(|m| year_ok(t, m, 3)) {
        return Ok(Some(Partial::plain(
            month_text(t, &m, 2),
            Some(num(t, &m, 1)),
            Some(num(t, &m, 3)),
            m.span(0).unwrap_or((0, 0)),
        )));
    }
    if let Some(pp) = parse_period(t) {
        return Ok(Some(pp));
    }
    if let Some(m) = p.mon_day.search(t) {
        return Ok(Some(Partial::plain(
            month_text(t, &m, 1),
            Some(num(t, &m, 2)),
            None,
            m.span(0).unwrap_or((0, 0)),
        )));
    }
    if let Some(m) = p.day_mon.search(t) {
        return Ok(Some(Partial::plain(
            month_text(t, &m, 2),
            Some(num(t, &m, 1)),
            None,
            m.span(0).unwrap_or((0, 0)),
        )));
    }
    if let Some(m) = p.num_any.search(t) {
        return Ok(numeric_partial(t, &m, order));
    }
    if let Some(m) = p.mon_year.search(t).filter(|m| year_ok(t, m, 2)) {
        return Ok(Some(Partial::plain(
            month_text(t, &m, 1),
            None,
            Some(num(t, &m, 2)),
            m.span(0).unwrap_or((0, 0)),
        )));
    }
    if let Some(m) = p.month_only.fullmatch(t) {
        return Ok(Some(Partial::plain(
            month_text(t, &m, 1),
            None,
            None,
            (0, t.len()),
        )));
    }
    Ok(None)
}

#[allow(clippy::many_single_char_names)]
fn numeric_partial(t: &[char], m: &Caps, order: Option<&str>) -> Option<Partial> {
    let (a, b) = (num(t, m, 1), num(t, m, 2));
    let year = m.text(t, 3).map(|y| {
        let v: i64 = y.parse().unwrap_or(0);
        if y.chars().count() == 2 { v + 2000 } else { v }
    });
    let span = m.span(0).unwrap_or((0, 0));
    let (mo, d) = if a > 12 && b <= 12 {
        (b, a)
    } else if a <= 12 && (b > 12 || a == b) {
        (a, b)
    } else if a <= 12 && b <= 12 {
        match order {
            Some("MDY") => (a, b),
            Some("DMY") => (b, a),
            Some("CONFLICT") => {
                return Some(Partial {
                    month: None,
                    day: None,
                    year,
                    alts: vec![(a, b), (b, a)],
                    span,
                    assumed: false,
                    period: None,
                });
            }
            _ => {
                return Some(Partial {
                    month: Some(a),
                    day: Some(b),
                    year,
                    alts: Vec::new(),
                    span,
                    assumed: true,
                    period: None,
                });
            }
        }
    } else {
        return None;
    };
    if valid_date(2000, mo, d).is_none() && valid_date(2004, mo, d).is_none() {
        return None;
    }
    Some(Partial::plain(mo, Some(d), year, span))
}

/// The year written next to the same month/day (or month) inside the quote.
pub fn explicit_year(quote: &str, p: &Partial, order: Option<&str>) -> Result<Option<i64>, Fault> {
    let t: Vec<char> = quote.chars().collect();
    for fd in full_dates_chars(&t, order)? {
        let d = fd.date;
        if Some(i64::from(d.month())) == p.month && (p.day.is_none() || Some(i64::from(d.day())) == p.day) {
            return Ok(Some(i64::from(d.year())));
        }
    }
    if p.day.is_none()
        && let Some(m) = pats().mon_year.search(&t).filter(|m| year_ok(&t, m, 2))
        && Some(month_text(&t, &m, 1)) == p.month
    {
        return Ok(Some(num(&t, &m, 2)));
    }
    Ok(None)
}
