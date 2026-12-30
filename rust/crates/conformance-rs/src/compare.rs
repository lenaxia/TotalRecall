//! Comparison rules of `conformance/README.md` ("Comparison rules"), as implemented by `conformance/runner/compare.py`.
//!
//! * objects unordered, arrays ordered, strings exact (code point equality, no normalisation), integers and booleans exact,
//!   `null` only with `null`; an integer and a float compare numerically (as Python's `==` does), a bool is never a number;
//! * keys listed in `compare.ignore_keys` / `compare.informational` (and always `score_ref`) are removed on both sides;
//! * an expected error compares the error `kind` only; a result never matches an error.

use serde_json::{Map, Value};
use std::collections::BTreeSet;

/// Remove `ignore` keys at every depth.
pub fn prune(v: &Value, ignore: &BTreeSet<String>) -> Value {
    match v {
        Value::Object(m) => {
            let mut out = Map::new();
            for (k, x) in m {
                if !ignore.contains(k) {
                    out.insert(k.clone(), prune(x, ignore));
                }
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| prune(x, ignore)).collect()),
        other => other.clone(),
    }
}

fn num_eq(a: &serde_json::Number, b: &serde_json::Number) -> bool {
    match (a.as_i64(), b.as_i64(), a.as_u64(), b.as_u64()) {
        (Some(x), Some(y), _, _) => x == y,
        (_, _, Some(x), Some(y)) => x == y,
        (Some(_), None, _, Some(_)) | (None, Some(_), Some(_), _) => false, // negative vs big positive
        _ => a.as_f64() == b.as_f64(),
    }
}

fn kind(v: &Value) -> u8 {
    match v {
        Value::Null => 0,
        Value::Bool(_) => 1,
        Value::Number(_) => 2,
        Value::String(_) => 3,
        Value::Array(_) => 4,
        Value::Object(_) => 5,
    }
}

/// First difference between expected `a` and actual `b` as `(path, expected, actual)`.
pub fn first_diff(a: &Value, b: &Value, path: &str) -> Option<(String, Value, Value)> {
    if kind(a) != kind(b) {
        return Some((path.to_string(), a.clone(), b.clone()));
    }
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let keys: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
            for k in keys {
                match (x.get(k), y.get(k)) {
                    (None, Some(bv)) => {
                        return Some((
                            format!("{path}.{k}"),
                            Value::String("<absent>".into()),
                            bv.clone(),
                        ));
                    }
                    (Some(av), None) => {
                        return Some((
                            format!("{path}.{k}"),
                            av.clone(),
                            Value::String("<absent>".into()),
                        ));
                    }
                    (Some(av), Some(bv)) => {
                        if let Some(d) = first_diff(av, bv, &format!("{path}.{k}")) {
                            return Some(d);
                        }
                    }
                    (None, None) => {}
                }
            }
            None
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Some((
                    format!("{path}.length"),
                    Value::from(x.len()),
                    Value::from(y.len()),
                ));
            }
            for (i, (av, bv)) in x.iter().zip(y).enumerate() {
                if let Some(d) = first_diff(av, bv, &format!("{path}[{i}]")) {
                    return Some(d);
                }
            }
            None
        }
        (Value::Number(x), Value::Number(y)) => {
            (!num_eq(x, y)).then(|| (path.to_string(), a.clone(), b.clone()))
        }
        _ => (a != b).then(|| (path.to_string(), a.clone(), b.clone())),
    }
}

fn short(v: &Value) -> String {
    let s = tks_core::ids::canonical_json(v);
    if s.chars().count() <= 300 {
        s
    } else {
        format!("{}...", s.chars().take(300).collect::<String>())
    }
}

/// `actual` is `{"result": ...}` or `{"error": {"kind": ...}}`. Returns `Ok(())` or the diff text.
pub fn compare_case(case: &Value, actual: &Value) -> Result<(), String> {
    let exp = &case["expected"];
    let exp_err = exp.get("error").is_some();
    let act_err = actual.get("error").is_some();
    if exp_err != act_err {
        return Err(format!(
            "expected {}, got {}: {}",
            if exp_err { "an error" } else { "a result" },
            if act_err { "an error" } else { "a result" },
            short(actual)
        ));
    }
    if exp_err {
        let (ek, ak) = (
            exp["error"]["kind"].as_str().unwrap_or(""),
            actual["error"]["kind"].as_str().unwrap_or(""),
        );
        if ek != ak {
            return Err(format!(
                "error kind: expected {ek:?}, got {ak:?} ({})",
                actual["error"]["message"].as_str().unwrap_or("")
            ));
        }
        return Ok(());
    }
    let mut ignore: BTreeSet<String> = BTreeSet::from(["score_ref".to_string()]);
    for key in ["ignore_keys", "informational"] {
        if let Some(a) = case["compare"][key].as_array() {
            ignore.extend(a.iter().filter_map(|x| x.as_str().map(str::to_string)));
        }
    }
    match first_diff(
        &prune(&exp["result"], &ignore),
        &prune(&actual["result"], &ignore),
        "$",
    ) {
        None => Ok(()),
        Some((path, e, a)) => Err(format!("at {path}: expected {}, got {}", short(&e), short(&a))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numbers_and_types() {
        assert!(first_diff(&json!(1), &json!(1.0), "$").is_none());
        assert!(first_diff(&json!(true), &json!(1), "$").is_some());
        assert!(first_diff(&json!(null), &json!(0), "$").is_some());
        assert!(first_diff(&json!(-1), &json!(u64::MAX), "$").is_some());
        assert_eq!(
            first_diff(&json!({"a": [1, 2]}), &json!({"a": [1, 3]}), "$")
                .unwrap()
                .0,
            "$.a[1]"
        );
        assert_eq!(
            first_diff(&json!([1]), &json!([1, 2]), "$").unwrap().0,
            "$.length"
        );
    }

    #[test]
    fn errors_compare_kind_only() {
        let case = json!({"expected": {"error": {"kind": "out_of_range", "message": "x"}}});
        assert!(
            compare_case(
                &case,
                &json!({"error": {"kind": "out_of_range", "message": "other words"}})
            )
            .is_ok()
        );
        assert!(compare_case(&case, &json!({"error": {"kind": "invalid_value"}})).is_err());
        assert!(compare_case(&case, &json!({"result": 1})).is_err());
    }

    #[test]
    fn ignore_keys() {
        let case =
            json!({"expected": {"result": {"a": 1, "score_ref": 0.5}}, "compare": {"ignore_keys": ["b"]}});
        assert!(compare_case(&case, &json!({"result": {"a": 1, "b": 2, "score_ref": 0.6}})).is_ok());
    }
}
