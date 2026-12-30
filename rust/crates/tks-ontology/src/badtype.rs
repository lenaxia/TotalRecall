//! `BadType`: the issue code `BAD_TYPE` of the reference (`tks/ontology.py`, decision D54).
//!
//! A model answer can hold any JSON value anywhere. A value of the wrong JSON type (not a string / list / object / number where one
//! is required) or a string that is not valid Unicode text (a lone surrogate, carried as a marker character, see
//! [`tks_textnorm::lone`]) rejects THAT item with `BAD_TYPE`; the message names the field and the JSON type and NEVER holds the
//! value (a value can be arbitrarily large).

use crate::py_repr;
use serde_json::{Map, Value};
use tks_textnorm::lone::utf8_ok;

/// A rejection with the issue code `BAD_TYPE` (a `ValidationError` of the reference).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadType {
    pub message: String,
}

impl BadType {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for BadType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for BadType {}

pub use tks_core::pyval::json_type;

/// `bad_type(field, expected, value)`: `bad type: <field> must be <expected>, got <json type>`.
#[must_use]
pub fn bad_type(field: &str, expected: &str, value: &Value) -> BadType {
    BadType::new(format!(
        "bad type: {field} must be {expected}, got {}",
        json_type(value)
    ))
}

/// `text_ok(field, s)`: a lone surrogate cannot be stored.
pub fn text_ok(field: &str, s: &str) -> Result<(), BadType> {
    if utf8_ok(s) {
        Ok(())
    } else {
        Err(BadType::new(format!(
            "bad type: {field} is not valid Unicode text (lone surrogate)"
        )))
    }
}

/// `show(v)`: how a value is quoted in a message: `repr` of a string (cut to 60 characters), `None` / `True` / `False`, else the JSON
/// type in angle brackets.
#[must_use]
pub fn show(v: &Value) -> String {
    match v {
        Value::String(s) => {
            let cut: String = s.chars().take(60).collect();
            let r = py_repr(&cut);
            if s.chars().count() <= 60 {
                r
            } else {
                let mut r = r;
                r.pop();
                r.push_str("...'");
                r
            }
        }
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        other => format!("<{}>", json_type(other)),
    }
}

/// `want_str(d, key, label)`: `d[key]` when it is a string of valid text, `None` when absent or null; anything else is `BadType`.
pub fn want_str<'a>(
    d: &'a Map<String, Value>,
    key: &str,
    label: Option<&str>,
) -> Result<Option<&'a str>, BadType> {
    match d.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            text_ok(label.unwrap_or(key), s)?;
            Ok(Some(s))
        }
        Some(other) => Err(bad_type(label.unwrap_or(key), "a string", other)),
    }
}

/// `want_str_list(d, key, label)`: `d[key]` as a list of strings; absent or null is empty; a non-list or an item that is not a string
/// is `BadType`.
pub fn want_str_list<'a>(
    d: &'a Map<String, Value>,
    key: &str,
    label: Option<&str>,
) -> Result<Vec<&'a str>, BadType> {
    let label = label.unwrap_or(key);
    match d.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) => {
            let mut out = Vec::with_capacity(a.len());
            for (i, x) in a.iter().enumerate() {
                let Value::String(s) = x else {
                    return Err(bad_type(&format!("{label}[{i}]"), "a string", x));
                };
                text_ok(&format!("{label}[{i}]"), s)?;
                out.push(s.as_str());
            }
            Ok(out)
        }
        Some(other) => Err(bad_type(label, "a list of strings", other)),
    }
}

pub use tks_core::pyval::truthy;
