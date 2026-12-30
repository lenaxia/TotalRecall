//! rustH adapters (role n): the owner3 functions (`surface_match.*`, `stated_by.*`). The decoding follows
//! `conformance/runner/adapters2.py` (`sm_*`, `sb_*`).

use crate::adapters::Adapter;
use serde_json::{Map, Value};
use tks_chunker::correspondence::correspondence_blocks;
use tks_core::Fault;
use tks_owner_rule::stated;
use tks_owner_rule::surface;

const ADAPTERS: &[(&str, Adapter)] = &[
    ("surface_match.tokens", sm_tokens),
    ("surface_match.surface_key", sm_surface_key),
    ("surface_match.same_surface", sm_same_surface),
    ("surface_match.composite_parts", sm_composite_parts),
    ("stated_by.decide", sb_decide),
    ("stated_by.apply_fixes", sb_apply_fixes),
];

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    ADAPTERS.iter().find(|(f, _)| *f == function).map(|(_, a)| *a)
}

use tks_core::pyval::py_type_name as type_name;

fn required<'a>(i: &'a Value, key: &str) -> Result<&'a Value, Fault> {
    i.get(key).ok_or_else(|| Fault::missing_key(key.to_string()))
}

fn required_str<'a>(i: &'a Value, key: &str) -> Result<&'a str, Fault> {
    match required(i, key)? {
        Value::String(s) => Ok(s),
        other => Err(Fault::invalid_type(format!(
            "{key}: expected str, got {}",
            type_name(other)
        ))),
    }
}

fn strings(v: &[String]) -> Value {
    Value::Array(v.iter().cloned().map(Value::String).collect())
}

#[allow(clippy::unnecessary_wraps)] // the adapter signature
fn sm_tokens(i: &Value) -> Result<Value, Fault> {
    Ok(strings(&surface::tokens_value(
        i.get("s").unwrap_or(&Value::Null),
    )))
}

#[allow(clippy::unnecessary_wraps)] // the adapter signature
fn sm_surface_key(i: &Value) -> Result<Value, Fault> {
    Ok(Value::String(
        i.get("s")
            .and_then(Value::as_str)
            .map_or_else(String::new, surface::surface_key),
    ))
}

#[allow(clippy::unnecessary_wraps)] // the adapter signature
fn sm_same_surface(i: &Value) -> Result<Value, Fault> {
    let null = Value::Null;
    let ta = surface::tokens_value(i.get("a").unwrap_or(&null));
    let tb = surface::tokens_value(i.get("b").unwrap_or(&null));
    Ok(Value::Bool(surface::same_tokens(&ta, &tb)))
}

fn sm_composite_parts(i: &Value) -> Result<Value, Fault> {
    let mut known: Vec<String> = Vec::new();
    if let Some(Value::Array(a)) = i.get("known") {
        for k in a {
            match k {
                Value::String(s) => known.push(s.to_lowercase()),
                other => {
                    return Err(Fault::new(
                        tks_core::FaultKind::Other,
                        format!("'{}' object has no attribute 'lower'", type_name(other)),
                    ));
                }
            }
        }
    }
    let is_known = |x: &str| known.iter().any(|k| *k == x.to_lowercase());
    let f: Option<&dyn Fn(&str) -> bool> = if known.is_empty() { None } else { Some(&is_known) };
    Ok(
        surface::composite_parts_value(i.get("s").unwrap_or(&Value::Null), f)
            .map_or(Value::Null, |p| strings(&p)),
    )
}

fn sb_decide(i: &Value) -> Result<Value, Fault> {
    let null = Value::Null;
    let meta = i.get("meta").unwrap_or(&null);
    let text = required_str(i, "text")?;
    let needle = required_str(i, "needle")?;
    let (s, e, found) = crate::adapters_ho::span_of_needle(text, needle);
    let blocks = correspondence_blocks(text, meta);
    Ok(stated::decide(found.then_some((s, e)), &blocks))
}

fn sb_apply_fixes(i: &Value) -> Result<Value, Fault> {
    let Value::Array(recs) = required(i, "records")? else {
        return Err(Fault::invalid_type("records: expected list".to_string()));
    };
    let Value::Array(fixes_in) = required(i, "fixes")? else {
        return Err(Fault::invalid_type("fixes: expected list".to_string()));
    };
    let mut recs = recs.clone();
    let mut fixes = Vec::with_capacity(fixes_in.len());
    for f in fixes_in {
        match f {
            Value::Object(m) if m.contains_key("for") => {
                let idx = m
                    .get("for")
                    .and_then(Value::as_u64)
                    .and_then(|n| usize::try_from(n).ok());
                let rec = idx
                    .and_then(|n| recs.get(n))
                    .ok_or_else(|| Fault::new(tks_core::FaultKind::OutOfRange, "list index out of range"))?;
                let mut out: Map<String, Value> = m
                    .iter()
                    .filter(|(k, _)| *k != "for")
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                out.insert("key".into(), Value::String(tks_owner_rule::fix_key(rec)?));
                fixes.push(Value::Object(out));
            }
            other => fixes.push(other.clone()),
        }
    }
    let counts = stated::apply_fixes(&mut recs, &fixes)?;
    Ok(serde_json::json!({"counts": counts.to_value(), "records": recs}))
}
