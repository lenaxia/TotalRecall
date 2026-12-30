//! Adapter table: conformance function id -> Rust call. Mirrors `conformance/runner/adapters.py`: decode the language-neutral
//! `input` object, call the crate, encode the neutral result. Every function returns `Ok(result)` or a [`Fault`] whose kind is
//! compared against `expected.error.kind`.

use serde_json::{Value, json};
use tks_core::Fault;
use tks_core::ids::{FactKey, Part};

pub type Adapter = fn(&Value) -> Result<Value, Fault>;

/// `(function id, adapter)` for every function implemented so far.
pub const ADAPTERS: &[(&str, Adapter)] = &[
    ("textnorm.match_key", match_key),
    ("textnorm.loose_key", loose_key),
    ("textnorm.collapse_ws", collapse_ws),
    ("textnorm.normalize_newlines", normalize_newlines),
    ("textnorm.quote_in_text", quote_in_text),
    ("textnorm.find_quote", find_quote),
    ("textnorm.from_char_offset", from_char_offset),
    ("textnorm.to_char_offset", to_char_offset),
    ("numeric.q3", q3),
    ("numeric.qf", qf),
    ("ids.stable_id", stable_id),
    ("ids.stable_hex", stable_hex),
    ("ids.clarification_id", clarification_id),
    ("ids.fact_ids", fact_ids),
];

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    // R-1 port packages first: an entry there replaces the M7 adapter of the same function id
    for hook in [
        crate::adapters_pkg_a::lookup,
        crate::adapters_pkg_b::lookup,
        crate::adapters_pkg_c::lookup,
        crate::adapters_pkg_d::lookup,
        crate::adapters_pkg_e::lookup,
        crate::adapters_pkg_f::lookup,
    ] {
        if let Some(a) = hook(function) {
            return Some(a);
        }
    }
    if let Some(a) = crate::adapters_b::lookup(function) {
        return Some(a);
    }
    if let Some(a) = crate::adapters_d::lookup(function) {
        return Some(a);
    }
    if let Some(a) = crate::adapters_f::lookup(function) {
        return Some(a);
    }
    if let Some(a) = crate::adapters_g::lookup(function) {
        return Some(a);
    }
    // rustH: `adapters_h` (triage / autopromote sessions), `adapters_ha` (the session's auto_run op), `adapters_hx` (pure functions)
    for hook in [
        crate::adapters_h::lookup,
        crate::adapters_hx::lookup,
        crate::adapters_ho::lookup,
        crate::adapters_hs::lookup,
        crate::adapters_hw::lookup,
        crate::adapters_hn::lookup,
        crate::adapters_he::lookup,
        crate::adapters_hr::lookup,
        crate::adapters_i::lookup,
        crate::adapters_k::lookup,
        crate::adapters_kt::lookup,
        crate::adapters_kr::lookup,
        crate::adapters_l::lookup,
    ] {
        if let Some(a) = hook(function) {
            return Some(a);
        }
    }
    ADAPTERS.iter().find(|(f, _)| *f == function).map(|(_, a)| *a)
}

// --------------------------------------------------------------------------------------------- input decoding

use tks_core::pyval::py_type_name as type_name;

/// A string parameter; absent or null is `""` (the reference's `s or ""`); another type is `invalid_type`.
fn str_or_empty(i: &Value, key: &str) -> Result<String, Fault> {
    match i.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(other) => Err(Fault::invalid_type(format!(
            "{key}: expected str, got {}",
            type_name(other)
        ))),
    }
}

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

// --------------------------------------------------------------------------------------------- textnorm

fn match_key(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tks_textnorm::match_key(&str_or_empty(i, "s")?)))
}

fn loose_key(i: &Value) -> Result<Value, Fault> {
    let keep = match i.get("keep_apostrophes") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(other) => {
            return Err(Fault::invalid_type(format!(
                "keep_apostrophes: got {}",
                type_name(other)
            )));
        }
    };
    Ok(json!(tks_textnorm::loose_key(&str_or_empty(i, "s")?, keep)))
}

fn collapse_ws(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tks_textnorm::collapse_ws(&str_or_empty(i, "s")?)))
}

fn normalize_newlines(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tks_textnorm::normalize_newlines(&str_or_empty(i, "s")?)))
}

fn quote_in_text(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tks_textnorm::quote_in_text(
        &str_or_empty(i, "quote")?,
        &str_or_empty(i, "text")?
    )))
}

fn find_quote(i: &Value) -> Result<Value, Fault> {
    let start = if i.get("start").is_some() {
        req_i64(i, "start")?
    } else {
        0
    };
    let r = tks_textnorm::find_quote(&str_or_empty(i, "text")?, &str_or_empty(i, "quote")?, start);
    Ok(r.map_or(Value::Null, |(s, e)| json!({"start": s, "end": e})))
}

fn from_char_offset(i: &Value) -> Result<Value, Fault> {
    let n = tks_textnorm::from_char_offset_named(
        &req_str(i, "text")?,
        req_i64(i, "index")?,
        &req_str(i, "unit")?,
    )?;
    Ok(json!(n))
}

fn to_char_offset(i: &Value) -> Result<Value, Fault> {
    let n = tks_textnorm::to_char_offset_named(
        &req_str(i, "text")?,
        req_i64(i, "offset")?,
        &req_str(i, "unit")?,
    )?;
    Ok(json!(n))
}

// --------------------------------------------------------------------------------------------- numeric

fn numeric_input(i: &Value, places: u32) -> Result<i128, Fault> {
    match i.get("x") {
        None => Err(Fault::missing_key("x")),
        Some(Value::Number(n)) => {
            if n.is_f64() {
                tks_core::numeric::quantise(n.as_f64().unwrap_or(f64::NAN), places)
            } else if let Some(u) = n.as_i64() {
                tks_core::numeric::quantise_int(i128::from(u), places)
            } else {
                tks_core::numeric::quantise_int(i128::from(n.as_u64().unwrap_or(0)), places)
            }
        }
        // bool and numeric strings are accepted by the reference through duck typing; JSON-typed ports take numbers only
        // (quarantine kind `python-duck-typing`).
        Some(other) => Err(Fault::invalid_type(format!(
            "cannot quantise {}",
            type_name(other)
        ))),
    }
}

fn q3(i: &Value) -> Result<Value, Fault> {
    Ok(json!(i128_value(numeric_input(i, 3)?)))
}

fn qf(i: &Value) -> Result<Value, Fault> {
    let places =
        u32::try_from(req_i64(i, "places")?).map_err(|_| Fault::invalid_value("places must be >= 0"))?;
    Ok(json!({"numerator": i128_value(numeric_input(i, places)?), "places": places}))
}

/// JSON number of an `i128` (exact for the 64-bit range; larger values become a decimal string, which no case reaches).
fn i128_value(n: i128) -> Value {
    if let Ok(x) = i64::try_from(n) {
        json!(x)
    } else if let Ok(x) = u64::try_from(n) {
        json!(x)
    } else {
        json!(n.to_string())
    }
}

// --------------------------------------------------------------------------------------------- ids

/// The runner maps a lone surrogate escape of a case file to a plane-15 private use character (`U+F0000 + (unit - 0xD800)`),
/// because a Rust string cannot hold one. Map it back to a UTF-16 unit here; this is a property of the test harness only.
const LONE_BASE: u32 = 0xF0000;

fn units_of(s: &str) -> Vec<u16> {
    let mut out = Vec::new();
    for c in s.chars() {
        let cp = c as u32;
        if (LONE_BASE..LONE_BASE + 0x800).contains(&cp) {
            out.push(u16::try_from(0xD800 + (cp - LONE_BASE)).unwrap_or(0xFFFD));
        } else {
            let mut buf = [0u16; 2];
            out.extend_from_slice(c.encode_utf16(&mut buf));
        }
    }
    out
}

fn parts_of<'a>(raw: &'a [Value], owned: &'a [Option<Vec<u16>>]) -> Result<Vec<Part<'a>>, Fault> {
    let mut out = Vec::with_capacity(raw.len());
    for (v, units) in raw.iter().zip(owned) {
        out.push(match v {
            Value::Null => Part::Null,
            Value::Bool(b) => Part::Bool(*b),
            Value::Number(n) if !n.is_f64() => match (n.as_i64(), n.as_u64()) {
                (Some(x), _) => Part::Int(i128::from(x)),
                (None, Some(x)) => Part::Int(i128::from(x)),
                _ => {
                    return Err(Fault::invalid_type(
                        "stable id parts must be str/int/bool/None, got float",
                    ));
                }
            },
            Value::String(s) => match units {
                Some(u) => Part::Utf16(u),
                None => Part::Str(s),
            },
            other => {
                return Err(Fault::invalid_type(format!(
                    "stable id parts must be str/int/bool/None, got {}",
                    type_name(other)
                )));
            }
        });
    }
    Ok(out)
}

/// Shared by `stable_id` and `stable_hex`: reference check order is length, prefix, parts.
fn stable(i: &Value, with_prefix: bool) -> Result<Value, Fault> {
    let length = match i.get("length") {
        None | Some(Value::Null) => tks_core::ids::MIN_LENGTH,
        Some(Value::Number(n)) if !n.is_f64() => {
            // out of the usize range is out of the 24..=64 range as well
            n.as_i64()
                .and_then(|x| usize::try_from(x).ok())
                .unwrap_or(usize::MAX)
        }
        Some(other) => return Err(Fault::invalid_type(format!("length: got {}", type_name(other)))),
    };
    tks_core::ids::check_length(length)?;
    let prefix = match i.get("prefix") {
        Some(Value::String(s)) => s.clone(),
        None => return Err(Fault::missing_key("prefix")),
        Some(_) => {
            return Err(Fault::invalid_value(
                "stable id prefix must be a non-empty string",
            ));
        }
    };
    tks_core::ids::check_prefix(&prefix)?;
    let raw: &[Value] = match i.get("parts") {
        Some(Value::Array(a)) => a,
        None => return Err(Fault::missing_key("parts")),
        Some(other) => return Err(Fault::invalid_type(format!("parts: got {}", type_name(other)))),
    };
    let owned: Vec<Option<Vec<u16>>> = raw
        .iter()
        .map(|v| match v {
            Value::String(s)
                if s.chars()
                    .any(|c| (LONE_BASE..LONE_BASE + 0x800).contains(&(c as u32))) =>
            {
                Some(units_of(s))
            }
            _ => None,
        })
        .collect();
    let parts = parts_of(raw, &owned)?;
    let hex = tks_core::ids::stable_hex(&prefix, &parts, length)?;
    Ok(json!(if with_prefix {
        format!("{prefix}-{hex}")
    } else {
        hex
    }))
}

fn stable_id(i: &Value) -> Result<Value, Fault> {
    stable(i, true)
}

fn stable_hex(i: &Value) -> Result<Value, Fault> {
    stable(i, false)
}

fn clarification_id(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tks_core::ids::clarification_id(&str_or_empty(
        i, "surface"
    )?)))
}

fn fact_ids(i: &Value) -> Result<Value, Fault> {
    let quals: Vec<(String, String)> = match i.get("qualifiers") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Object(m)) => m
            .iter()
            .map(|(k, v)| match v {
                Value::String(s) => Ok((k.clone(), s.clone())),
                other => Err(Fault::invalid_type(format!(
                    "qualifier {k}: expected str, got {}",
                    type_name(other)
                ))),
            })
            .collect::<Result<_, _>>()?,
        Some(other) => {
            return Err(Fault::invalid_type(format!(
                "qualifiers: got {}",
                type_name(other)
            )));
        }
    };
    let pairs: Vec<(&str, &str)> = quals.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let valid_from = match i.get("valid_from") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(other) => {
            return Err(Fault::invalid_type(format!(
                "valid_from: got {}",
                type_name(other)
            )));
        }
    };
    let (subject, predicate, object) = (
        req_str(i, "subject")?,
        req_str(i, "predicate")?,
        req_str(i, "object")?,
    );
    let (observed_at, source_doc, mode) = (
        req_str(i, "observed_at")?,
        req_str(i, "source_doc")?,
        req_str(i, "assertion_mode")?,
    );
    let (fact_id, claim_key) = tks_core::ids::fact_ids(&FactKey {
        subject: &subject,
        predicate: &predicate,
        qualifiers: &pairs,
        object: &object,
        observed_at: &observed_at,
        source_doc: &source_doc,
        assertion_mode: &mode,
        valid_from: valid_from.as_deref(),
    });
    Ok(json!({"fact_id": fact_id, "claim_key": claim_key}))
}
