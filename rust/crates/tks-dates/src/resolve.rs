//! `resolve`, `resolve_field`, precision and display (`tks/dates.py`).
//!
//! An impossible calendar date (Feb 30, Apr 31, Mar 33, day 0, month 0, Feb 29 in a non-leap year, a year that leaves 0001..9999
//! after arithmetic) is **unresolved**: `Ok(None)` here, `basis: unresolved` in `resolve_field`. It is never a fault (DECISIONS D32).
//! The only faults are the reference's `KeyError`s on exotic case-folded spellings (`\u{17f}ep` matches `sep` under `re.I`).

use crate::anchors::{infer_direction, leading_header_end, local_anchor, quoted_anchor, weekday_hint};
use crate::anchors_doc::{after_document, body_anchor, message_anchor, modified_date_only};
use crate::parse::{MONTH_NAMES, Partial, Period, explicit_year, order_hint, parse_partial, pats};
use crate::pyre::Regex;
use crate::relative::resolve_relative;
use crate::{
    DIRECTION_GUARD_DAYS, DIRECTIONS, FAR_DAYS, Interval, Resolution, WEEKDAY_SLIP_DAYS, candidates_for,
    dist, doc_anchor, is_iso_date, month_end, parse_date_value, pick_interval, proximity_alternative,
    valid_date,
};
use chrono::{Datelike, NaiveDate};
use serde_json::{Map, Value, json};
use std::fmt::Write;
use std::sync::OnceLock;
use tks_core::Fault;
use tks_textnorm::{collapse_ws, normalize_newlines};

fn iso(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

fn rank(c: &str) -> u8 {
    match c {
        "low" => 0,
        "medium" => 1,
        _ => 2,
    }
}

fn month_name(d: NaiveDate) -> &'static str {
    MONTH_NAMES[usize::try_from(d.month0()).unwrap_or(0)]
}

/// `_period_bounds(period, year)`; `None` stands for the reference's `ValueError`.
#[must_use]
pub fn period_bounds(p: &Period, year: i64) -> Option<Interval> {
    let start = valid_date(year, p.start_month, p.start_day)?;
    let end = match p.end_day {
        Some(ed) if ed != 0 => valid_date(year, p.end_month, ed)?,
        _ => month_end(year, p.end_month).ok()?,
    };
    Some((start, end))
}

/// `_period_candidates`: one interval per year in `anchor.year +- 2`.
fn period_candidates(p: &Period, anchor: NaiveDate) -> Option<Vec<Interval>> {
    let y = i64::from(anchor.year());
    let mut out = Vec::new();
    for year in (y - 2).max(1)..=(y + 2).min(9998) {
        out.push(period_bounds(p, year)?);
    }
    Some(out)
}

fn is_quarter_or_half(label: &str) -> bool {
    let mut it = label.chars();
    matches!(it.next(), Some('q' | 'h')) && {
        let rest: &str = it.as_str();
        !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
    }
}

/// Resolve a year-less (or year-bearing) date string. `Ok(None)` is "cannot be done safely": no parse, ambiguous numerals in a
/// text that mixes conventions, no anchor, an impossible calendar date.
#[allow(clippy::too_many_lines)] // follows `_resolve` of the reference step by step
pub fn resolve(
    raw: &str,
    meta: &Value,
    text: &str,
    quote: &str,
    direction: Option<&str>,
) -> Result<Option<Resolution>, Fault> {
    let text = normalize_newlines(text);
    let order = order_hint(meta, &[quote, &text])?;
    let Some(p) = parse_partial(raw, order)? else {
        return Ok(None);
    };
    if !p.alts.is_empty() {
        return Ok(None); // numerals ambiguous AND the text mixes conventions: never guess
    }
    let Some(month) = p.month else {
        return Ok(None);
    };
    let is_q = p.period.as_ref().is_some_and(|pe| is_quarter_or_half(&pe.label));
    let year = match p.year {
        Some(y) if y != 0 => Some(y),
        _ if is_q => None,
        _ => explicit_year(quote, &p, order)?,
    }
    .filter(|y| *y != 0);
    if let Some(year) = year {
        return Ok(explicit_year_resolution(&p, month, year));
    }

    // direction
    let given = match direction {
        Some(d) if DIRECTIONS.contains(&d) => d,
        _ => "unknown",
    };
    let cue_dir = infer_direction(quote, &text, raw);
    let (used, dsrc, contradiction) = if given == "past" || given == "future" {
        if (cue_dir == "past" || cue_dir == "future") && cue_dir != given {
            // XF-2: the model's direction and the sentence's cue words disagree: neither decides, the nearest reading does
            ("unknown", "extractor", true)
        } else {
            (given, "extractor", false)
        }
    } else if cue_dir == "past" || cue_dir == "future" {
        (cue_dir, "cue", false)
    } else {
        ("unknown", "none", false)
    };

    // anchor: quoted-block header > message block > local timestamp in the body > document anchor. The leading metadata block
    // never counts as either; its values only feed the document-level anchor via the manifest.
    let bs = if text.is_empty() {
        0
    } else {
        leading_header_end(&text, meta.get("metadata_end").and_then(Value::as_u64))
    };
    let mut la = None;
    if !text.is_empty() && !quote.is_empty() {
        la = match quoted_anchor(&text, quote, raw, order, bs)? {
            Some(a) => Some(a),
            None => match message_anchor(&text, quote, raw, meta, bs)? {
                Some(a) => Some(a),
                None => local_anchor(&text, quote, raw, order, bs)?,
            },
        };
    }
    let mut modified_only = false;
    let mut late_local = None;
    if la.as_ref().is_some_and(|(d, _)| after_document(*d, meta)) {
        // XF-2: a date written AFTER the document cannot be when its text was written (a target date in a table)
        late_local = la.take();
    }
    let (anchor, abasis, is_local) = if let Some((d, basis)) = la {
        (d, basis, true)
    } else {
        modified_only = modified_date_only(meta, &text);
        let ba = if modified_only && !text.is_empty() {
            body_anchor(&text, order, bs)?
        } else {
            None
        };
        let da = doc_anchor(meta);
        let (d, mut basis) = if let Some((d, b)) = ba {
            // a modification date is the anchor only when the text has no date of its own (AS-3)
            modified_only = false;
            (d, b)
        } else if let Some((d, b)) = da {
            (d, format!("doc-anchor:{b}({})", iso(d)))
        } else {
            return Ok(None);
        };
        if let Some((ld, _)) = &late_local {
            let _ = write!(basis, ";local-anchor-after-document={}", iso(*ld));
        }
        (d, basis, false)
    };

    let cands: Option<Vec<Interval>> = if let Some(pe) = &p.period {
        period_candidates(pe, anchor)
    } else {
        // the tolerance window leaves the calendar (anchor at year 1 / 9999): the reference's ValueError, no candidates
        candidates_for(month, p.day, anchor, used).ok()
    };
    if cands.as_ref().is_some_and(Vec::is_empty) {
        return Ok(None); // the day exists in no year (Feb 30, Apr 31, Mar 33, 0/5): unresolved
    }
    // no candidate on the direction's side (the calendar ends): only a weekday can still decide
    let mut picked: Option<(Interval, i64, bool)> =
        cands.as_ref().and_then(|c| pick_interval(c, anchor, used).ok());
    let alt = match (&cands, picked) {
        (Some(c), Some((b, _, _))) => proximity_alternative(c, b, anchor, used),
        _ => None,
    };
    if let Some(a) = alt {
        // direction would jump a year; the nearer reading is far likelier
        picked = Some((a, dist(a, anchor), false));
    }

    // weekday consistency (day-level dates only). A weekday picks the year where the date falls on it, except (AS-2): a year on the
    // wrong side of the direction by more than DIRECTION_GUARD_DAYS, and a weekday that disagrees with a date within WEEKDAY_SLIP_DAYS
    // of the anchor (a slip of the writer).
    let wd = if p.day.is_some() && p.period.is_none() {
        weekday_hint(raw, &text, quote)?
    } else {
        None
    };
    let mut wd_miss: Option<String> = None;
    if let Some((wnum, wname)) = wd {
        let day = p.day.unwrap_or(0);
        let ay = i64::from(anchor.year());
        let hits: Vec<NaiveDate> = (ay - 1..ay + 3)
            .filter_map(|y| valid_date(y, month, day))
            .filter(|d| i64::from(d.weekday().num_days_from_monday()) == wnum)
            .filter(|h| match used {
                "future" => (anchor - *h).num_days() <= DIRECTION_GUARD_DAYS,
                "past" => (*h - anchor).num_days() <= DIRECTION_GUARD_DAYS,
                _ => true,
            })
            .collect();
        let slip = picked.is_some_and(|((b, _), _, _)| {
            !hits.contains(&b) && (b - anchor).num_days().abs() <= WEEKDAY_SLIP_DAYS
        });
        if !hits.is_empty() && !slip {
            let chosen = if hits.len() == 1 {
                hits[0]
            } else {
                let hc: Vec<Interval> = hits.iter().map(|h| (*h, *h)).collect();
                match pick_interval(&hc, anchor, used) {
                    Ok((best, _, _)) => best.0,
                    Err(_) => *hits
                        .iter()
                        .min_by_key(|h| ((**h - anchor).num_days().abs(), **h))
                        .unwrap_or(&hits[0]),
                }
            };
            return Ok(Some(Resolution {
                iso: iso(chosen),
                confidence: "high".into(),
                basis: format!("weekday:{wname};{abasis};direction={used}({dsrc})"),
                direction: used.into(),
                direction_source: dsrc.into(),
                end: None,
                period: None,
            }));
        }
        wd_miss = Some(wname);
    }
    let Some((best, distance, near_equal)) = picked else {
        return Ok(None);
    };
    let d = best.0;
    let (mut end_iso, mut label) = (None, None);
    if let Some(pe) = &p.period {
        end_iso = Some(iso(best.1));
        label = Some(pe.label.clone());
    } else if p.day.is_none() {
        let Ok(me) = month_end(i64::from(d.year()), i64::from(d.month())) else {
            return Ok(None);
        };
        end_iso = Some(iso(me));
        label = Some(month_name(d).to_string());
    }
    let mut conf = if distance > FAR_DAYS || alt.is_some() {
        "low"
    } else if used == "past" || used == "future" {
        let c = if is_local { "high" } else { "medium" };
        if contradiction && rank(c) > rank("medium") {
            "medium"
        } else {
            c
        }
    } else if near_equal {
        "low"
    } else {
        "medium"
    };
    if (p.assumed || wd_miss.is_some() || p.period.is_some()) && rank(conf) > rank("medium") {
        conf = "medium";
    }
    if modified_only {
        conf = "low"; // only a modification date to go by: the text may be much older (AS-3)
    }
    let mut basis = format!("{abasis};direction={used}({dsrc})");
    if p.assumed {
        basis.push_str(";numeric-order=assumed-MDY");
    }
    if contradiction {
        let _ = write!(basis, ";contradicts-cue={cue_dir}");
    }
    if alt.is_some() {
        basis.push_str(";direction-overridden-by-proximity");
    }
    if let Some(w) = &wd_miss {
        let _ = write!(basis, ";weekday-mismatch={w}");
    }
    if let Some(pe) = &p.period {
        let _ = write!(basis, ";period:{}", pe.label);
    }
    if p.day.is_none() {
        basis.push_str(";month-granularity");
    }
    if modified_only {
        basis.push_str(";modified-date-anchor");
    }
    Ok(Some(Resolution {
        iso: iso(d),
        confidence: conf.into(),
        basis,
        direction: used.into(),
        direction_source: dsrc.into(),
        end: end_iso,
        period: label,
    }))
}

/// The branch of `resolve` where a year is written next to the date.
fn explicit_year_resolution(p: &Partial, month: i64, year: i64) -> Option<Resolution> {
    if let Some(pe) = &p.period {
        let (start, end) = period_bounds(pe, year)?;
        return Some(Resolution {
            iso: iso(start),
            confidence: "medium".into(),
            basis: format!("explicit-year;period:{}", pe.label),
            direction: "unknown".into(),
            direction_source: "none".into(),
            end: Some(iso(end)),
            period: Some(pe.label.clone()),
        });
    }
    let day = p.day.unwrap_or(1);
    let d = valid_date(year, month, day)?;
    let has_day = p.day.is_some();
    let end = if has_day {
        None
    } else {
        Some(iso(month_end(i64::from(d.year()), i64::from(d.month())).ok()?))
    };
    Some(Resolution {
        iso: iso(d),
        confidence: "high".into(),
        basis: format!("explicit-year{}", if has_day { "" } else { ";month-granularity" }),
        direction: "unknown".into(),
        direction_source: "none".into(),
        end,
        period: if has_day {
            None
        } else {
            Some(month_name(d).to_string())
        },
    })
}

// ------------------------------------------------------------------------------------------------ precision and display

/// `PRECISIONS`.
pub const PRECISIONS: [&str; 6] = ["day", "month", "quarter", "half", "period", "year"];

/// Python truthiness of a JSON value.
#[must_use]
pub(crate) fn py_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Python `str(v)` for the scalar values a date field can hold.
fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        other => other.to_string(),
    }
}

/// Precision class from a period label (`Resolution.period`): none -> `day`.
#[must_use]
pub fn precision_of(period: &Value) -> &'static str {
    if !py_truthy(period) {
        return "day";
    }
    let p = py_str(period).to_lowercase();
    let b = p.as_bytes();
    if MONTH_NAMES.contains(&p.as_str()) {
        "month"
    } else if b.len() == 2 && b[0] == b'q' && (b'1'..=b'4').contains(&b[1]) {
        "quarter"
    } else if b.len() == 2 && b[0] == b'h' && (b'1'..=b'2').contains(&b[1]) {
        "half"
    } else if b.len() == 4 && b.iter().all(u8::is_ascii_digit) {
        "year"
    } else {
        "period"
    }
}

/// `day` unless a date basis entry says otherwise.
#[must_use]
pub fn info_precision(info: &Value) -> &'static str {
    let Value::Object(o) = info else { return "day" };
    if let Some(Value::String(p)) = o.get("precision")
        && let Some(found) = PRECISIONS.iter().find(|x| **x == p)
    {
        return found;
    }
    let (end, period) = (o.get("end"), o.get("period"));
    if end.is_some_and(py_truthy) && period.is_some_and(py_truthy) {
        return precision_of(period.unwrap_or(&Value::Null));
    }
    "day"
}

/// Human form that never shows a span as a day: `Jun 2027 (month)`, `Q3 2027 (quarter)`, `2029 (year)`.
#[must_use]
pub fn display(iso_value: &Value, info: &Value) -> Value {
    let d = if py_truthy(iso_value) {
        parse_date_value(iso_value)
    } else {
        None
    };
    let p = info_precision(info);
    let Some(d) = d else { return iso_value.clone() };
    if p == "day" {
        return iso_value.clone();
    }
    let mut mon: String = month_name(d).chars().take(3).collect();
    if let Some(first) = mon.get(0..1) {
        mon = first.to_uppercase() + &mon[1..];
    }
    let label = match info.get("period") {
        Some(v) if py_truthy(v) => py_str(v),
        _ => String::new(),
    };
    let year = d.year();
    Value::String(match p {
        "month" => format!("{mon} {year} (month)"),
        "quarter" => format!("{} {year} (quarter)", label.to_uppercase()),
        "half" => format!("{} {year} (half)", label.to_uppercase()),
        "year" => format!("{year} (year)"),
        _ => format!("{} {year} (period)", label.replace('-', " ")),
    })
}

/// Shared prompt text (facts and commitments): the LLM reports, code resolves the year.
#[must_use]
pub fn prompt_year_rules(raw_field: &str, iso_field: &str) -> String {
    format!(
        "- A date written WITHOUT a year (\"Feb 12\", \"12/31\", \"March\"): do NOT work out or guess the year. \
Copy the date text exactly as written into `{raw_field}`, leave `{iso_field}` null, and set \
`date_direction` to `past`, `future` or `unknown`, judged from the sentence: `past` for something that \
already happened / was completed / is historical, `future` for a deadline, schedule, plan or \
expectation. Say `unknown` rather than guess. Code resolves the year from the document's anchors \
and your direction. A date written WITH a year goes straight into `{iso_field}` as YYYY-MM-DD."
    )
}

// ------------------------------------------------------------------------------------------------ resolve_field

/// `(iso, info)` of a date field: the validator entry point. `info` is `Value::Null` when the LLM ISO date is kept untouched.
///
/// * `raw` parses as a date reference: the code's value wins over any LLM ISO (info recorded, with `llm_iso` when they differ).
/// * `raw` does not parse as a date (relative phrase, etc.): the LLM ISO is kept untouched, unless `anchor` (the day of the
///   correspondence block the phrase was written in; `Null` is none) is given and [`resolve_relative`] knows the phrase: the code's
///   value wins, `basis` is `relative_to_block` (rule and anchor in `relative_rule` / `anchor`, `llm_iso` when it disagreed).
/// * `raw` parses but cannot be resolved safely (ambiguous D/M, no anchor, impossible day): the LLM ISO is kept but flagged low
///   confidence `llm-iso-unverified`; without an LLM ISO the basis is `unresolved`.
pub fn resolve_field(
    iso_value: &Value,
    raw: &Value,
    meta: &Value,
    text: &str,
    quote: &str,
    direction: Option<&str>,
    anchor: &Value,
) -> Result<(Option<String>, Value), Fault> {
    let (iso_out, mut info) = resolve_field_written(iso_value, raw, meta, text, quote, direction, anchor)?;
    passed_before_document(&mut info, meta);
    Ok((iso_out, info))
}

/// `passed_before_document` (AS-2): the stored direction is relative to the DOCUMENT date (`meta["date"]`): a date its writer put in
/// the future that lies more than [`DIRECTION_GUARD_DAYS`] before the document date had passed when the document was captured. Its
/// day is kept; `direction` becomes `past`, `direction_written` keeps `future` and the basis gets `;passed-before-document(<date>)`.
/// In place.
pub fn passed_before_document(info: &mut Value, meta: &Value) {
    let Value::Object(o) = info else { return };
    if o.get("direction").and_then(Value::as_str) != Some("future") || !o.get("iso").is_some_and(is_iso_date)
    {
        return;
    }
    let Some(doc) = meta
        .as_object()
        .and_then(|m| m.get("date"))
        .and_then(parse_date_value)
    else {
        return;
    };
    let last = o
        .get("end")
        .and_then(parse_date_value)
        .or_else(|| o.get("iso").and_then(parse_date_value));
    let Some(last) = last else { return };
    if (doc - last).num_days() <= DIRECTION_GUARD_DAYS {
        return;
    }
    let basis = match o.get("basis") {
        Some(v) if py_truthy(v) => py_str(v),
        _ => String::new(),
    };
    o.insert("direction".into(), json!("past"));
    o.insert("direction_written".into(), json!("future"));
    o.insert(
        "basis".into(),
        json!(format!("{basis};passed-before-document({})", iso(doc))),
    );
}

/// `_resolve_field`: `(iso, info)` as the writer meant it (before [`passed_before_document`]).
#[allow(clippy::too_many_lines)] // follows `_resolve_field` of the reference step by step
fn resolve_field_written(
    iso_value: &Value,
    raw: &Value,
    meta: &Value,
    text: &str,
    quote: &str,
    direction: Option<&str>,
    anchor: &Value,
) -> Result<(Option<String>, Value), Fault> {
    let direction = direction.filter(|d| DIRECTIONS.contains(d));
    let valid_iso = if is_iso_date(iso_value) {
        iso_value.as_str().map(str::to_string)
    } else {
        None
    };
    let Value::String(raw) = raw else {
        return year_from_quote_or(valid_iso, meta, text, quote, direction);
    };
    if raw.trim_matches(tks_textnorm::is_py_space).is_empty() {
        return year_from_quote_or(valid_iso, meta, text, quote, direction);
    }
    let order = order_hint(meta, &[quote, text])?;
    let raw_trim = raw.trim_matches(tks_textnorm::is_py_space);
    let collapsed: Vec<char> = collapse_ws(raw).chars().collect();
    let parsed = parse_partial(raw, order)?;
    if let Some(ym) = pats().year_only.fullmatch(&collapsed)
        && parsed.is_none()
    {
        let y: i64 = ym.text(&collapsed, 1).and_then(|s| s.parse().ok()).unwrap_or(0);
        let mut info = Map::new();
        let first = format!("{y:04}-01-01");
        info.insert("iso".into(), json!(first));
        info.insert("confidence".into(), json!("high"));
        info.insert("basis".into(), json!("explicit-year;year-granularity"));
        info.insert("direction".into(), json!("unknown"));
        info.insert("direction_source".into(), json!("none"));
        info.insert("raw".into(), json!(raw_trim));
        info.insert("end".into(), json!(format!("{y:04}-12-31")));
        info.insert("period".into(), json!(y.to_string()));
        info.insert("precision".into(), json!("year"));
        let mut out = first;
        if end_of().search(&raw_chars(raw)).is_some() {
            // `end of 2027` is its last day, not the whole year (CF-4)
            out = format!("{y:04}-12-31");
            info.insert("iso".into(), json!(out));
            info.insert("end".into(), Value::Null);
            info.insert("basis".into(), json!("explicit-year;end-of-year"));
            info.insert("period".into(), Value::Null);
            info.insert("precision".into(), json!("day"));
        }
        if let Some(v) = &valid_iso
            && *v != out
        {
            info.insert("llm_iso".into(), json!(v));
        }
        return Ok((Some(out), Value::Object(info)));
    }
    let raw_chars: Vec<char> = raw.chars().collect();
    if parsed.is_some() || pats().num_any.search(&raw_chars).is_some() {
        if let Some(r) = resolve(raw, meta, text, quote, direction)? {
            let mut info = Map::new();
            info.insert("iso".into(), json!(r.iso));
            info.insert("confidence".into(), json!(r.confidence));
            info.insert("basis".into(), json!(r.basis));
            info.insert("direction".into(), json!(r.direction));
            info.insert("direction_source".into(), json!(r.direction_source));
            info.insert("raw".into(), json!(raw_trim));
            if let Some(end) = &r.end {
                // a span, not a day: iso is its FIRST day, `end` its last
                info.insert("end".into(), json!(end));
                info.insert("period".into(), json!(r.period));
                let period_value = r.period.as_ref().map_or(Value::Null, |p| json!(p));
                info.insert("precision".into(), json!(precision_of(&period_value)));
                if let Some(p) = &r.period
                    && r.basis.contains("period:")
                {
                    info.insert("time_resolution".into(), json!(format!("period:{p}")));
                }
            }
            if r.end.is_none() {
                // DR-1: a range of two days (`12/6 till 1/19`, `Nov 3 - Nov 9`, `3/2-6`) keeps its last day as `end`; iso stays its first
                if let Some(end) = range_end(raw, order, &r.iso)? {
                    info.insert("end".into(), json!(end));
                }
            }
            if let Some(v) = &valid_iso
                && *v != r.iso
            {
                info.insert("llm_iso".into(), json!(v));
            }
            return Ok((Some(r.iso), Value::Object(info)));
        }
        let info = json!({
            "iso": valid_iso,
            "confidence": "low",
            "raw": raw_trim,
            "basis": if valid_iso.is_some() { "llm-iso-unverified" } else { "unresolved" },
            "direction": direction.unwrap_or("unknown"),
            "direction_source": if direction.is_some() { "extractor" } else { "none" },
        });
        return Ok((valid_iso, info));
    }
    // a relative phrase written in a dated correspondence block resolves against that date (`anchor`; D59 / D61)
    if !anchor.is_null()
        && let Some(rel) = resolve_relative(&Value::String(raw.clone()), anchor)?
    {
        let rule = rel
            .basis
            .split(';')
            .next()
            .and_then(|h| h.split_once(':'))
            .map_or("", |(_, r)| r);
        let anchor_iso = rel.basis.split_once("anchor=").map_or("", |(_, a)| a);
        let mut info = Map::new();
        info.insert("iso".into(), json!(rel.iso));
        info.insert("confidence".into(), json!(rel.confidence));
        info.insert("basis".into(), json!("relative_to_block"));
        info.insert("relative_rule".into(), json!(rule));
        info.insert("anchor".into(), json!(anchor_iso));
        info.insert("direction".into(), json!("future"));
        info.insert("direction_source".into(), json!("none"));
        info.insert("raw".into(), json!(raw_trim));
        if let Some(end) = &rel.end {
            let period = rel.period.as_ref().map_or(Value::Null, |p| json!(p));
            // Python's order: end, period, precision (`due_basis` is an unsorted json.dumps; the commitment-fix digest hashes it)
            let precision = precision_of(&period);
            info.insert("end".into(), json!(end));
            info.insert("period".into(), period);
            info.insert("precision".into(), json!(precision));
        }
        if let Some(v) = &valid_iso
            && *v != rel.iso
        {
            info.insert("llm_iso".into(), json!(v));
        }
        return Ok((Some(rel.iso), Value::Object(info)));
    }
    year_from_quote_or(valid_iso, meta, text, quote, direction)
}

/// DR-1: the longest range [`range_end`] reads (a year and a day): longer is not one span.
pub const RANGE_MAX_DAYS: i64 = 366;

/// DR-1 `range_end`: the last day of a raw date that is a RANGE of two days, `<day> <to> <day>` where `<to>` is `-`, an en or em dash,
/// `to`, `till`, `til`, `until`, `thru` or `through`, and the second day is a full date (`1/19`, `Jan 19`, `2027-01-19`) or a bare day of
/// the first day's month (`Nov 3-9`); words before the first day are only `from` / `between` / a weekday, and nothing but a weekday or
/// punctuation follows the second. Its year is the second date's own, else the first day's year, else (when that reads earlier than the
/// first day) the next one; a range of more than [`RANGE_MAX_DAYS`] days, or one that ends before it starts, is none. `start_iso` is the
/// resolved first day. Not ranges: one day, a list (`11/5 or 11/6`, `11/5, 11/6`), a period (`Q3-Q4`), a fraction or a version.
pub fn range_end(raw: &str, order: Option<&str>, start_iso: &str) -> Result<Option<String>, Fault> {
    static SEP: OnceLock<regex::Regex> = OnceLock::new();
    let sep = SEP.get_or_init(|| {
        regex::Regex::new(
            r"(?i)^\s*(?:-|\x{2013}|\x{2014}|to\b|till\b|til\b|until\b|thru\b|through\b)\s*(.+?)\s*$",
        )
        .unwrap_or_else(|_| unreachable!())
    });
    let Some(start) = parse_date_value(&json!(start_iso)) else {
        return Ok(None);
    };
    let s: String = collapse_ws(raw);
    let Some(first) = parse_partial(&s, order)? else {
        return Ok(None);
    };
    if first.day.is_none() || first.period.is_some() || !first.alts.is_empty() {
        return Ok(None);
    }
    let chars: Vec<char> = s.chars().collect();
    let (a, b) = first.span;
    let lead: String = chars[..a.min(chars.len())]
        .iter()
        .collect::<String>()
        .to_lowercase();
    if !lead
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .all(|w| matches!(w, "from" | "between") || is_weekday_word(w))
    {
        return Ok(None);
    }
    let rest: String = chars[b.min(chars.len())..].iter().collect();
    let Some(second) = sep
        .captures(&rest)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
    else {
        return Ok(None);
    };
    let tail_ok = |t: &str| {
        t.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .all(is_weekday_word)
    };
    let (month, day, year) = if let Some(d) = second
        .strip_suffix(|c: char| c == '.' || c == ',' || c == ')')
        .unwrap_or(&second)
        .parse::<i64>()
        .ok()
        .filter(|d| (1..=31).contains(d))
    {
        (first.month.unwrap_or(0), d, None)
    } else {
        let Some(p) = parse_partial(&second, order)? else {
            return Ok(None);
        };
        let sc: Vec<char> = second.chars().collect();
        let (pa, pb) = p.span;
        let before: String = sc[..pa.min(sc.len())].iter().collect();
        let after: String = sc[pb.min(sc.len())..].iter().collect();
        if p.day.is_none()
            || p.period.is_some()
            || !p.alts.is_empty()
            || !tail_ok(&before)
            || !tail_ok(&after)
        {
            return Ok(None);
        }
        (
            p.month.unwrap_or(0),
            p.day.unwrap_or(0),
            p.year.filter(|y| *y != 0),
        )
    };
    let y0 = i64::from(start.year());
    let end = match year {
        Some(y) => valid_date(y, month, day),
        None => valid_date(y0, month, day)
            .filter(|e| *e >= start)
            .or_else(|| valid_date(y0 + 1, month, day)),
    };
    Ok(end
        .filter(|e| *e > start && (*e - start).num_days() <= RANGE_MAX_DAYS)
        .map(iso))
}

fn is_weekday_word(w: &str) -> bool {
    matches!(
        w,
        "mon"
            | "monday"
            | "tue"
            | "tues"
            | "tuesday"
            | "wed"
            | "wednesday"
            | "thu"
            | "thur"
            | "thurs"
            | "thursday"
            | "fri"
            | "friday"
            | "sat"
            | "saturday"
            | "sun"
            | "sunday"
    )
}

fn raw_chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

/// `_RE_END_OF` (a plain `re.I` pattern: Python's own case folding).
fn end_of() -> &'static Regex {
    static CELL: OnceLock<Regex> = OnceLock::new();
    CELL.get_or_init(|| {
        Regex::new_py(r"\b(?:end|close|last part) of\b", true).unwrap_or_else(|_| Regex::never())
    })
}

/// The tail of `_resolve_field`: `_year_from_quote` when the quote is a non-empty string, else the LLM ISO untouched.
fn year_from_quote_or(
    valid_iso: Option<String>,
    meta: &Value,
    text: &str,
    quote: &str,
    direction: Option<&str>,
) -> Result<(Option<String>, Value), Fault> {
    if let Some(v) = &valid_iso
        && !quote.is_empty()
        && let Some(got) = year_from_quote(v, meta, text, quote, direction)?
    {
        return Ok(got);
    }
    Ok((valid_iso, Value::Null))
}

/// `_year_from_quote` (XF-2): an ISO day the model wrote for a date its quote writes WITHOUT a year: code picks the year (the rules
/// of a `raw` date) and wins when it disagrees on the year only (`llm_iso` keeps the model's value). `None` when the quote writes no
/// year-less date with that month and day, writes it twice with different texts, or carries the year itself.
fn year_from_quote(
    iso_value: &str,
    meta: &Value,
    text: &str,
    quote: &str,
    direction: Option<&str>,
) -> Result<Option<(Option<String>, Value)>, Fault> {
    let Some(d) = parse_date_value(&json!(iso_value)) else {
        return Ok(None);
    };
    let order = order_hint(meta, &[quote, text])?;
    let q = raw_chars(quote);
    let (dm, dd) = (i64::from(d.month()), i64::from(d.day()));
    let mut hits: Vec<String> = Vec::new();
    for rx in [&pats().yearless_mon, &pats().yearless_num] {
        for m in rx.find_all(&q) {
            let found: String = q[m.start()..m.end()].iter().collect();
            if let Some(p) = parse_partial(&found, order)?
                && p.alts.is_empty()
                && p.period.is_none()
                && p.month == Some(dm)
                && p.day == Some(dd)
            {
                let c = collapse_ws(&found);
                if !hits.contains(&c) {
                    hits.push(c);
                }
            }
        }
    }
    if hits.len() != 1 {
        return Ok(None);
    }
    if crate::full_dates(quote, order)?
        .iter()
        .any(|f| f.date.month() == d.month() && f.date.day() == d.day())
    {
        return Ok(None);
    }
    let raw = hits.remove(0);
    let Some(r) = resolve(&raw, meta, text, quote, direction)? else {
        return Ok(None);
    };
    if r.end.is_some() || r.iso.get(5..) != iso_value.get(5..) || r.iso == iso_value {
        return Ok(None);
    }
    let info = json!({
        "iso": r.iso,
        "confidence": r.confidence,
        "basis": format!("{};year-from-quote", r.basis),
        "direction": r.direction,
        "direction_source": r.direction_source,
        "raw": raw,
        "llm_iso": iso_value,
    });
    Ok(Some((Some(r.iso), info)))
}
