//! rustH adapters of the pure functions: `triage.*` (`tks_triage::text`) and `autopromote.*` (`tks_autopromote::pure`).
//! The shape of every input and output is the Python adapter in `conformance/runner/adapters2.py` (`tr_*`, `ap_*`).
//! `triage.person_shape` is registered by `adapters_b` (the matcher owns it).
//!
//! Two probe functions without a case file serve the differential (`conformance/runner/rust/fuzz_hx.py`):
//! `triage.pack_text_parts` (the text of `pack_text` for a group whose first evidence is given) and `autopromote.scan_lines`
//! is not needed: `autopromote.scan_text` covers the scanner whole.

// every adapter has the fixed signature `fn(&Value) -> Result<Value, Fault>`, also those that cannot fail
#![allow(clippy::unnecessary_wraps)]

use serde_json::{Map, Value, json};
use tks_autopromote::pure as ap;
use tks_core::{Fault, FaultKind};
use tks_triage::text as tr;

pub type Adapter = fn(&Value) -> Result<Value, Fault>;

/// `(function id, adapter)` of every function of this file.
pub const ADAPTERS: &[(&str, Adapter)] = &[
    ("triage.parse_answer", t_parse_answer),
    ("triage.answer_text", t_answer_text),
    ("triage.slugify", t_slugify),
    ("triage.canon_type", t_canon_type),
    ("triage.key_of", t_key_of),
    ("triage.cid_of", t_cid_of),
    ("triage.parse_markdown", t_parse_markdown),
    ("triage.format_counts", t_format_counts),
    ("triage.attach_external", t_attach_external),
    ("triage.pack_text", t_pack_text),
    ("triage.pack_text_parts", t_pack_text_parts),
    ("autopromote.scan_text", a_scan_text),
    ("autopromote.initials_ok", a_initials_ok),
    ("autopromote.expansions_equivalent", a_expansions_equivalent),
    ("autopromote.looks_acronym", a_looks_acronym),
    ("autopromote.kind_from_definition", a_kind_from_definition),
    ("autopromote.clean_phrase", a_clean_phrase),
    ("autopromote.clean_term", a_clean_term),
    ("autopromote.stem", a_stem),
    ("autopromote.nkey", a_nkey),
    ("autopromote.fidelity_factor", a_fidelity_factor),
    ("autopromote.confidence", a_confidence),
];

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    ADAPTERS.iter().find(|(f, _)| *f == function).map(|(_, a)| *a)
}

// --------------------------------------------------------------------------------------------- input decoding

use tks_core::pyval::py_type_name as type_name;

fn bad_type(key: &str, want: &str, got: &Value) -> Fault {
    Fault::invalid_type(format!("{key}: expected {want}, got {}", type_name(got)))
}

/// `i[key]`: absent is `missing_key`.
fn req<'a>(i: &'a Value, key: &str) -> Result<&'a Value, Fault> {
    i.get(key)
        .ok_or_else(|| Fault::new(FaultKind::MissingKey, format!("'{key}'")))
}

/// `i[key]` that must be a string.
fn req_str(i: &Value, key: &str) -> Result<String, Fault> {
    match req(i, key)? {
        Value::String(s) => Ok(s.clone()),
        other => Err(bad_type(key, "str", other)),
    }
}

/// `x or ""` where `x` is then used as a string: a falsy value is `""`, another non-string is an `AttributeError` (kind `other`).
fn text_or_empty(v: Option<&Value>) -> Result<String, Fault> {
    match v {
        None => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(other) if !tr::truthy(other) => Ok(String::new()),
        Some(other) => Err(Fault::new(
            FaultKind::Other,
            format!("'{}' object has no attribute 'strip'", type_name(other)),
        )),
    }
}

fn q3_value(x: f64) -> Result<Value, Fault> {
    Ok(json!(
        i64::try_from(tks_core::numeric::q3(x)?).map_err(|_| Fault::out_of_range("score"))?
    ))
}

fn opt_str(s: Option<&str>) -> Value {
    s.map_or(Value::Null, |s| json!(s))
}

// --------------------------------------------------------------------------------------------- triage

fn fault_value(r: Result<Option<Value>, Fault>) -> Result<Value, Fault> {
    r.map(|o| o.unwrap_or(Value::Null))
}

fn t_parse_answer(i: &Value) -> Result<Value, Fault> {
    let text = text_or_empty(Some(req(i, "text")?))?;
    fault_value(tr::parse_answer(&text))
}

fn t_answer_text(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tr::answer_text(req(i, "d")?)?))
}

fn t_slugify(i: &Value) -> Result<Value, Fault> {
    let s = text_or_empty(Some(req(i, "s")?))?;
    Ok(json!(tr::slugify(&s)))
}

fn t_canon_type(i: &Value) -> Result<Value, Fault> {
    let t = text_or_empty(i.get("t"))?;
    Ok(opt_str(tr::canon_type(Some(&t)).as_deref()))
}

fn t_key_of(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tr::key_of(&req_str(i, "s")?)))
}

fn t_cid_of(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tr::cid_of(&req_str(i, "s")?)))
}

fn t_parse_markdown(i: &Value) -> Result<Value, Fault> {
    let text = req_str(i, "text")?;
    let p = tr::parse_markdown(&text);
    let blocks: Vec<Value> = p
        .blocks
        .iter()
        .map(|b| json!({"title": b.title, "fields": b.fields.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>()}))
        .collect();
    Ok(json!({"preamble": p.preamble, "blocks": blocks, "roundtrip": tr::render_markdown(&p) == text}))
}

fn counts_of(v: &Value, side: &str) -> Result<tr::Counts, Fault> {
    let field = |k: &str| -> Result<i64, Fault> {
        match req(v, k)? {
            Value::Number(n) if !n.is_f64() => n
                .as_i64()
                .ok_or_else(|| Fault::out_of_range(format!("{side}.{k}"))),
            other => Err(bad_type(&format!("{side}.{k}"), "int", other)),
        }
    };
    Ok(tr::Counts {
        open_clarifications: field("open_clarifications")?,
        staged_open: field("staged_open")?,
        owners_unresolved: field("owners_unresolved")?,
    })
}

fn int_of(v: &Value, key: &str) -> Result<i64, Fault> {
    match v {
        Value::Number(n) if !n.is_f64() => n.as_i64().ok_or_else(|| Fault::out_of_range(key.to_string())),
        Value::Bool(b) => Ok(i64::from(*b)),
        other => Err(bad_type(key, "int", other)),
    }
}

fn t_format_counts(i: &Value) -> Result<Value, Fault> {
    let (before, after) = (req(i, "before")?, req(i, "after")?);
    let promoted = int_of(req(i, "promoted")?, "promoted")?;
    let owners = int_of(req(i, "owners")?, "owners")?;
    let subjects = i.get("subjects").map_or(Ok(0), |v| int_of(v, "subjects"))?;
    Ok(json!(tr::format_counts(
        &counts_of(before, "before")?,
        &counts_of(after, "after")?,
        promoted,
        owners,
        subjects
    )))
}

fn t_attach_external(i: &Value) -> Result<Value, Fault> {
    let d = match req(i, "d")? {
        Value::Object(o) => o.clone(),
        other => return Err(bad_type("d", "dict", other)),
    };
    let answer = match i.get("answer") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.as_str()),
        Some(other) if !tr::truthy(other) => None,
        Some(other) => {
            return Err(Fault::new(
                FaultKind::Other,
                format!("'{}' object has no attribute 'strip'", type_name(other)),
            ));
        }
    };
    let out: Map<String, Value> = tr::attach_external(d, answer, i.get("ext"))?;
    Ok(Value::Object(out))
}

/// The synthetic group of `adapters2.py::tr_pack_text_limits` always lacks `keys`: `pick_evidence` raises `KeyError('keys')`
/// after the checks that building the group makes.
fn t_pack_text(i: &Value) -> Result<Value, Fault> {
    for k in ["owners", "subjects"] {
        if let Some(v) = i.get(k) {
            int_of(v, k)?;
        }
    }
    match req(i, "members")? {
        Value::Array(m) if m.is_empty() => Err(Fault::out_of_range("list index out of range")),
        Value::Array(_) => Err(Fault::new(FaultKind::MissingKey, "'keys'")),
        other => Err(bad_type("members", "list", other)),
    }
}

/// Probe: `pack_text` of a group given as `{members, type_guess?, docs?, facts_alone?, owners?, subjects?, evidence?: [{quote, source?}]}`.
fn t_pack_text_parts(i: &Value) -> Result<Value, Fault> {
    let members: Vec<String> = match req(i, "members")? {
        Value::Array(m) => m.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect(),
        other => return Err(bad_type("members", "list", other)),
    };
    let type_guess = i.get("type_guess").and_then(Value::as_str).unwrap_or("unknown");
    let docs = i.get("docs").and_then(Value::as_array).map_or(1, |d| {
        d.iter()
            .filter_map(Value::as_str)
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    });
    let facts_alone = i.get("facts_alone").map_or(Ok(0), |v| int_of(v, "facts_alone"))?;
    let count = |k: &str| -> Result<usize, Fault> {
        Ok(usize::try_from(i.get(k).map_or(Ok(0), |v| int_of(v, k))?.max(0)).unwrap_or(0))
    };
    let first = i
        .get("evidence")
        .and_then(Value::as_array)
        .and_then(|e| e.first());
    let quote = first.and_then(|e| e.get("quote")).and_then(Value::as_str);
    let no_surface = first.and_then(|e| e.get("source")).and_then(Value::as_str) == Some(tr::NO_SURFACE);
    let title = tr::title_of(&members);
    Ok(json!(tr::pack_text(&tr::PackParts {
        title: &title,
        type_guess,
        docs,
        facts_alone,
        owners: count("owners")?,
        subjects: count("subjects")?,
        evidence: quote.map(|quote| tr::PackEvidence { quote, no_surface }),
    })))
}

// --------------------------------------------------------------------------------------------- autopromote

fn a_scan_text(i: &Value) -> Result<Value, Fault> {
    let hits = ap::scan_text(&req_str(i, "text")?);
    hits.iter()
        .map(|h| {
            Ok(json!({"term": h.term, "term_norm": h.term_norm, "expansion": h.expansion, "definition": h.definition,
                      "pattern": h.pattern, "strength_q3": q3_value(h.strength)?, "start": h.start, "end": h.end, "quote": h.quote,
                      "kind_guess": h.kind_guess, "consistent": h.consistent, "reverse": h.reverse}))
        })
        .collect::<Result<Vec<_>, Fault>>()
        .map(Value::Array)
}

fn a_initials_ok(i: &Value) -> Result<Value, Fault> {
    Ok(json!(ap::initials_ok(
        &req_str(i, "acr")?,
        &req_str(i, "phrase")?
    )))
}

fn a_expansions_equivalent(i: &Value) -> Result<Value, Fault> {
    Ok(json!(ap::expansions_equivalent(
        &req_str(i, "a")?,
        &req_str(i, "b")?
    )))
}

fn a_looks_acronym(i: &Value) -> Result<Value, Fault> {
    Ok(json!(ap::looks_acronym(&req_str(i, "s")?)))
}

fn a_kind_from_definition(i: &Value) -> Result<Value, Fault> {
    Ok(opt_str(ap::kind_from_definition(&req_str(i, "defn")?)))
}

fn a_clean_phrase(i: &Value) -> Result<Value, Fault> {
    Ok(json!(ap::clean_phrase(&req_str(i, "s")?)))
}

fn a_clean_term(i: &Value) -> Result<Value, Fault> {
    Ok(json!(ap::clean_term(&req_str(i, "s")?)))
}

fn a_stem(i: &Value) -> Result<Value, Fault> {
    Ok(json!(ap::stem(&req_str(i, "t")?)))
}

fn a_nkey(i: &Value) -> Result<Value, Fault> {
    Ok(json!(ap::nkey(&req_str(i, "s")?)))
}

/// `x` used as a dict key: a list or a dict is unhashable (`TypeError`), anything else is an ordinary key.
fn hashable_str(v: Option<&Value>, key: &str) -> Result<Option<String>, Fault> {
    match v {
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(o @ (Value::Array(_) | Value::Object(_))) => Err(Fault::invalid_type(format!(
            "unhashable type: '{}' ({key})",
            type_name(o)
        ))),
        _ => Ok(None),
    }
}

fn a_fidelity_factor(i: &Value) -> Result<Value, Fault> {
    // `ev.get("fidelity") or meta.get("type")`, then `FIDELITY_FACTOR.get(ftype, DEFAULT)`
    let fid = i.get("fidelity").filter(|v| tr::truthy(v));
    let ftype = match fid {
        Some(v) => hashable_str(Some(v), "fidelity")?,
        None => hashable_str(i.get("meta_type"), "meta_type")?,
    };
    q3_value(ap::fidelity_of(ftype.as_deref()))
}

fn num_of(v: &Value, key: &str) -> Result<f64, Fault> {
    match v {
        Value::Number(n) => n.as_f64().ok_or_else(|| Fault::out_of_range(key.to_string())),
        Value::Bool(b) => Ok(f64::from(u8::from(*b))),
        other => Err(bad_type(key, "number", other)),
    }
}

fn a_confidence(i: &Value) -> Result<Value, Fault> {
    let fidelity = hashable_str(i.get("fidelity"), "fidelity")?;
    let inconsistent = i.get("inconsistent").is_some_and(tr::truthy);
    let match_score = i
        .get("match_score")
        .map_or(Ok(1.0), |v| num_of(v, "match_score"))?;
    let type_mismatch = i.get("type_mismatch").is_some_and(tr::truthy);
    let docs = i.get("docs").map_or(Ok(1.0), |v| num_of(v, "docs"))?;
    let strength = num_of(req(i, "strength")?, "strength")?;
    let out = ap::confidence(&ap::ConfidenceIn {
        strength,
        fidelity: fidelity.as_deref(),
        inconsistent,
        match_score,
        type_mismatch,
        docs,
    })?;
    Ok(json!({
        "confidence_q3": q3_value(out.confidence)?,
        "bonus_q3": q3_value(out.bonus)?,
        "match_factor_q3": q3_value(out.match_factor)?,
        "alias_ok": out.alias_ok,
        "new_ok": out.new_ok,
    }))
}
