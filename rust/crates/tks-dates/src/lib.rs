//! Date resolution (port of `tks/dates.py`): anchors, partial parsing, year choice, `resolve`, `resolve_field`, precision, display.
//!
//! Layout: this file holds the calendar helpers and the year-choice logic ([`valid_date`], [`parse_date_value`], [`doc_anchor`],
//! [`candidates`], [`pick_interval`], [`proximity_alternative`], [`pick_year`]); `parse` the regex table, `full_dates`,
//! `parse_partial`, `order_hint`, `explicit_year`; `anchors` direction cues, the leading metadata block, local and quoted anchors,
//! weekday hints; `resolve` the resolver itself plus `resolve_field`, precision and display; `pyre` a small Python-compatible
//! backtracking regex engine (lookaround, `re.I` folding, `\w \s \b $` as `str` patterns) that runs the reference's pattern strings.
//!
//! Impossible calendar dates (Feb 30, Apr 31, Mar 33, day or month 0, year 0000 or 10000 forms) are **unresolved**, never a fault
//! (DECISIONS D32): [`resolve`] returns `Ok(None)`, [`resolve_field`] reports `basis: unresolved` or `llm-iso-unverified`, and
//! [`candidates`] returns an empty list. Years are clamped to 1..=9999 like Python's `date`; there is no time zone logic.

use chrono::{Datelike, Duration, NaiveDate};
use serde_json::Value;
use tks_core::Fault;
use tks_core::SortDyn;

pub mod adapt;
pub mod anchored;
mod anchors;
mod anchors_doc;
pub mod correspondence;
mod correspondence_data;
pub mod horizon;
pub mod items;
pub mod labels;
mod parse;
pub mod pyre;
pub mod quote_locate;
mod relative;
mod resolve;
pub mod stated;
pub mod tz;

pub use anchors::{
    Anchored, infer_direction, leading_header_end, local_anchor, locate, quoted_anchor, weekday_hint,
};
pub use anchors_doc::{
    LOCAL_AFTER_DOCUMENT_DAYS, MODIFIED_DATE_SOURCES, after_document, body_anchor, message_anchor,
    modified_date_only,
};
pub use parse::{
    FullDate, MONTH_NAMES, Partial, Period, explicit_year, full_dates, full_dates_chars, is_month_prefix,
    is_weekday_prefix, month_of, order_hint, parse_partial,
};
pub use relative::{resolve_relative, resolve_relative_on, resolve_week_of};
pub use resolve::{
    PRECISIONS, display, info_precision, passed_before_document, period_bounds, precision_of,
    prompt_year_rules, resolve, resolve_field,
};

/// Direction constants of the reference.
pub const DIRECTIONS: [&str; 3] = ["past", "future", "unknown"];
/// Future: accept up to this many days before the anchor.
pub const FUTURE_TOLERANCE_DAYS: i64 = 3;
/// Past: accept up to this many days after the anchor.
pub const PAST_TOLERANCE_DAYS: i64 = 3;
/// Unknown direction: two nearest candidates this close apart give a low confidence.
pub const NEAR_EQUAL_DAYS: i64 = 45;
/// A result farther than this from the anchor is low confidence.
pub const FAR_DAYS: i64 = 400;
/// The direction-chosen date is farther than this from the anchor ...
pub const PROXIMITY_FAR_DAYS: i64 = 180;
/// ... while another year puts it this close on the other side of the anchor.
pub const PROXIMITY_NEAR_DAYS: i64 = 30;
/// XF-2: a `future` date (a deadline) up to a quarter BEFORE the anchor is an overdue deadline, not one nine months ahead.
pub const OVERDUE_NEAR_DAYS: i64 = 90;
/// AS-2: a weekday never moves a `future` date more than this before the anchor (`past`: after it).
pub const DIRECTION_GUARD_DAYS: i64 = 30;
/// AS-2: the direction rule's date this close to the anchor wins over a weekday that disagrees with it.
pub const WEEKDAY_SLIP_DAYS: i64 = 7;
/// `MONTH_RX`: the one month-name token for the other modules (no group, no boundary).
pub const MONTH_RX: &str = "(?:january|february|march|april|may|june|july|august|september|october|november|december\
|jan|feb|mar|apr|jun|jul|aug|sept|sep|oct|nov|dec)";
/// `MONTH_WORDS`: the month words that are not also ordinary words or names (every `MONTHS` key but `may`), sorted.
pub const MONTH_WORDS: [&str; 23] = [
    "apr",
    "april",
    "aug",
    "august",
    "dec",
    "december",
    "feb",
    "february",
    "jan",
    "january",
    "jul",
    "july",
    "jun",
    "june",
    "mar",
    "march",
    "nov",
    "november",
    "oct",
    "october",
    "sep",
    "sept",
    "september",
];

/// The outcome of resolving a date reference (`dates.Resolution`). `basis` strings are stored data, never free text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub iso: String,
    pub confidence: String,
    pub basis: String,
    pub direction: String,
    pub direction_source: String,
    pub end: Option<String>,
    pub period: Option<String>,
}

/// A closed interval of dates (one candidate year of a reference).
pub type Interval = (NaiveDate, NaiveDate);

/// `date(y, m, d)` or `None`; years outside 1..=9999 are invalid, as in Python.
#[must_use]
pub fn valid_date(y: i64, m: i64, d: i64) -> Option<NaiveDate> {
    if !(1..=9999).contains(&y) {
        return None;
    }
    NaiveDate::from_ymd_opt(
        i32::try_from(y).ok()?,
        u32::try_from(m).ok()?,
        u32::try_from(d).ok()?,
    )
}

/// Python `datetime.fromtimestamp(x, tz=utc).date()`; `None` outside year 1..=9999.
fn date_from_epoch(secs: f64) -> Option<NaiveDate> {
    if !secs.is_finite() {
        return None;
    }
    let days = (secs / 86_400.0).floor();
    // days since 1970-01-01 -> proleptic Gregorian ordinal (0001-01-01 is day 1; 1970-01-01 is day 719163)
    let ordinal = days + 719_163.0;
    if !(1.0..=3_652_059.0).contains(&ordinal) {
        return None;
    }
    #[allow(clippy::cast_possible_truncation)]
    NaiveDate::from_num_days_from_ce_opt(ordinal as i32)
}

fn ascii_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Lenient parse of a manifest value: ISO date or timestamp text, epoch seconds (number or digit string), else `None`.
#[must_use]
pub fn parse_date_value(value: &Value) -> Option<NaiveDate> {
    match value {
        Value::Number(n) => date_from_epoch(n.as_f64()?),
        Value::String(text) => {
            // re.match(r"\s*([0-9]{4})-([0-9]{2})-([0-9]{2})", v)
            let trimmed = text.trim_start_matches(tks_textnorm::is_py_space);
            let bytes = trimmed.as_bytes();
            if bytes.len() >= 10
                && bytes[4] == b'-'
                && bytes[7] == b'-'
                && ascii_digits(&trimmed[0..4])
                && ascii_digits(&trimmed[5..7])
                && ascii_digits(&trimmed[8..10])
            {
                let (year, month, day) = (
                    trimmed[0..4].parse().ok()?,
                    trimmed[5..7].parse().ok()?,
                    trimmed[8..10].parse().ok()?,
                );
                return valid_date(year, month, day);
            }
            // re.fullmatch(r"\s*[0-9]{9,11}(\.[0-9]+)?\s*", v)
            let core = text.trim_matches(tks_textnorm::is_py_space);
            let (int_part, frac) = match core.split_once('.') {
                Some((int_part, frac)) => (int_part, Some(frac)),
                None => (core, None),
            };
            if (9..=11).contains(&int_part.len()) && ascii_digits(int_part) && frac.is_none_or(ascii_digits) {
                return date_from_epoch(core.parse::<f64>().ok()?);
            }
            None
        }
        _ => None,
    }
}

/// WP3-1 (RX-11): the one day of a commitment record, on every read and in every crate. The day of the message its sentence sits in
/// (`stated_at`, from the correspondence block header) when that is an ISO day, else the first ten characters of its document's
/// observation (`observed_at`); `None` when neither is there. `since` / `until` filter a record on this day; `as_of` bounds what
/// was known and stays the observation day.
#[must_use]
pub fn record_day(stated_at: Option<&str>, observed_at: Option<&str>) -> Option<String> {
    if let Some(s) = stated_at.filter(|s| is_iso_date_str(s)) {
        return Some(s.to_string());
    }
    let d: String = observed_at.unwrap_or("").chars().take(10).collect();
    (!d.is_empty()).then_some(d)
}

/// A string of the form `YYYY-MM-DD` that is a real calendar date (`re.fullmatch` semantics: nothing may follow).
#[must_use]
pub fn is_iso_date(s: &Value) -> bool {
    s.as_str().is_some_and(is_iso_date_str)
}

/// [`is_iso_date`] of a string: padded ASCII `YYYY-MM-DD`, a real calendar day (the one canonical rule of D37; year 0000 is not a day).
#[must_use]
pub fn is_iso_date_str(s: &str) -> bool {
    let b = s.as_bytes();
    // the three slices start and end at ASCII bytes or the string ends, so they are char boundaries
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && ascii_digits(&s[0..4])
        && ascii_digits(&s[5..7])
        && ascii_digits(&s[8..10])
        && parse_date_value(&Value::String(s.to_string())).is_some()
}

fn ordinal(d: NaiveDate) -> i64 {
    i64::from(d.num_days_from_ce())
}

fn from_ordinal(n: i64) -> Option<NaiveDate> {
    NaiveDate::from_num_days_from_ce_opt(i32::try_from(n).ok()?)
}

/// Document-level anchor and its basis: median of 3+ edit dates, else the midpoint of created/modified, else `date`, else the
/// mean of fewer than 3 edit dates. Midpoints use integer floor division of proleptic ordinals.
#[must_use]
pub fn doc_anchor(meta: &Value) -> Option<(NaiveDate, &'static str)> {
    let get = |k: &str| meta.get(k).unwrap_or(&Value::Null).clone();
    let mut edits: Vec<NaiveDate> = match meta.get("edit_dates") {
        Some(Value::Array(a)) => a.iter().filter_map(parse_date_value).collect(),
        _ => Vec::new(),
    };
    if edits.len() >= 3 {
        edits.sort_dyn();
        let n = edits.len();
        let d = if n % 2 == 1 {
            edits[n / 2]
        } else {
            from_ordinal(i64::midpoint(ordinal(edits[n / 2 - 1]), ordinal(edits[n / 2])))?
        };
        return Some((d, "edit_dates-median"));
    }
    if let (Some(c), Some(m)) = (
        parse_date_value(&get("created")),
        parse_date_value(&get("modified")),
    ) {
        return Some((
            from_ordinal(i64::midpoint(ordinal(c), ordinal(m)))?,
            "created-modified-midpoint",
        ));
    }
    if let Some(d) = parse_date_value(&get("date")) {
        return Some((d, "date"));
    }
    if !edits.is_empty() {
        let sum: i64 = edits.iter().map(|e| ordinal(*e)).sum();
        let n = i64::try_from(edits.len()).ok()?;
        return Some((from_ordinal(sum / n)?, "edit_dates-midpoint"));
    }
    None
}

/// Last day of month `m` of year `y`.
pub fn month_end(y: i64, m: i64) -> Result<NaiveDate, Fault> {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    let first_next = valid_date(ny, nm, 1)
        .ok_or_else(|| Fault::invalid_value(format!("year {ny} is out of range for a date")))?;
    Ok(first_next - Duration::days(1))
}

/// One interval per candidate year in `anchor.year +- span` (clamped to years whose month end stays in 0001..9999). A month
/// without a day gives the whole month. A day that never exists (Feb 30, Apr 31, Mar 33, day 0, month 0) has no candidate in any
/// year and returns an empty list at once. Feb 29 widens the span in bounded steps (`span`, `span + 4`, `span + 8`) until a
/// leap year is inside. No recursion.
#[must_use]
pub fn candidates(month: i64, day: Option<i64>, anchor: NaiveDate, span: i64) -> Vec<Interval> {
    if day.is_some_and(|d| valid_date(2000, month, d).is_none()) {
        return Vec::new(); // 2000 is a leap year: Feb 29 exists, Feb 30 never does
    }
    let ay = i64::from(anchor.year());
    for sp in [span, span + 4, span + 8] {
        let mut out = Vec::new();
        for y in (ay - sp).max(1)..=(ay + sp).min(9998) {
            match day {
                None => {
                    if (1..=12).contains(&month)
                        && let (Some(first), Ok(last)) = (valid_date(y, month, 1), month_end(y, month))
                    {
                        out.push((first, last));
                    }
                }
                Some(d) => {
                    if let Some(date) = valid_date(y, month, d) {
                        out.push((date, date));
                    }
                }
            }
        }
        if !out.is_empty() || day.is_none() {
            return out;
        }
    }
    Vec::new()
}

/// `_shift`: `d + timedelta(days=n)`. Python's `date` cannot leave 0001-01-01..9999-12-31; the reference turns the `OverflowError`
/// into a `ValueError` (`date out of range: 0001-01-01 -3 days`), the one signal of "no answer" the selection helpers use (D42).
pub fn shift_days(d: NaiveDate, n: i64) -> Result<NaiveDate, Fault> {
    d.checked_add_signed(Duration::days(n))
        .filter(|r| (1..=9999).contains(&r.year()))
        .ok_or_else(|| Fault::invalid_value(format!("date out of range: {d} {n:+} days")))
}

/// [`candidates`], widened (2, 6, 10 years) while the direction has no eligible candidate: a future Feb 29 after the last leap
/// year in the window used to fail with an empty selection. Near 0001-01-01 and 9999-12-31 the tolerance arithmetic leaves the
/// calendar and is an `invalid_value` fault (the reference's `ValueError` of `_shift`).
pub fn candidates_for(
    month: i64,
    day: Option<i64>,
    anchor: NaiveDate,
    direction: &str,
) -> Result<Vec<Interval>, Fault> {
    let mut out = Vec::new();
    for sp in [2, 6, 10] {
        out = candidates(month, day, anchor, sp);
        if out.is_empty() || (direction != "future" && direction != "past") {
            return Ok(out);
        }
        let eligible = if direction == "future" {
            let limit = shift_days(anchor, -FUTURE_TOLERANCE_DAYS)?;
            out.iter().any(|c| c.1 >= limit)
        } else {
            let limit = shift_days(anchor, PAST_TOLERANCE_DAYS)?;
            out.iter().any(|c| c.0 <= limit)
        };
        if eligible {
            return Ok(out);
        }
    }
    Ok(out)
}

/// Distance in days from the interval to the anchor (0 when the anchor lies inside).
#[must_use]
pub fn dist(c: Interval, a: NaiveDate) -> i64 {
    let (s, e) = c;
    if s <= a && a <= e {
        return 0;
    }
    (s - a).num_days().abs().min((e - a).num_days().abs())
}

/// `(chosen interval, distance in days, near_equal flag)` for the given direction (`future`, `past`, else nearest).
pub fn pick_interval(
    cands: &[Interval],
    anchor: NaiveDate,
    direction: &str,
) -> Result<(Interval, i64, bool), Fault> {
    let empty = || Fault::invalid_value("no candidate interval");
    let best = match direction {
        "future" => {
            let limit = shift_days(anchor, -FUTURE_TOLERANCE_DAYS)?;
            cands
                .iter()
                .filter(|c| c.1 >= limit)
                .min_by_key(|c| c.0)
                .copied()
                .ok_or_else(empty)?
        }
        "past" => {
            let limit = shift_days(anchor, PAST_TOLERANCE_DAYS)?;
            // Python max() keeps the FIRST maximal element; Rust max_by_key keeps the last, so search by hand.
            let mut best: Option<Interval> = None;
            for c in cands.iter().filter(|c| c.0 <= limit) {
                if best.is_none_or(|b| c.0 > b.0) {
                    best = Some(*c);
                }
            }
            best.ok_or_else(empty)?
        }
        _ => {
            let mut ranked: Vec<Interval> = cands.to_vec();
            ranked.sort_by_key_dyn(|c| (dist(*c, anchor), c.0));
            ranked.first().copied().ok_or_else(empty)?
        }
    };
    let mut near_equal = false;
    if direction != "future" && direction != "past" {
        let mut ranked: Vec<Interval> = cands.to_vec();
        ranked.sort_by_key_dyn(|c| dist(*c, anchor));
        if ranked.len() > 1 {
            near_equal = (dist(ranked[1], anchor) - dist(ranked[0], anchor)).abs() <= NEAR_EQUAL_DAYS;
        }
    }
    Ok((best, dist(best, anchor), near_equal))
}

/// Proximity guard: a `future` result more than [`PROXIMITY_FAR_DAYS`] after the anchor although another candidate year puts the
/// date within [`OVERDUE_NEAR_DAYS`] before it (an overdue deadline, XF-2) is replaced by that nearer candidate; the mirror image for
/// `past` keeps [`PROXIMITY_NEAR_DAYS`].
#[must_use]
pub fn proximity_alternative(
    cands: &[Interval],
    best: Interval,
    anchor: NaiveDate,
    direction: &str,
) -> Option<Interval> {
    if direction == "future" && (best.0 - anchor).num_days() > PROXIMITY_FAR_DAYS {
        let mut near: Option<Interval> = None;
        for c in cands
            .iter()
            .filter(|c| c.1 < anchor && (anchor - c.1).num_days() <= OVERDUE_NEAR_DAYS)
        {
            if near.is_none_or(|n| c.1 > n.1) {
                near = Some(*c);
            }
        }
        return near;
    }
    if direction == "past" && (anchor - best.1).num_days() > PROXIMITY_FAR_DAYS {
        let mut near: Option<Interval> = None;
        for c in cands
            .iter()
            .filter(|c| c.0 > anchor && (c.0 - anchor).num_days() <= PROXIMITY_NEAR_DAYS)
        {
            if near.is_none_or(|n| c.0 < n.0) {
                near = Some(*c);
            }
        }
        return near;
    }
    None
}

/// `(chosen start date, distance in days, near_equal)` with no confidence policy. A date that exists in no year is `invalid_value`.
pub fn pick_year(
    month: i64,
    day: Option<i64>,
    anchor: NaiveDate,
    direction: &str,
) -> Result<(NaiveDate, i64, bool), Fault> {
    let cands = candidates_for(month, day, anchor, direction)?;
    if cands.is_empty() {
        return Err(Fault::invalid_value(format!(
            "no such calendar date: month {month} day {day:?}"
        )));
    }
    let (best, d, ne) = pick_interval(&cands, anchor, direction)?;
    Ok((best.0, d, ne))
}

#[cfg(test)]
mod class_props;
#[cfg(test)]
mod class_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_anchored;
#[cfg(test)]
mod tests_pyre;
#[cfg(test)]
mod tests_relative;
#[cfg(test)]
mod tests_resolve;
#[cfg(test)]
mod tests_stated;
