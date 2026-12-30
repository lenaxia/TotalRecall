//! Adapters of the rustF worker: the three small functions added by the POC fix (`textnorm.tail`, `candidates.most_frequent`,
//! `ontology.is_date`) and, with the validation crates, `extract.*` / `commitments.*` pure functions. Same pattern as `adapters.rs`:
//! decode the language-neutral `input`, call the crate, encode the neutral result; the [`Fault`] kind is what an `expected.error`
//! compares. Kept in its own file so two workers can register functions without editing the same table.

// every adapter has the fixed signature `fn(&Value) -> Result<Value, Fault>`, also those that cannot fail
#![allow(clippy::unnecessary_wraps)]

use serde_json::{Map, Value, json};
use tks_core::Fault;
use tks_ontology::MemRegistry;
use tks_validate::{Rejection, commitments, extract};

pub type Adapter = fn(&Value) -> Result<Value, Fault>;

/// `(function id, adapter)` of every function of this file.
pub const ADAPTERS: &[(&str, Adapter)] = &[
    ("textnorm.tail", tn_tail),
    ("candidates.most_frequent", c_most_frequent),
    ("ontology.is_date", o_is_date),
    ("extract.validate_fact", x_validate_fact),
    ("extract.parse_response", x_parse_response),
    ("extract.surface_in_source", x_surface_in_source),
    ("extract.extends_wrong_type", x_extends_wrong_type),
    ("extract.fact_key_ids", x_fact_key_ids),
    ("extract.type_conflicts", x_type_conflicts),
    ("commitments.valid_date", cm_valid_date),
    ("commitments.validate_record", cm_validate_record),
    ("commitments.validate_entities", cm_validate_entities),
    // probe functions of the differential test (`conformance/runner/rust/jsonl_f.py`); no committed case reaches them
    ("owner_rule.tokens", or_tokens),
    ("owner_rule.split", or_split),
    ("owner_rule.metadata_header_text", or_header),
    ("owner_rule.owner_supported", or_supported),
    ("owner_fix.fix_key", of_fix_key),
    ("owner_fix.overlap", of_overlap),
    ("owner_fix.same_person", of_same_person),
    ("owner_fix.due_iso", of_due_iso),
    ("owner_fix.apply_sidecar", of_apply_sidecar),
    ("owner_fix.audit_markdown", of_audit),
];

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    ADAPTERS.iter().find(|(f, _)| *f == function).map(|(_, a)| *a)
}

use tks_core::pyval::py_type_name as type_name;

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

fn tn_tail(i: &Value) -> Result<Value, Fault> {
    let n = req_i64(i, "n")?;
    if let Some(items) = i.get("items") {
        let Value::Array(items) = items else {
            return Err(Fault::invalid_type(format!(
                "items: expected list, got {}",
                type_name(items)
            )));
        };
        return Ok(Value::Array(tks_textnorm::tail(items, n).to_vec()));
    }
    match i.get("s") {
        Some(Value::String(s)) => Ok(json!(tks_textnorm::tail_str(s, n))),
        Some(other) => Err(Fault::invalid_type(format!(
            "s: expected str, got {}",
            type_name(other)
        ))),
        None => Err(Fault::missing_key("s")),
    }
}

fn c_most_frequent(i: &Value) -> Result<Value, Fault> {
    if let Some(counts) = i.get("counts") {
        let Value::Object(map) = counts else {
            return Err(Fault::invalid_type(format!(
                "counts: expected dict, got {}",
                type_name(counts)
            )));
        };
        let mut pairs = Vec::new();
        for (k, v) in map {
            let n = v.as_i64().ok_or_else(|| {
                Fault::invalid_type(format!("count of {k:?}: expected int, got {}", type_name(v)))
            })?;
            pairs.push((k.as_str(), n));
        }
        return Ok(tks_candidates::most_frequent_counts(pairs).map_or(Value::Null, Value::String));
    }
    let values = i.get("values").ok_or_else(|| Fault::missing_key("values"))?;
    let Value::Array(values) = values else {
        return Err(Fault::invalid_type(format!(
            "values: expected list, got {}",
            type_name(values)
        )));
    };
    let mut strings: Vec<&str> = Vec::new();
    for v in values {
        match v {
            Value::Null => {}
            Value::String(s) => strings.push(s),
            other => {
                return Err(Fault::invalid_type(format!(
                    "value: expected str, got {}",
                    type_name(other)
                )));
            }
        }
    }
    Ok(tks_candidates::most_frequent(&strings).map_or(Value::Null, Value::String))
}

fn o_is_date(i: &Value) -> Result<Value, Fault> {
    let s = i.get("s").ok_or_else(|| Fault::missing_key("s"))?;
    Ok(json!(tks_dates::is_iso_date(s)))
}

// --------------------------------------------------------------------------------------------- extract / commitments

fn str_of(i: &Value, key: &str) -> Result<String, Fault> {
    match i.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        None => Err(Fault::missing_key(key.to_string())),
        Some(other) => Err(Fault::invalid_type(format!(
            "{key}: expected str, got {}",
            type_name(other)
        ))),
    }
}

/// The registry of a case: what the reference's `H.KB` builds (the seed lists the name among the aliases), plus the noise list.
fn registry_of(i: &Value) -> MemRegistry {
    let mut reg = MemRegistry::new();
    for e in i.get("registry").and_then(Value::as_array).into_iter().flatten() {
        let text = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or_default();
        let mut aliases: Vec<String> = e
            .get("aliases")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|a| a.as_str().map(str::to_string))
            .collect();
        if !aliases.iter().any(|a| a == text("name")) {
            aliases.insert(0, text("name").to_string());
        }
        reg.add_entity(text("entity_id"), text("type"), text("name"), &aliases);
    }
    for n in i.get("noise").and_then(Value::as_array).into_iter().flatten() {
        if let Some(s) = n.as_str() {
            reg.add_ignore_surface(s);
        }
    }
    reg
}

/// One row of a reason table: a matcher of the exception text and the class it names.
pub(crate) type Reason = (fn(&str) -> bool, &'static str);

/// First matching class of a reason table (`re.search` of each anchored pattern, in order).
pub(crate) fn reason_class(msg: &str, table: &[Reason]) -> &'static str {
    table.iter().find(|(m, _)| m(msg)).map_or("other", |(_, n)| *n)
}

fn between(msg: &str, head: &str, tail: &str) -> bool {
    msg.strip_prefix(head).is_some_and(|r| r.contains(tail))
}

pub(crate) const EX_REASONS: &[Reason] = &[
    (|m| m.starts_with("fact is not an object"), "not_object"),
    (|m| m.starts_with("bad type:"), "bad_type"),
    (|m| m.starts_with("unknown predicate"), "unknown_predicate"),
    (
        |m| m.starts_with("quote not found verbatim"),
        "quote_not_verbatim",
    ),
    (|m| m.starts_with("empty subject"), "empty_subject"),
    (
        |m| between(m, "subject ", " is a user-declared noise"),
        "noise_subject",
    ),
    (
        |m| between(m, "object ", " is a user-declared noise"),
        "noise_object",
    ),
    (|m| m.starts_with("retracts is only valid"), "retracts_not_multi"),
    (|m| m.starts_with("bad assertion_mode"), "bad_assertion_mode"),
    (|m| m.starts_with("bad time_resolution"), "bad_time_resolution"),
    (
        |m| between(m, "time_resolution=", " requires valid_from"),
        "time_requires_valid_from",
    ),
    (
        |m| m.starts_with("qualifiers must be an object"),
        "qualifiers_shape",
    ),
    (
        |m| m.contains("does not allow qualifiers"),
        "qualifier_not_allowed",
    ),
    (
        |m| m.starts_with("retracts on qualified slots"),
        "retracts_qualified",
    ),
    (|m| m.starts_with("matched_via must be"), "bad_matched_via"),
    (
        |m| m.starts_with("fuzzy match requires match_confidence"),
        "fuzzy_needs_confidence",
    ),
    (|m| m.starts_with("fuzzy match confidence"), "fuzzy_below_floor"),
    (
        |m| m.starts_with("fuzzy match requires the original surface"),
        "fuzzy_needs_surface",
    ),
    (|m| m.starts_with("empty object"), "empty_object"),
    (|m| m.starts_with("invalid status value"), "bad_status_value"),
    (|m| m.starts_with("target_date object must be"), "bad_target_date"),
    (|m| m.starts_with("object does not resolve"), "object_unresolved"),
    (
        |m| m.starts_with("subject does not resolve"),
        "subject_unresolved",
    ),
];

pub(crate) const CM_REASONS: &[Reason] = &[
    (|m| m.starts_with("record is not an object"), "not_object"),
    (|m| m.starts_with("bad type:"), "bad_type"),
    (|m| m.starts_with("bad kind"), "bad_kind"),
    (|m| m.starts_with("empty text"), "empty_text"),
    (|m| m.starts_with("bad status"), "bad_status"),
    (|m| m.starts_with("quote not verbatim"), "quote_not_verbatim"),
    (|m| m.starts_with("bad due date"), "bad_due_date"),
];

/// `_q3` of a confidence the reference accepted (`bool` counts as 0 / 1).
fn q3_of(v: &Value) -> Result<Value, Fault> {
    let q = match v {
        Value::Bool(b) => tks_core::numeric::q3_int(i128::from(*b))?,
        Value::Number(n) if !n.is_f64() => tks_core::numeric::q3_int(i128::from(n.as_i64().unwrap_or(0)))?,
        Value::Number(n) => tks_core::numeric::q3(n.as_f64().unwrap_or(0.0))?,
        other => return Err(Fault::invalid_type(format!("q3 of {}", type_name(other)))),
    };
    Ok(json!(i64::try_from(q).unwrap_or(i64::MAX)))
}

fn x_validate_fact(i: &Value) -> Result<Value, Fault> {
    let reg = registry_of(i);
    let default_meta = json!({"date": "2026-03-01", "type": "STT_SUMMARY", "file": "n.md"});
    let meta = i.get("meta").filter(|m| !m.is_null()).unwrap_or(&default_meta);
    let cand = i.get("cand").ok_or_else(|| Fault::missing_key("cand"))?;
    let text = str_of(i, "text")?;
    match extract::validate_fact(cand, &text, meta, &reg) {
        Ok(f) => {
            let mut v = f.to_value();
            if let Some(mv) = v.get_mut("matched_via").and_then(Value::as_object_mut)
                && let Some(c) = mv.remove("confidence").filter(|c| !c.is_null())
            {
                mv.insert("confidence_q3".into(), q3_of(&c)?);
            }
            Ok(json!({"fact": v}))
        }
        Err(Rejection::Rejected(m) | Rejection::BadType(m)) => {
            Ok(json!({"rejected": reason_class(&m, EX_REASONS)}))
        }
        Err(Rejection::Fault(f)) => Err(f),
    }
}

fn x_parse_response(i: &Value) -> Result<Value, Fault> {
    let raw = i.get("raw").ok_or_else(|| Fault::missing_key("raw"))?;
    match extract::parse_response_value(raw) {
        Ok(v) => Ok(json!({"parsed": v})),
        Err(extract::ParseError::NoJsonObject) => Ok(json!({"rejected": "no_json_object"})),
        Err(extract::ParseError::InvalidJson(_)) => Ok(json!({"rejected": "invalid_json"})),
        Err(extract::ParseError::BadType(_)) => Ok(json!({"rejected": "bad_type"})),
    }
}

fn x_surface_in_source(i: &Value) -> Result<Value, Fault> {
    Ok(json!(extract::surface_in_source(
        &str_of(i, "surface")?,
        &str_of(i, "text")?
    )))
}

fn x_extends_wrong_type(i: &Value) -> Result<Value, Fault> {
    let reg = registry_of(i);
    let r = extract::extends_wrong_type(
        &str_of(i, "surface")?,
        &str_of(i, "predicate")?,
        &str_of(i, "endpoint")?,
        &reg,
    )?;
    Ok(r.map_or(
        Value::Null,
        |c| json!({"entity_id": c.entity_id, "reason": c.reason()}),
    ))
}

fn x_fact_key_ids(i: &Value) -> Result<Value, Fault> {
    let (fact_id, claim_key) =
        extract::fact_key_ids(i.get("fact").ok_or_else(|| Fault::missing_key("fact"))?)?;
    Ok(json!({"fact_id": fact_id, "claim_key": claim_key}))
}

fn x_type_conflicts(i: &Value) -> Result<Value, Fault> {
    let reg = registry_of(i);
    let opt = |k: &str| i.get(k).and_then(Value::as_str);
    let found = extract::type_conflicts(
        &str_of(i, "predicate")?,
        opt("subject_id"),
        opt("object_id"),
        &reg,
    )?;
    Ok(Value::Array(found.iter().map(|c| json!(c.reason())).collect()))
}

fn cm_valid_date(i: &Value) -> Result<Value, Fault> {
    Ok(json!(commitments::valid_date(
        i.get("s").ok_or_else(|| Fault::missing_key("s"))?
    )))
}

fn cm_validate_record(i: &Value) -> Result<Value, Fault> {
    let reg = registry_of(i);
    let rec = i.get("rec").ok_or_else(|| Fault::missing_key("rec"))?;
    let text = str_of(i, "text")?;
    let meta = i.get("meta").ok_or_else(|| Fault::missing_key("meta"))?;
    let scope = i.get("scope_text").and_then(Value::as_str);
    let header = i.get("header_text").and_then(Value::as_str).unwrap_or("");
    match commitments::validate_record(rec, &text, meta, &reg, scope, header) {
        Ok(r) => {
            let mut v = r.to_value();
            if let Some(m) = v.as_object_mut() {
                m.insert("due_basis".into(), r.due_basis.clone().unwrap_or(Value::Null));
            }
            Ok(v)
        }
        Err(Rejection::Rejected(m) | Rejection::BadType(m)) => {
            Ok(json!({"rejected": reason_class(&m, CM_REASONS)}))
        }
        Err(Rejection::Fault(f)) => Err(f),
    }
}

/// `adapters2._unmark`: the case files write a lone surrogate as `U+FDD0 "lone:" <4 hex digits>`; this crate carries it as the
/// plane-15 marker character of `tks_textnorm::lone`.
fn unmark(v: &Value) -> Value {
    const LONE: &str = "\u{fdd0}lone:";
    match v {
        Value::String(s) if s.contains(LONE) => {
            let mut out = String::new();
            let mut rest = s.as_str();
            while let Some(a) = rest.find(LONE) {
                out.push_str(&rest[..a]);
                let tail = &rest[a + LONE.len()..];
                let code = tail.get(..4).and_then(|h| u16::from_str_radix(h, 16).ok());
                match code.and_then(tks_textnorm::lone::lone_marker) {
                    Some(c) => out.push(c),
                    None => out.push_str(&rest[a..a + LONE.len()]),
                }
                rest = if code.is_some() { &tail[4..] } else { tail };
            }
            out.push_str(rest);
            Value::String(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(unmark).collect()),
        Value::Object(m) => Value::Object(m.iter().map(|(k, x)| (k.clone(), unmark(x))).collect()),
        other => other.clone(),
    }
}

fn cm_validate_entities(i: &Value) -> Result<Value, Fault> {
    let i = &unmark(i);
    let text = str_of(i, "text")?;
    let mut why = Vec::new();
    let Ok((kept, dropped)) = commitments::validate_entities_why(i.get("entities"), &text, &mut why) else {
        return Ok(json!({"rejected": "bad_type"}));
    };
    let mut m = Map::new();
    m.insert("kept".into(), Value::Array(kept));
    m.insert("dropped".into(), json!(dropped));
    if i.get("with_reasons").is_some_and(|v| v == &Value::Bool(true)) {
        let reasons: Vec<Value> = why
            .iter()
            .map(|d| json!({"index": d.index, "reason": d.reason}))
            .collect();
        m.insert("reasons".into(), Value::Array(reasons));
    }
    Ok(Value::Object(m))
}

// --------------------------------------------------------------------------------------------- owner rule probes

fn strings_of(i: &Value, key: &str) -> Result<Vec<String>, Fault> {
    match i.get(key) {
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| Fault::invalid_type(format!("{key}: expected str items")))
            })
            .collect(),
        Some(other) => Err(Fault::invalid_type(format!(
            "{key}: expected list, got {}",
            type_name(other)
        ))),
        None => Err(Fault::missing_key(key.to_string())),
    }
}

fn has_registry(i: &Value) -> bool {
    i.get("registry").is_some_and(|r| !r.is_null())
}

fn or_tokens(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tks_owner_rule::tokens(&str_of(i, "s")?)))
}

fn or_split(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tks_owner_rule::split_owner(&str_of(i, "s")?)))
}

fn or_header(i: &Value) -> Result<Value, Fault> {
    let meta_text = i.get("meta_text").and_then(Value::as_str).unwrap_or("");
    let max = i
        .get("max_lines")
        .and_then(Value::as_u64)
        .map_or(40, |n| usize::try_from(n).unwrap_or(usize::MAX));
    Ok(json!(tks_owner_rule::metadata_header_text(
        &str_of(i, "text")?,
        meta_text,
        max
    )))
}

fn or_supported(i: &Value) -> Result<Value, Fault> {
    let reg = registry_of(i);
    let header = i.get("header_text").and_then(Value::as_str).unwrap_or("");
    let r: Option<&dyn tks_ontology::EntityRegistry> = if has_registry(i) { Some(&reg) } else { None };
    Ok(json!(tks_owner_rule::owner_supported(
        &str_of(i, "owner")?,
        &str_of(i, "scope_text")?,
        header,
        r
    )))
}

fn of_fix_key(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tks_owner_rule::fix_key(
        i.get("rec").ok_or_else(|| Fault::missing_key("rec"))?
    )?))
}

fn of_overlap(i: &Value) -> Result<Value, Fault> {
    let (a, b) = (strings_of(i, "a")?, strings_of(i, "b")?);
    Ok(json!(tks_owner_rule::overlap(&a, &b)))
}

fn of_same_person(i: &Value) -> Result<Value, Fault> {
    let reg = registry_of(i);
    let r: Option<&dyn tks_ontology::EntityRegistry> = if has_registry(i) { Some(&reg) } else { None };
    Ok(json!(tks_owner_rule::same_person(
        &str_of(i, "a")?,
        &str_of(i, "b")?,
        r
    )))
}

fn of_due_iso(i: &Value) -> Result<Value, Fault> {
    // D53: a due or document date that is not a string is unresolved (null), like every input the function cannot read
    let (Some(Value::String(due)), Some(Value::String(doc_date))) = (i.get("due"), i.get("doc_date")) else {
        return Ok(Value::Null);
    };
    Ok(json!(tks_owner_rule::due_iso(due, doc_date)))
}

fn of_apply_sidecar(i: &Value) -> Result<Value, Fault> {
    let mut records = match i.get("records") {
        Some(Value::Array(a)) => a.clone(),
        _ => return Err(Fault::missing_key("records")),
    };
    let fixes = match i.get("fixes") {
        Some(Value::Array(a)) => a.clone(),
        _ => return Err(Fault::missing_key("fixes")),
    };
    let c = tks_owner_rule::apply_sidecar(&mut records, &fixes)?;
    Ok(
        json!({"records": records, "counts": {"layout": c.layout, "unverified": c.unverified,
        "owner_not_in_chunk": c.owner_not_in_chunk, "unmatched": c.unmatched}}),
    )
}

fn of_audit(i: &Value) -> Result<Value, Fault> {
    let rows = match i.get("rows") {
        Some(Value::Array(a)) => a.clone(),
        _ => return Err(Fault::missing_key("rows")),
    };
    Ok(json!(tks_owner_rule::audit_markdown(
        &rows,
        i.get("dry").is_some_and(|d| d == &json!(true))
    )))
}
