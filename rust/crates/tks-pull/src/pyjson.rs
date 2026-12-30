//! Python value semantics over `serde_json::Value` (`str(x)`, truthiness, `str(d.get(k) or "")`) and the `json.dumps` shapes the
//! Level-2 tools write (through `tks-pyjson`).

use serde_json::Value;
use tks_core::pyjson::Dumps;
use tks_core::pyval::py_float_repr;

/// `json.dumps(v, sort_keys=True)`.
#[must_use]
pub fn sorted() -> Dumps {
    Dumps::default().sorted(true)
}

/// `json.dumps(v, indent=1, sort_keys=True)`.
#[must_use]
pub fn indent1_sorted() -> Dumps {
    Dumps::default().indent(1).sorted(true)
}

/// `json.dumps(v)`.
#[must_use]
pub fn dumps(v: &Value) -> String {
    Dumps::default().dumps(v)
}

/// `str(x)` of a JSON value as Python prints it (`None`, `True`, a string as itself).
#[must_use]
pub fn py_str(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::String(s) => s.clone(),
        Value::Number(n) => {
            if n.is_f64() {
                py_float_repr(n.as_f64().unwrap_or(0.0))
            } else {
                n.to_string()
            }
        }
        other => other.to_string(),
    }
}

pub use tks_core::pyval::truthy;

/// `str(d.get(k) or "")`.
#[must_use]
pub fn str_or_empty(v: Option<&Value>) -> String {
    match v {
        Some(x) if truthy(x) => py_str(x),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shapes() {
        let v = json!({"b": [1, 2.0], "a": "é"});
        assert_eq!(dumps(&v), r#"{"b": [1, 2.0], "a": "\u00e9"}"#);
        assert_eq!(
            indent1_sorted().dumps(&v),
            "{\n \"a\": \"\\u00e9\",\n \"b\": [\n  1,\n  2.0\n ]\n}"
        );
        assert_eq!(py_str(&json!(null)), "None");
        assert!(!truthy(&json!({})));
    }
}
