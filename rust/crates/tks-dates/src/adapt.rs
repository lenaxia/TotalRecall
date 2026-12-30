//! JSON glue for the conformance suite and the differential protocol: function id (`dates.parse_partial`, ...) + the language
//! neutral `input` object -> the neutral `result`. The conformance runner (`conformance-rs`) and the line-protocol binary
//! (`dates_jsonl`) both call [`call`], so a differential run exercises exactly the code the cases exercise.
//!
//! Shapes mirror `conformance/runner/adapters.py` and `adapters2.py`. A parameter that is absent where the reference does
//! `i["key"]` is a `missing_key` fault, a wrong JSON type an `invalid_type` fault.

use crate::{
    Anchored, FullDate, Interval, Partial, doc_anchor, explicit_year, full_dates, infer_direction,
    info_precision, is_iso_date, leading_header_end, local_anchor, order_hint, parse_date_value,
    parse_partial, pick_year, precision_of, prompt_year_rules, proximity_alternative, quoted_anchor, resolve,
    resolve_field, resolve_relative, resolve_week_of, weekday_hint,
};
use chrono::NaiveDate;
use serde_json::{Value, json};
use tks_core::Fault;

/// Every function id this module answers.
pub const FUNCTIONS: [&str; 22] = [
    "dates.parse_date_value",
    "dates.is_iso_date",
    "dates.doc_anchor",
    "dates.full_dates",
    "dates.parse_partial",
    "dates.infer_direction",
    "dates.leading_header_end",
    "dates.order_hint",
    "dates.local_anchor",
    "dates.quoted_anchor",
    "dates.explicit_year",
    "dates.weekday_hint",
    "dates.pick_year",
    "dates.precision_of",
    "dates.info_precision",
    "dates.display",
    "dates.prompt_year_rules",
    "dates.proximity_alternative",
    "dates.resolve",
    "dates.resolve_field",
    "dates.resolve_relative",
    "dates.resolve_week_of",
];

use tks_core::pyval::py_type_name as type_name;

/// A required string: absent is `missing_key`; null is `""`-like only where the reference says `x or ""` (see [`text_or_empty`]).
fn req_str(i: &Value, key: &str) -> Result<String, Fault> {
    match i.get(key) {
        None => Err(Fault::missing_key(key.to_string())),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(other) => Err(Fault::invalid_type(format!(
            "{key}: expected str, got {}",
            type_name(other)
        ))),
    }
}

/// A string parameter where the reference does `s or ""` (absent and null are empty).
fn text_or_empty(i: &Value, key: &str) -> Result<String, Fault> {
    match i.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(other) => Err(Fault::invalid_type(format!(
            "{key}: expected str, got {}",
            type_name(other)
        ))),
    }
}

fn req_i64(i: &Value, key: &str) -> Result<i64, Fault> {
    match i.get(key) {
        None => Err(Fault::missing_key(key.to_string())),
        Some(Value::Number(n)) if !n.is_f64() => n
            .as_i64()
            .ok_or_else(|| Fault::out_of_range(format!("{key} does not fit in 64 bits"))),
        Some(other) => Err(Fault::invalid_type(format!(
            "{key}: expected int, got {}",
            type_name(other)
        ))),
    }
}

fn opt_i64(i: &Value, key: &str) -> Result<Option<i64>, Fault> {
    match i.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => req_i64(i, key).map(Some),
    }
}

fn date_param(i: &Value, key: &str) -> Result<NaiveDate, Fault> {
    let s = req_str(i, key)?;
    NaiveDate::parse_from_str(&s, "%Y-%m-%d").map_err(|e| Fault::invalid_value(format!("{key}: {e}")))
}

fn iso(d: NaiveDate) -> Value {
    json!(d.format("%Y-%m-%d").to_string())
}

fn interval_param(v: Option<&Value>, key: &str) -> Result<Interval, Fault> {
    let pair = v
        .and_then(Value::as_array)
        .filter(|a| a.len() == 2)
        .ok_or_else(|| Fault::invalid_type(format!("{key}: expected [start, end]")))?;
    let one = |x: &Value| {
        x.as_str()
            .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
            .ok_or_else(|| Fault::invalid_value(format!("{key}: bad date")))
    };
    Ok((one(&pair[0])?, one(&pair[1])?))
}

fn order_of(i: &Value) -> Result<Option<String>, Fault> {
    match i.get("order") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(other) => Err(Fault::invalid_type(format!("order: got {}", type_name(other)))),
    }
}

fn anchored(a: Option<Anchored>) -> Value {
    a.map_or(Value::Null, |(d, basis)| json!({"date": iso(d), "basis": basis}))
}

fn partial_json(p: &Partial) -> Value {
    let period = p.period.as_ref().map_or(Value::Null, |pe| {
        json!([pe.label, pe.start_month, pe.start_day, pe.end_month, pe.end_day])
    });
    json!({
        "month": p.month, "day": p.day, "year": p.year,
        "alts": p.alts.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
        "span": [p.span.0, p.span.1], "assumed": p.assumed, "period": period,
    })
}

fn body_start(i: &Value) -> Result<usize, Fault> {
    match opt_i64(i, "body_start")? {
        None => Ok(0),
        Some(n) => usize::try_from(n).map_err(|_| Fault::invalid_value("negative body_start")),
    }
}

fn direction_of(i: &Value) -> Option<&str> {
    i.get("direction").and_then(Value::as_str)
}

fn null() -> &'static Value {
    static NULL: Value = Value::Null;
    &NULL
}

/// Run one function. `None` when the id is not a dates function.
#[must_use]
#[allow(clippy::too_many_lines)] // one arm per function id, like the reference's adapter table
pub fn call(function: &str, i: &Value) -> Option<Result<Value, Fault>> {
    Some(match function {
        "dates.parse_date_value" => i
            .get("v")
            .ok_or_else(|| Fault::missing_key("v"))
            .map(|v| parse_date_value(v).map_or(Value::Null, iso)),
        "dates.is_iso_date" => i
            .get("s")
            .ok_or_else(|| Fault::missing_key("s"))
            .map(|s| json!(is_iso_date(s))),
        "dates.doc_anchor" => i
            .get("meta")
            .ok_or_else(|| Fault::missing_key("meta"))
            .map(|m| doc_anchor(m).map_or(Value::Null, |(d, basis)| json!({"date": iso(d), "basis": basis}))),
        "dates.full_dates" => (|| {
            let text = req_str(i, "text")?;
            let order = order_of(i)?;
            let found: Vec<FullDate> = full_dates(&text, order.as_deref())?;
            Ok(json!(
                found
                    .iter()
                    .map(|f| json!({"start": f.start, "end": f.end, "iso": iso(f.date)}))
                    .collect::<Vec<_>>()
            ))
        })(),
        "dates.parse_partial" => (|| {
            let raw = i.get("raw").ok_or_else(|| Fault::missing_key("raw"))?;
            let order = order_of(i)?;
            let Some(raw) = raw.as_str() else {
                return Ok(Value::Null);
            };
            Ok(parse_partial(raw, order.as_deref())?.map_or(Value::Null, |p| partial_json(&p)))
        })(),
        "dates.infer_direction" => (|| {
            Ok(json!(infer_direction(
                &text_or_empty(i, "quote")?,
                &text_or_empty(i, "text")?,
                &text_or_empty(i, "raw")?
            )))
        })(),
        "dates.leading_header_end" => (|| {
            let meta = i.get("meta").unwrap_or(null());
            let mo = meta.get("metadata_end").and_then(Value::as_u64);
            Ok(json!(leading_header_end(&text_or_empty(i, "text")?, mo)))
        })(),
        "dates.order_hint" => (|| {
            let meta = i.get("meta").unwrap_or(null());
            let texts: Vec<String> = match i.get("texts") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(a)) => a
                    .iter()
                    .map(|t| t.as_str().unwrap_or_default().to_string())
                    .collect(),
                Some(other) => return Err(Fault::invalid_type(format!("texts: got {}", type_name(other)))),
            };
            let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
            Ok(order_hint(meta, &refs)?.map_or(Value::Null, |o| json!(o)))
        })(),
        "dates.local_anchor" | "dates.quoted_anchor" => (|| {
            let text = req_str(i, "text")?;
            let quote = req_str(i, "quote")?;
            let raw = text_or_empty(i, "raw")?;
            let order = order_of(i)?;
            let bs = body_start(i)?;
            let a = if function == "dates.local_anchor" {
                local_anchor(&text, &quote, &raw, order.as_deref(), bs)?
            } else {
                quoted_anchor(&text, &quote, &raw, order.as_deref(), bs)?
            };
            Ok(anchored(a))
        })(),
        "dates.explicit_year" => (|| {
            let raw = req_str(i, "raw")?;
            let quote = req_str(i, "quote")?;
            let order = order_of(i)?;
            let Some(p) = parse_partial(&raw, order.as_deref())? else {
                return Ok(Value::Null);
            };
            Ok(explicit_year(&quote, &p, order.as_deref())?.map_or(Value::Null, |y| json!(y)))
        })(),
        "dates.weekday_hint" => (|| {
            let raw = req_str(i, "raw")?;
            let r = weekday_hint(&raw, &text_or_empty(i, "text")?, &text_or_empty(i, "quote")?)?;
            Ok(r.map_or(Value::Null, |(n, name)| json!([n, name])))
        })(),
        "dates.pick_year" => (|| {
            let month = req_i64(i, "month")?;
            let (start, distance, near_equal) = pick_year(
                month,
                opt_i64(i, "day")?,
                date_param(i, "anchor")?,
                &req_str(i, "direction")?,
            )?;
            Ok(json!({"start": iso(start), "distance": distance, "near_equal": near_equal}))
        })(),
        // AC-6 (Rust only): the short-horizon grammar of a due phrase
        "dates.short_horizon" => req_str(i, "phrase").map(|p| {
            crate::horizon::short_horizon(&p)
                .map_or(Value::Null, |h| json!({"class": h.class.name(), "days": h.days}))
        }),
        "dates.precision_of" => Ok(json!(precision_of(i.get("period").unwrap_or(null())))),
        "dates.info_precision" => Ok(json!(info_precision(i.get("info").unwrap_or(null())))),
        "dates.display" => Ok(crate::display(
            i.get("iso").unwrap_or(null()),
            i.get("info").unwrap_or(null()),
        )),
        "dates.prompt_year_rules" => (|| {
            Ok(json!(prompt_year_rules(
                &req_str(i, "raw_field")?,
                &req_str(i, "iso_field")?
            )))
        })(),
        "dates.proximity_alternative" => (|| {
            let cands: Vec<Interval> = i
                .get("cands")
                .and_then(Value::as_array)
                .ok_or_else(|| Fault::missing_key("cands"))?
                .iter()
                .map(|c| interval_param(Some(c), "cands"))
                .collect::<Result<_, _>>()?;
            let best = interval_param(i.get("best"), "best")?;
            let r = proximity_alternative(&cands, best, date_param(i, "anchor")?, &req_str(i, "direction")?);
            Ok(r.map_or(Value::Null, |(s, e)| json!([iso(s), iso(e)])))
        })(),
        "dates.resolve" => (|| {
            let meta = i.get("meta").unwrap_or(null());
            let r = resolve(
                &req_str(i, "raw")?,
                meta,
                &text_or_empty(i, "text")?,
                &text_or_empty(i, "quote")?,
                direction_of(i),
            )?;
            Ok(r.map_or(Value::Null, |r| {
                json!({"iso": r.iso, "confidence": r.confidence, "basis": r.basis, "direction": r.direction,
                       "direction_source": r.direction_source, "end": r.end, "period": r.period})
            }))
        })(),
        "dates.resolve_field" => (|| {
            let (iso_out, info) = resolve_field(
                i.get("iso").unwrap_or(null()),
                i.get("raw").unwrap_or(null()),
                i.get("meta").unwrap_or(null()),
                &text_or_empty(i, "text")?,
                &text_or_empty(i, "quote")?,
                direction_of(i),
                i.get("anchor").unwrap_or(null()),
            )?;
            Ok(json!({"iso": iso_out, "info": info}))
        })(),
        "dates.resolve_relative" => (|| {
            Ok(
                match resolve_relative(i.get("raw").unwrap_or(null()), i.get("anchor").unwrap_or(null()))? {
                    None => Value::Null,
                    Some(r) => {
                        json!({"iso": r.iso, "confidence": r.confidence, "basis": r.basis, "direction": r.direction,
                                      "direction_source": r.direction_source, "end": r.end, "period": r.period})
                    }
                },
            )
        })(),
        "dates.resolve_week_of" => (|| {
            Ok(
                match resolve_week_of(i.get("raw").unwrap_or(null()), i.get("anchor").unwrap_or(null()))? {
                    None => Value::Null,
                    Some(r) => {
                        json!({"iso": r.iso, "confidence": r.confidence, "basis": r.basis, "direction": r.direction,
                                      "direction_source": r.direction_source, "end": r.end, "period": r.period})
                    }
                },
            )
        })(),
        _ => return None,
    })
}
