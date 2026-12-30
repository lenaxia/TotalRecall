//! `tks/shapes.py`: the shape check of the items that travel between the multi-pass steps (reconcile, derive, owner repair).
//!
//! A model answer is validated when it is submitted, but the stored files are plain JSON that a person or an older version may
//! have edited. [`problem`] answers "can this item be read at all": an object whose text fields are strings (or null), whose
//! `provenance` is an object (row 43, D90), whose `sources` is a list of strings and whose `qualifiers` is an object of strings.
//! An item that fails is DROPPED AND COUNTED by the caller, never an exception.

use serde_json::Value;
use tks_ontology::json_type;
use tks_textnorm::lone::utf8_ok;

pub const RECORD_TEXT: [&str; 10] = [
    "kind",
    "text",
    "owner",
    "subject",
    "due",
    "due_raw",
    "date_direction",
    "status",
    "quote",
    "owner_dropped",
];
pub const FACT_TEXT: [&str; 18] = [
    "subject",
    "predicate",
    "object",
    "object_kind",
    "object_raw",
    "valid_from",
    "valid_from_raw",
    "date_direction",
    "time_resolution",
    "assertion_mode",
    "supersedes",
    "subject_type_guess",
    "object_type_guess",
    "quote",
    "derived_from",
    "rule",
    "derive_rule",
    "stage_reason",
];
pub const ENTITY_TEXT: [&str; 3] = ["surface", "type_guess", "quote"];
pub const TERM_TEXT: [&str; 6] = [
    "term",
    "kind_guess",
    "definition",
    "definition_form",
    "expansion",
    "quote",
];

/// `None` when `item` can be read as a `kind` (`record` | `fact` | `entity`), else the reason (`BAD_TYPE` wording).
#[must_use]
pub fn problem(item: &Value, kind: &str) -> Option<String> {
    let Some(m) = item.as_object() else {
        return Some(format!("{kind} is not an object"));
    };
    let fields: &[&str] = match kind {
        "record" => &RECORD_TEXT,
        "fact" => &FACT_TEXT,
        _ => &ENTITY_TEXT,
    };
    for k in fields {
        match m.get(*k) {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) => {
                if !utf8_ok(s) {
                    return Some(format!(
                        "bad type: {k} is not valid Unicode text (lone surrogate)"
                    ));
                }
            }
            Some(v) => return Some(format!("bad type: {k} must be a string, got {}", json_type(v))),
        }
    }
    match m.get("provenance") {
        None | Some(Value::Null | Value::Object(_)) => {}
        Some(v) => {
            return Some(format!(
                "bad type: provenance must be an object, got {}",
                json_type(v)
            ));
        }
    }
    match m.get("sources") {
        None | Some(Value::Null) => {}
        Some(Value::Array(a)) if a.iter().all(|s| s.as_str().is_some_and(utf8_ok)) => {}
        Some(_) => return Some("bad type: sources must be a list of strings".to_string()),
    }
    if kind == "fact"
        && let Some(q) = m.get("qualifiers")
    {
        let falsy = match q {
            Value::Null => true,
            Value::Bool(b) => !b,
            Value::Number(n) => n.as_f64() == Some(0.0),
            Value::String(s) => s.is_empty(),
            Value::Array(a) => a.is_empty(),
            Value::Object(o) => o.is_empty(),
        };
        if !falsy {
            let ok = q.as_object().is_some_and(|o| {
                o.iter()
                    .all(|(a, b)| utf8_ok(a) && b.as_str().is_some_and(utf8_ok))
            });
            if !ok {
                return Some("bad type: qualifiers must be an object of string -> string".to_string());
            }
        }
    }
    None
}

/// `None` when `t` can be read as a stored term entry (an object whose text fields are strings or null and whose `term` is text).
#[must_use]
pub fn term_problem(t: &Value) -> Option<String> {
    let Some(m) = t.as_object() else {
        return Some("term is not an object".to_string());
    };
    for k in TERM_TEXT {
        match m.get(k) {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) if utf8_ok(s) => {}
            Some(_) => return Some(format!("bad type: {k} must be a string")),
        }
    }
    let term_ok = m
        .get("term")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim_matches(tks_textnorm::is_py_space).is_empty());
    if !term_ok {
        return Some("bad type: term must be text".to_string());
    }
    None
}

/// `resp[key]` as a list; a stored answer that is not an object, or a key that is not a list, holds nothing.
#[must_use]
pub fn listed<'a>(resp: &'a Value, key: &str) -> &'a [Value] {
    resp.get(key).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// `(position, item)` of the items of a stored list that can be read; terms use [`term_problem`]. The position is the original
/// one, so labels like `F2` / `R3` stay what the prompt showed.
pub fn readable<'a>(items: &'a [Value], kind: &'a str) -> impl Iterator<Item = (usize, &'a Value)> {
    items.iter().enumerate().filter(move |(_, it)| {
        if kind == "term" {
            term_problem(it).is_none()
        } else {
            problem(it, kind).is_none()
        }
    })
}
