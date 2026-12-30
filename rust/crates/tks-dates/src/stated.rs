//! Stated-on dates (DECISIONS RX-10): the day a value was SET, when the document says so, instead of the document's own date.
//!
//! A document that tells a history (a `When set | Target | Source` table, a dated list of changes, `as of <date>`, `previously X, now
//! Y`) states every one of its values on the document's date unless the date the text gives each value is read. [`stated_on`] reads
//! it, from the quote's own row or sentence first:
//!
//! 1. **Own date.** The quote is a row of a table whose header names a WHEN column (`When`, `When set`, `As of`, `Since`, `Updated`,
//!    `Effective`, `Period`; a bare `Date` only as the first column, where timelines and decision logs keep it): that row's cell.
//!    Otherwise the quote's sentence: a leading date (`3/27: ...`, `In June 2027, ...`, `- 2/2028 - ...`), `as of <date>`, or a
//!    change verb with its date (`was set in March`, `moved on 4/2`).
//! 2. **The value dated elsewhere in the document** (target dates only): the same day written in a dated row or sentence of the same
//!    document; the latest such date wins. One step less sure than an own date.
//! 3. **Replaced in its sentence** (target dates only): `previously|originally <value> ... <another date>`, `moved from <value>`: the
//!    value was set before the document, day unknown: the day before the document, confidence `low`.
//!
//! Approximate dates resolve to a SPAN ([`parse_span`]: `late 2027`, `~2/2028`, `4-5/2028`, `Q3 2027`, `mid-March`): its point is
//! the middle of the span (a day is itself), kept inside the neighbouring rows' dates when the table is in date order, and the span
//! is kept. Confidence: a day `high`, a span up to a month `medium`, a longer one `low`; `~` / `about` / `around` lowers it one step. A date
//! that is not before the document, or that IS the value, is not a stated-on date. Pure: no store, no clock.

use chrono::{Datelike, Duration, NaiveDate};
use regex::Regex;
use serde_json::{Value, json};
use std::sync::OnceLock;

/// A date span read from text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateSpan {
    pub start: NaiveDate,
    pub end: NaiveDate,
    /// `day` | `month` | `period` | `quarter` | `half` | `year`
    pub precision: &'static str,
    /// written with `~`, `about`, `around`, `circa`, `approx.`
    pub approx: bool,
}

impl DateSpan {
    /// The point that stands for the span: the day itself, else the middle of the span.
    #[must_use]
    pub fn point(&self) -> NaiveDate {
        let half = (self.end - self.start).num_days() / 2;
        self.start + Duration::days(half)
    }

    /// `high` (a day), `medium` (up to a month long), `low` (longer); one step lower when written as approximate.
    #[must_use]
    pub fn confidence(&self) -> &'static str {
        let days = (self.end - self.start).num_days();
        let base = match days {
            0 => 0,
            1..=31 => 1,
            _ => 2,
        };
        CONF[(base + usize::from(self.approx)).min(2)]
    }
}

const CONF: [&str; 3] = ["high", "medium", "low"];

fn lower(c: &'static str) -> &'static str {
    match c {
        "high" => "medium",
        _ => "low",
    }
}

/// A stated-on date found for a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatedOn {
    /// the point the value is dated by (its `valid_from`)
    pub iso: NaiveDate,
    pub start: NaiveDate,
    pub end: NaiveDate,
    /// `day` .. `year`, or `before` (rule 3: some day before the document)
    pub precision: &'static str,
    pub confidence: &'static str,
    /// `when_column` | `leading_date` | `as_of` | `change_verb` | `value_dated_in_document` | `replaced_in_sentence`
    pub basis: &'static str,
    /// the date text as written (rule 3: the cue)
    pub raw: String,
}

impl StatedOn {
    /// The `date_basis.stated_on` record of a fact: the date, how it was found, the document date it was reported on and the
    /// `valid_from` the extraction gave (the fact id keeps hashing that one, so a re-dated fact keeps its id).
    #[must_use]
    pub fn info(&self, reported_on: &str, extracted_valid_from: Option<&str>) -> Value {
        json!({
            "iso": self.iso.format("%Y-%m-%d").to_string(),
            "start": self.start.format("%Y-%m-%d").to_string(),
            "end": self.end.format("%Y-%m-%d").to_string(),
            "precision": self.precision,
            "confidence": self.confidence,
            "basis": self.basis,
            "raw": self.raw,
            "reported_on": reported_on,
            "extracted_valid_from": extracted_valid_from,
        })
    }
}

// ------------------------------------------------------------------------------------------------ patterns

struct Rx {
    approx: Regex,
    iso: Regex,
    mdy: Regex,
    md: Regex,
    my: Regex,
    m_range_y: Regex,
    name_dy: Regex,
    d_name_y: Regex,
    name_y: Regex,
    name: Regex,
    part_month: Regex,
    part_month_num: Regex,
    half_month: Regex,
    part_year: Regex,
    quarter: Regex,
    half: Regex,
    year: Regex,
    range_sep: Regex,
    date_token: Regex,
    lead: Regex,
    as_of: Regex,
    verb: Regex,
    when_header: Regex,
    date_header: Regex,
    sep_cell: Regex,
    replaced_cue: Regex,
}

#[allow(clippy::expect_used)] // constant patterns, compiled by every test
fn rx() -> &'static Rx {
    static R: OnceLock<Rx> = OnceLock::new();
    R.get_or_init(|| {
        let r = |p: &str| Regex::new(p).expect("stated pattern");
        let month = format!(r"{}\.?", crate::MONTH_RX); // a month name, optionally abbreviated with a dot
        let tok = format!(
            r"(?:~\s*|(?:about|around|circa|approx\.?|approximately|ca\.)\s+)?(?:(?:early|mid|late|end(?:\s+of)?|beginning(?:\s+of)?|(?:first|second)\s+half\s+of)[\s-]+)?\b(?:\d{{4}}-\d{{2}}-\d{{2}}|\d{{1,2}}/\d{{1,2}}/(?:\d{{4}}|\d{{2}})|\d{{1,2}}\s*[-–]\s*\d{{1,2}}/\d{{4}}|\d{{1,2}}/\d{{4}}|\d{{1,2}}/\d{{1,2}}|{month}(?:\s+\d{{1,2}}(?:st|nd|rd|th)?)?(?:,?\s+\d{{4}})?|\d{{1,2}}\s+{month}(?:\s+\d{{4}})?|[qh][1-4]\s*\d{{4}}|\d{{4}}\s*[qh][1-4]|\d{{4}})\b"
        );
        Rx {
            approx: r(r"^(?:~\s*|(?:about|around|circa|approx\.?|approximately|ca\.)\s+)"),
            iso: r(r"^(\d{4})-(\d{2})-(\d{2})$"),
            mdy: r(r"^(\d{1,2})/(\d{1,2})/(\d{2}|\d{4})$"),
            md: r(r"^(\d{1,2})/(\d{1,2})$"),
            my: r(r"^(\d{1,2})/(\d{4})$"),
            m_range_y: r(r"^(\d{1,2})\s*-\s*(\d{1,2})/(\d{4})$"),
            name_dy: r(&format!(r"^({month})\s+(\d{{1,2}})(?:st|nd|rd|th)?(?:,?\s+(\d{{4}}))?$")),
            d_name_y: r(&format!(r"^(\d{{1,2}})\s+({month})(?:\s+(\d{{4}}))?$")),
            name_y: r(&format!(r"^({month}),?\s+(\d{{4}})$")),
            name: r(&format!(r"^({month})$")),
            part_month: r(&format!(r"^(early|mid|late|end of|end|beginning of)[\s-]+({month})(?:,?\s+(\d{{4}}))?$")),
            part_month_num: r(r"^(early|mid|late|end of|end|beginning of)[\s-]+(\d{1,2})/(\d{4})$"),
            half_month: r(&format!(r"^(first|second) half of\s+({month})(?:,?\s+(\d{{4}}))?$")),
            part_year: r(r"^(early|mid|late|end of|end|beginning of)[\s-]+(\d{4})$"),
            quarter: r(r"^(?:q([1-4])\s*(\d{4})|(\d{4})\s*q([1-4]))$"),
            half: r(r"^(?:h([12])\s*(\d{4})|(\d{4})\s*h([12]))$"),
            year: r(r"^(\d{4})$"),
            range_sep: r(r"\s*(?:-|–|—|\bto\b|\bthrough\b|\buntil\b)\s*"),
            lead: r(&format!(
                r"(?i)^\s*(?:[-*+]\s+|\d+[.)]\s+)?(?:\*\*|__)?\s*(?:(?:as of|since|on|in|during|around|at)\s+)?({tok}(?:\s*[-–]\s*{tok})?)\s*(?:\*\*|__)?\s*(?:[:,–—)]|-\s)"
            )),
            as_of: r(&format!(r"(?i)\bas of\s+({tok})")),
            verb: r(&format!(
                r"(?i)\b(?:set|moved|changed|slipped|pushed|revised|agreed|decided|reset|re-?baselined|announced|confirmed|approved|re-?planned)\s+(?:back\s+|out\s+)?(?:on|in|during|around)\s+({tok})"
            )),
            date_token: r(&format!(r"(?i){tok}")),
            when_header: r(
                r"^(?:when(?:\s+\w+)?|as[ -]of|set on|changed(?: on)?|updated(?: on)?|since|stated(?: on)?|reported(?: on)?|recorded(?: on)?|effective(?: (?:date|from|on))?|date (?:set|changed|updated|stated|recorded|reported|decided|agreed)|period\b.*)$",
            ),
            date_header: r(r"^(?:date|day)$"),
            sep_cell: r(r"^:?-{2,}:?$"),
            replaced_cue: r(
                r"(?i)\b(?:previously|originally|initially|formerly|earlier|had been|used to be|(?:moved|slipped|pushed|changed|shifted|delayed|postponed)\s+(?:back\s+|out\s+)?from)\W{0,12}(?:\w+\W{1,3}){0,4}$",
            ),
        }
    })
}

// ------------------------------------------------------------------------------------------------ spans

fn month_num(s: &str) -> u32 {
    let s = s.trim_end_matches('.').to_lowercase();
    let k: String = s.chars().take(3).collect();
    match k.as_str() {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "may" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" => 10,
        "nov" => 11,
        "dec" => 12,
        _ => 0,
    }
}

fn ymd(y: i32, m: u32, d: u32) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(y, m, d)
}

fn month_span(y: i32, m: u32) -> Option<(NaiveDate, NaiveDate)> {
    let start = ymd(y, m, 1)?;
    let next = if m == 12 {
        ymd(y + 1, 1, 1)?
    } else {
        ymd(y, m + 1, 1)?
    };
    Some((start, next - Duration::days(1)))
}

fn year4(s: &str) -> Option<i32> {
    let v: i32 = s.parse().ok()?;
    let v = if s.len() == 2 { 2000 + v } else { v };
    (1970..=2100).contains(&v).then_some(v)
}

/// The year of a date written without one: the anchor's year when that day is not after the anchor, else the year before when that
/// day lies at most half a year back (a stated date lies in the recent past); `None` otherwise (a coming date, not a stated one).
/// debt7-fix NS-YR: tks-recall's NS-2 reads a year-less `on Dec-30` with it, against the row's own day.
#[must_use]
pub fn past_year(m: u32, d: u32, anchor: NaiveDate) -> Option<i32> {
    let y = anchor.year();
    match ymd(y, m, d) {
        Some(x) if x <= anchor => Some(y),
        _ => ymd(y - 1, m, d)
            .filter(|x| (anchor - *x).num_days() <= 183)
            .map(|_| y - 1),
    }
}

fn day_span(d: NaiveDate) -> DateSpan {
    DateSpan {
        start: d,
        end: d,
        precision: "day",
        approx: false,
    }
}

fn span(start: NaiveDate, end: NaiveDate, precision: &'static str) -> DateSpan {
    DateSpan {
        start,
        end,
        precision,
        approx: false,
    }
}

/// `(month, day)` of `a/b` in the document's order: `DMY` reads day first, anything else month first (a value above 12 decides).
fn md_order(a: u32, b: u32, order: Option<&str>) -> (u32, u32) {
    if a > 12 && b <= 12 {
        (b, a)
    } else if b > 12 {
        (a, b)
    } else if order == Some("DMY") {
        (b, a)
    } else {
        (a, b)
    }
}

fn part_bounds(kind: &str, y: i32, m: u32) -> Option<(NaiveDate, NaiveDate)> {
    let (_, last) = month_span(y, m)?;
    let (a, b) = match kind {
        "early" | "beginning of" => (1, 10),
        "mid" => (11, 20),
        _ => (21, last.day()),
    };
    Some((ymd(y, m, a)?, ymd(y, m, b)?))
}

#[allow(clippy::many_single_char_names, clippy::too_many_lines)] // one branch per written form; the names are regex groups
fn single_span(t: &str, anchor: NaiveDate, order: Option<&str>) -> Option<DateSpan> {
    let x = rx();
    let n = |s: &str| s.parse::<u32>().ok();
    if let Some(c) = x.iso.captures(t) {
        return ymd(year4(&c[1])?, n(&c[2])?, n(&c[3])?).map(day_span);
    }
    if let Some(c) = x.mdy.captures(t) {
        let (m, d) = md_order(n(&c[1])?, n(&c[2])?, order);
        return ymd(year4(&c[3])?, m, d).map(day_span);
    }
    if let Some(c) = x.m_range_y.captures(t) {
        let y = year4(&c[3])?;
        let (a, _) = month_span(y, n(&c[1])?)?;
        let (_, b) = month_span(y, n(&c[2])?)?;
        return (a <= b).then(|| span(a, b, "month"));
    }
    if let Some(c) = x.my.captures(t) {
        let (a, b) = month_span(year4(&c[2])?, n(&c[1])?)?;
        return Some(span(a, b, "month"));
    }
    if let Some(c) = x.md.captures(t) {
        let (m, d) = md_order(n(&c[1])?, n(&c[2])?, order);
        return ymd(past_year(m, d, anchor)?, m, d).map(day_span);
    }
    if let Some(c) = x.name_dy.captures(t) {
        let (m, d) = (month_num(&c[1]), n(&c[2])?);
        let y = match c.get(3) {
            Some(y) => year4(y.as_str())?,
            None => past_year(m, d, anchor)?,
        };
        return ymd(y, m, d).map(day_span);
    }
    if let Some(c) = x.d_name_y.captures(t) {
        let (m, d) = (month_num(&c[2]), n(&c[1])?);
        let y = match c.get(3) {
            Some(y) => year4(y.as_str())?,
            None => past_year(m, d, anchor)?,
        };
        return ymd(y, m, d).map(day_span);
    }
    if let Some(c) = x.name_y.captures(t) {
        let (a, b) = month_span(year4(&c[2])?, month_num(&c[1]))?;
        return Some(span(a, b, "month"));
    }
    if let Some(c) = x.name.captures(t) {
        let m = month_num(&c[1]);
        let (a, b) = month_span(past_year(m, 1, anchor)?, m)?;
        return Some(span(a, b, "month"));
    }
    if let Some(c) = x.part_month.captures(t) {
        let m = month_num(&c[2]);
        let y = match c.get(3) {
            Some(y) => year4(y.as_str())?,
            None => past_year(m, 1, anchor)?,
        };
        let (a, b) = part_bounds(&c[1], y, m)?;
        return Some(span(a, b, "period"));
    }
    if let Some(c) = x.part_month_num.captures(t) {
        let (a, b) = part_bounds(&c[1], year4(&c[3])?, n(&c[2])?)?;
        return Some(span(a, b, "period"));
    }
    if let Some(c) = x.half_month.captures(t) {
        let m = month_num(&c[2]);
        let y = match c.get(3) {
            Some(y) => year4(y.as_str())?,
            None => past_year(m, 1, anchor)?,
        };
        let (s, e) = month_span(y, m)?;
        let mid = ymd(y, m, 15)?;
        return Some(if &c[1] == "first" {
            span(s, mid, "period")
        } else {
            span(mid + Duration::days(1), e, "period")
        });
    }
    if let Some(c) = x.part_year.captures(t) {
        let y = year4(&c[2])?;
        let (a, b) = match &c[1] {
            "early" | "beginning of" => ((1, 1), (4, 30)),
            "mid" => ((5, 1), (8, 31)),
            "late" => ((9, 1), (12, 31)),
            _ => ((11, 1), (12, 31)),
        };
        return Some(span(ymd(y, a.0, a.1)?, ymd(y, b.0, b.1)?, "period"));
    }
    if let Some(c) = x.quarter.captures(t) {
        let (q, y) = match (c.get(1), c.get(2)) {
            (Some(q), Some(y)) => (n(q.as_str())?, year4(y.as_str())?),
            _ => (n(&c[4])?, year4(&c[3])?),
        };
        let (a, _) = month_span(y, 3 * q - 2)?;
        let (_, b) = month_span(y, 3 * q)?;
        return Some(span(a, b, "quarter"));
    }
    if let Some(c) = x.half.captures(t) {
        let (h, y) = match (c.get(1), c.get(2)) {
            (Some(h), Some(y)) => (n(h.as_str())?, year4(y.as_str())?),
            _ => (n(&c[4])?, year4(&c[3])?),
        };
        let (a, _) = month_span(y, 6 * h - 5)?;
        let (_, b) = month_span(y, 6 * h)?;
        return Some(span(a, b, "half"));
    }
    if let Some(c) = x.year.captures(t) {
        let y = year4(&c[1])?;
        return Some(span(ymd(y, 1, 1)?, ymd(y, 12, 31)?, "year"));
    }
    None
}

fn clean(raw: &str) -> String {
    let t: String = raw
        .chars()
        .map(|c| match c {
            '–' | '—' | '−' => '-',
            '*' | '_' | '`' => ' ',
            c => c,
        })
        .collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    t.trim_matches(|c: char| c == '.' || c == ',' || c == ';' || c == ':' || c.is_whitespace())
        .to_string()
}

/// The span a date text names, relative to `anchor` for a year that is not written (the latest year not after it), or `None`.
/// `order` is the document's numeric date order (`DMY` reads `3/4` as 3 April).
#[must_use]
#[allow(clippy::many_single_char_names)] // `a - b` and its spans
pub fn parse_span(raw: &str, anchor: NaiveDate, order: Option<&str>) -> Option<DateSpan> {
    let rxs = rx();
    let mut t = clean(raw);
    let mut approx = false;
    if let Some(m) = rxs.approx.find(&t) {
        approx = true;
        t = t[m.end()..].trim().to_string();
    }
    if let Some(mut s) = single_span(&t, anchor, order) {
        s.approx |= approx;
        return Some(s);
    }
    // a range `A - B`: every split point where both sides parse; a side without a year takes the other side's
    for m in rxs.range_sep.find_iter(&t) {
        let (a, b) = (t[..m.start()].trim(), t[m.end()..].trim());
        if a.is_empty() || b.is_empty() {
            continue;
        }
        let Some(b_span) = parse_span(b, anchor, order) else {
            continue;
        };
        let a_span = single_span(a, b_span.end, order).or_else(|| {
            // `~2/25 - 3/4/2027`: the left side has no year: it is the right side's (or the year before)
            rxs.md.captures(a).and_then(|c| {
                let (mo, d) = md_order(c[1].parse().ok()?, c[2].parse().ok()?, order);
                let y = b_span.end.year();
                let d0 = ymd(y, mo, d)?;
                Some(day_span(if d0 <= b_span.end { d0 } else { ymd(y - 1, mo, d)? }))
            })
        });
        if let Some(a_span) = a_span.filter(|a| a.start <= b_span.end) {
            let precision = if a_span.precision == "day" && b_span.precision == "day" {
                "period"
            } else {
                coarser(a_span.precision, b_span.precision)
            };
            return Some(DateSpan {
                start: a_span.start,
                end: b_span.end,
                precision,
                approx: approx || a_span.approx || b_span.approx,
            });
        }
    }
    None
}

fn coarser(a: &'static str, b: &'static str) -> &'static str {
    const ORDER: [&str; 6] = ["day", "month", "period", "quarter", "half", "year"];
    let i = |p: &str| ORDER.iter().position(|x| *x == p).unwrap_or(2);
    if i(a) >= i(b) { a } else { b }
}

// ------------------------------------------------------------------------------------------------ tables

/// The cells of a Markdown table row (`| a | b |`), or `None` for a line that is not one.
fn cells(line: &str) -> Option<Vec<String>> {
    let t = line.trim();
    if !t.starts_with('|') {
        return None;
    }
    let inner = t.trim_start_matches('|');
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    let v: Vec<String> = inner.split('|').map(|c| c.trim().to_string()).collect();
    (v.len() >= 2).then_some(v)
}

fn is_separator(line: &str) -> bool {
    cells(line).is_some_and(|c| c.iter().all(|x| rx().sep_cell.is_match(x.trim())))
}

/// A table of the document: its header cells, the index of its WHEN column, and its body rows `(line index, cells)`.
struct Table {
    when: usize,
    rows: Vec<(usize, Vec<String>)>,
}

fn when_column(header: &[String]) -> Option<usize> {
    let x = rx();
    let norm: Vec<String> = header.iter().map(|h| clean(h)).collect();
    norm.iter()
        .position(|h| x.when_header.is_match(h))
        .or_else(|| x.date_header.is_match(norm.first()?).then_some(0))
}

/// Every table with a WHEN column, by its first line.
fn tables(lines: &[&str]) -> Vec<(usize, Table)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < lines.len() {
        let header = cells(lines[i]);
        let starts = i == 0 || cells(lines[i - 1]).is_none();
        if let (Some(h), true, true) = (header, starts, is_separator(lines[i + 1])) {
            let mut j = i + 2;
            let mut rows = Vec::new();
            while j < lines.len() {
                let Some(c) = cells(lines[j]) else { break };
                rows.push((j, c));
                j += 1;
            }
            if let Some(w) = when_column(&h) {
                out.push((i, Table { when: w, rows }));
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

/// The when-column spans of a table's rows, with the point of an approximate row kept between the points of its neighbours when
/// the rows are in date order.
fn row_points(t: &Table, anchor: NaiveDate, order: Option<&str>) -> Vec<Option<(DateSpan, NaiveDate)>> {
    let spans: Vec<Option<DateSpan>> = t
        .rows
        .iter()
        .map(|(_, c)| c.get(t.when).and_then(|w| parse_span(w, anchor, order)))
        .collect();
    let known: Vec<&DateSpan> = spans.iter().flatten().collect();
    let in_order = known.windows(2).all(|w| w[0].start <= w[1].end);
    let mut out = Vec::with_capacity(spans.len());
    for (i, s) in spans.iter().enumerate() {
        let Some(s) = s else {
            out.push(None);
            continue;
        };
        let mut p = s.point();
        if in_order && s.precision != "day" {
            let lo = spans[..i].iter().flatten().map(DateSpan::point).max();
            let hi = spans[i + 1..].iter().flatten().map(|x| x.start).min();
            if let Some(lo) = lo.filter(|lo| *lo > p && *lo <= s.end) {
                p = lo;
            }
            if let Some(hi) = hi.filter(|hi| *hi < p && *hi >= s.start) {
                p = hi;
            }
        }
        out.push(Some((*s, p)));
    }
    out
}

// ------------------------------------------------------------------------------------------------ the rules

fn byte_of_char(s: &str, ci: usize) -> usize {
    s.char_indices().nth(ci).map_or(s.len(), |(b, _)| b)
}

/// `(line index, byte offset of the quote inside that line)` of the quote in the text.
fn find_quote(text: &str, quote: &str) -> Option<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let q = quote.trim();
    let pos = crate::locate(&chars, q).or_else(|| {
        // a quote with the table's markup or emphasis removed: look for its longest cell-free run
        let core = q.split('|').map(str::trim).max_by_key(|x| x.len())?;
        crate::locate(&chars, core)
    })?;
    let b = byte_of_char(text, pos);
    let line_start = text[..b].rfind('\n').map_or(0, |i| i + 1);
    let line = text[..line_start].matches('\n').count();
    Some((line, b - line_start))
}

fn contains_value(s: &str, value: NaiveDate, anchor: NaiveDate, order: Option<&str>) -> bool {
    rx().date_token.find_iter(s).any(|m| {
        parse_span(m.as_str(), anchor + Duration::days(3660), order)
            .is_some_and(|sp| sp.precision == "day" && sp.start == value)
    })
}

/// A date of a WHEN position (a when column, a leading date) is the value only when it is the value's day; a date inside the
/// sentence (`as of`, a change verb) also when its span holds the value (`planned in Q3 2029` names the value, not the statement).
fn accept(
    s: DateSpan,
    point: NaiveDate,
    anchor: NaiveDate,
    value: Option<NaiveDate>,
    when_position: bool,
) -> Option<(DateSpan, NaiveDate)> {
    let is_value = |v: NaiveDate| {
        if when_position {
            s.precision == "day" && s.start == v
        } else {
            s.start <= v && v <= s.end
        }
    };
    if value.is_some_and(is_value) {
        return None;
    }
    if point < anchor {
        Some((s, point))
    } else if s.start < anchor {
        Some((s, s.start))
    } else {
        None
    }
}

/// A sentence ends at `.`, `!`, `?` or `;` followed by the end, a space, an opening bracket or a capital letter (`done.[Next]`).
fn ends_sentence(line: &str, i: usize) -> bool {
    line[i + 1..]
        .chars()
        .next()
        .is_none_or(|c| c.is_whitespace() || c == '[' || c == '(' || c.is_uppercase())
}

/// The sentence of `line` around byte `at`.
fn sentence(line: &str, at: usize) -> &str {
    let mut at = at.min(line.len());
    while !line.is_char_boundary(at) {
        at -= 1;
    }
    let start = line[..at]
        .rmatch_indices(['.', '!', '?', ';'])
        .find(|(i, _)| ends_sentence(line, *i))
        .map_or(0, |(i, _)| i + 1);
    let end = line[at..]
        .match_indices(['.', '!', '?', ';'])
        .find(|(i, _)| ends_sentence(line, at + i))
        .map_or(line.len(), |(i, _)| at + i + 1);
    line[start.min(end)..end].trim()
}

/// The content words of a text (4+ letters, no digits), lower case.
fn words(s: &str) -> std::collections::BTreeSet<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 4 && w.chars().all(char::is_alphabetic))
        .map(str::to_lowercase)
        .collect()
}

/// A row or sentence elsewhere in the document is about the same value only when it shares a content word with the quote.
fn shares_word(a: &std::collections::BTreeSet<String>, b: &str) -> bool {
    words(b).iter().any(|w| a.contains(w))
}

/// Rule 1, sentence half: a leading date, `as of <date>`, a change verb with its date.
fn sentence_date(
    s: &str,
    anchor: NaiveDate,
    value: Option<NaiveDate>,
    order: Option<&str>,
) -> Option<(DateSpan, NaiveDate, &'static str, String)> {
    let x = rx();
    for (re, basis) in [
        (&x.lead, "leading_date"),
        (&x.as_of, "as_of"),
        (&x.verb, "change_verb"),
    ] {
        for c in re.captures_iter(s) {
            let raw = c.get(1).map_or("", |m| m.as_str());
            if let Some(sp) = parse_span(raw, anchor, order)
                && let Some((sp, p)) = accept(sp, sp.point(), anchor, value, basis == "leading_date")
            {
                return Some((sp, p, basis, raw.trim().to_string()));
            }
            if basis == "leading_date" {
                break; // only the start of the sentence
            }
        }
    }
    None
}

/// Rule 1: the quote's own date.
fn own_date(
    lines: &[&str],
    tabs: &[(usize, Table)],
    line: usize,
    at: usize,
    anchor: NaiveDate,
    value: Option<NaiveDate>,
    order: Option<&str>,
) -> Option<StatedOn> {
    for (_, t) in tabs {
        let Some(ri) = t.rows.iter().position(|(li, _)| *li == line) else {
            continue;
        };
        let pts = row_points(t, anchor, order);
        let (sp, p) = pts[ri]?;
        let (sp, p) = accept(sp, p, anchor, value, true)?;
        return Some(made(sp, p, "when_column", &t.rows[ri].1[t.when]));
    }
    if cells(lines[line]).is_some() {
        return None; // a table row without a WHEN column: its cells are values, not dates of statements
    }
    let (sp, p, basis, raw) = sentence_date(sentence(lines[line], at), anchor, value, order)?;
    Some(made(sp, p, basis, &raw))
}

fn made(sp: DateSpan, p: NaiveDate, basis: &'static str, raw: &str) -> StatedOn {
    StatedOn {
        iso: p,
        start: sp.start,
        end: sp.end,
        precision: sp.precision,
        confidence: sp.confidence(),
        basis,
        raw: raw.trim().trim_matches('*').trim().to_string(),
    }
}

/// Rule 2: the value's day in a dated row or sentence of the same document (the latest such date).
fn value_dated(
    lines: &[&str],
    tabs: &[(usize, Table)],
    quote: &str,
    anchor: NaiveDate,
    value: NaiveDate,
    order: Option<&str>,
) -> Option<StatedOn> {
    let qw = words(quote);
    let mut best: Option<StatedOn> = None;
    let mut keep = |s: StatedOn| {
        if best.as_ref().is_none_or(|b| s.iso > b.iso) {
            best = Some(s);
        }
    };
    let mut in_table = vec![false; lines.len()];
    for (_, t) in tabs {
        let pts = row_points(t, anchor, order);
        for ((li, c), pt) in t.rows.iter().zip(pts) {
            in_table[*li] = true;
            let Some((sp, p)) = pt else { continue };
            let elsewhere = c
                .iter()
                .enumerate()
                .any(|(i, cell)| i != t.when && contains_value(cell, value, anchor, order))
                && shares_word(&qw, &c.join(" "));
            if elsewhere && let Some((sp, p)) = accept(sp, p, anchor, Some(value), true) {
                keep(made(sp, p, "value_dated_in_document", &c[t.when]));
            }
        }
    }
    for (li, l) in lines.iter().enumerate() {
        if in_table[li] || cells(l).is_some() || !contains_value(l, value, anchor, order) {
            continue;
        }
        for m in rx().date_token.find_iter(l) {
            if !parse_span(m.as_str(), anchor + Duration::days(3660), order)
                .is_some_and(|sp| sp.precision == "day" && sp.start == value)
            {
                continue;
            }
            let sn = sentence(l, m.start());
            if !shares_word(&qw, sn) {
                continue;
            }
            if let Some((sp, p, _, raw)) = sentence_date(sn, anchor, Some(value), order) {
                keep(made(sp, p, "value_dated_in_document", &raw));
            }
        }
    }
    best.map(|mut b| {
        b.confidence = lower(b.confidence);
        b
    })
}

/// Rule 3: `previously <value>`, `moved from <value>` with another date in the sentence.
fn replaced(s: &str, anchor: NaiveDate, value: NaiveDate, order: Option<&str>) -> Option<StatedOn> {
    let x = rx();
    let toks: Vec<(usize, usize, Option<DateSpan>)> = x
        .date_token
        .find_iter(s)
        .map(|m| {
            (
                m.start(),
                m.end(),
                parse_span(m.as_str(), anchor + Duration::days(3660), order),
            )
        })
        .collect();
    let at = toks
        .iter()
        .position(|(_, _, sp)| sp.is_some_and(|sp| sp.precision == "day" && sp.start == value))?;
    // the cue stands between the previous date (or the sentence start) and the value: `moved from <value> to <new>`, not
    // `moved from <old> to <value>`
    let from = if at == 0 { 0 } else { toks[at - 1].1 };
    let before = &s[from..toks[at].0];
    let cue = x.replaced_cue.find(before)?;
    let other = toks
        .iter()
        .enumerate()
        .any(|(i, (_, _, sp))| i != at && sp.is_some_and(|sp| sp.start != value));
    if !other {
        return None;
    }
    let d = anchor - Duration::days(1);
    Some(StatedOn {
        iso: d,
        start: d,
        end: d,
        precision: "before",
        confidence: "low",
        basis: "replaced_in_sentence",
        raw: cue.as_str().trim().to_string(),
    })
}

/// The stated-on date of a value whose quote is `quote` in `text` (a document dated `anchor`): see the module docs. `value` is the
/// value's day for a target date (rules 2 and 3 need it), `None` otherwise.
#[must_use]
pub fn stated_on(
    text: &str,
    quote: &str,
    value: Option<NaiveDate>,
    anchor: NaiveDate,
    order: Option<&str>,
) -> Option<StatedOn> {
    if quote.trim().is_empty() {
        return None;
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let tabs = tables(&lines);
    let found = find_quote(text, quote);
    if let Some((line, at)) = found {
        if let Some(s) = own_date(&lines, &tabs, line, at, anchor, value, order) {
            return Some(s);
        }
    } else if let Some((sp, p, basis, raw)) = sentence_date(quote, anchor, value, order) {
        return Some(made(sp, p, basis, &raw));
    }
    let v = value?;
    if let Some(s) = value_dated(&lines, &tabs, quote, anchor, v, order) {
        return Some(s);
    }
    let s = found.map_or(quote, |(line, at)| sentence(lines[line], at));
    replaced(s, anchor, v, order)
}

/// [`stated_on`] for a fact about to be stored or already stored: `None` unless its `valid_from` is the document's date (the
/// extraction defaulted to it or wrote it). `predicate` and `object` give the value (a `target_date` object is a day).
#[must_use]
pub fn restate(
    text: &str,
    quote: &str,
    predicate: &str,
    object: &str,
    valid_from: Option<&str>,
    doc_date: &str,
    order: Option<&str>,
) -> Option<StatedOn> {
    let anchor = NaiveDate::parse_from_str(doc_date.get(..10)?, "%Y-%m-%d").ok()?;
    if valid_from.and_then(|v| v.get(..10)) != Some(&doc_date[..10]) {
        return None;
    }
    let value = if predicate == "target_date" {
        NaiveDate::parse_from_str(object.get(..10)?, "%Y-%m-%d").ok()
    } else {
        None
    };
    stated_on(text, quote, value, anchor, order)
}
