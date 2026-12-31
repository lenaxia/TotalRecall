//! Small Python-semantics helpers shared by the validators (`str.strip`, `round`, `\d`, `repr` of ints, bad-text detection).

use serde_json::Value;
use tks_ontology::json_type;
use tks_textnorm::{is_py_space, lone::utf8_ok};
use unicode_general_category::{GeneralCategory, get_general_category};

/// `str.strip()`: the Python whitespace set, both ends.
#[must_use]
pub fn py_strip(s: &str) -> &str {
    s.trim_matches(is_py_space)
}

/// `round(x)` (banker's rounding) of a non-negative number.
#[must_use]
#[allow(clippy::cast_possible_truncation)] // the arguments are small non-negative paragraph counts
pub fn round_half_even(x: f64) -> i64 {
    let f = x.floor();
    let d = x - f;
    let base = f as i64;
    if (d - 0.5).abs() < f64::EPSILON {
        if base % 2 == 0 { base } else { base + 1 }
    } else if d > 0.5 {
        base + 1
    } else {
        base
    }
}

/// The first `n` characters (Python `s[:n]`).
#[must_use]
pub fn head_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Is `v` a Python `int` that is not a `bool` (a JSON integer)?
#[must_use]
pub fn is_int(v: &Value) -> bool {
    matches!(v, Value::Number(n) if n.is_i64() || n.is_u64())
}

/// The value of a JSON integer as `i128` (`None` for anything else).
#[must_use]
pub fn as_int(v: &Value) -> Option<i128> {
    match v {
        Value::Number(n) => n.as_i64().map(i128::from).or_else(|| n.as_u64().map(i128::from)),
        _ => None,
    }
}

/// Decimal value of a character of category Nd (`\d` of Python's `re` for `str`, `int()` of such a digit run).
#[must_use]
pub fn decimal_value(c: char) -> Option<u32> {
    if get_general_category(c) != GeneralCategory::DecimalNumber {
        return None;
    }
    // digits come in runs of ten (the math alphanumerics in adjacent runs): the value is the offset inside the run
    let mut start = c as u32;
    while start > 0
        && char::from_u32(start - 1)
            .is_some_and(|p| get_general_category(p) == GeneralCategory::DecimalNumber)
    {
        start -= 1;
    }
    Some((c as u32 - start) % 10)
}

/// `find_bad_text(v)`: the path of the first string (or object key) that is not valid Unicode text, as a message fragment;
/// nesting deeper than 100 levels is reported the same way.
#[must_use]
pub fn find_bad_text(v: &Value, path: &str, depth: usize) -> Option<String> {
    if depth > 100 {
        return Some(format!("{path} is nested too deeply"));
    }
    match v {
        Value::String(s) => {
            (!utf8_ok(s)).then(|| format!("{path} is not valid Unicode text (lone surrogate)"))
        }
        Value::Object(m) => {
            for (k, x) in m {
                if !utf8_ok(k) {
                    return Some(format!(
                        "{path} has a key that is not valid Unicode text (lone surrogate)"
                    ));
                }
                if let Some(r) = find_bad_text(x, &format!("{path}.{k}"), depth + 1) {
                    return Some(r);
                }
            }
            None
        }
        Value::Array(a) => a
            .iter()
            .enumerate()
            .find_map(|(i, x)| find_bad_text(x, &format!("{path}[{i}]"), depth + 1)),
        _ => None,
    }
}

/// `str_field_errors(d, keys, label)`: messages for the fields that are neither absent / null nor a string of valid text.
#[must_use]
pub fn str_field_errors(d: &serde_json::Map<String, Value>, keys: &[&str], label: &str) -> Vec<String> {
    let mut out = Vec::new();
    for k in keys {
        match d.get(*k) {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) => {
                if !utf8_ok(s) {
                    out.push(format!(
                        "{label}: bad type: {k} is not valid Unicode text (lone surrogate)"
                    ));
                }
            }
            Some(other) => out.push(format!(
                "{label}: bad type: {k} must be a string, got {}",
                json_type(other)
            )),
        }
    }
    out
}

/// `repr` of a JSON value as the reference prints list items (`[1, 2]`): used for the few messages that show a list of ints.
#[must_use]
pub fn int_list_repr(xs: &[i128]) -> String {
    format!(
        "[{}]",
        xs.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
    )
}

/// Python's name of the exception class behind a neutral fault kind.
#[must_use]
pub fn fault_type_name(kind: tks_core::FaultKind) -> &'static str {
    use tks_core::FaultKind::{
        Code, InvalidType, InvalidValue, MissingKey, Other, OutOfRange, ValidationError,
    };
    match kind {
        InvalidValue => "ValueError",
        InvalidType => "TypeError",
        OutOfRange => "IndexError",
        MissingKey => "KeyError",
        ValidationError => "ValidationError",
        Code(_) => "TksError",
        Other => "AttributeError",
    }
}

static STEP_HOOK: std::sync::OnceLock<fn(&str)> = std::sync::OnceLock::new();

/// A test hook called at named points of a submission (`submit:checked`, after the lease check; `passes:before_write`, after the
/// answer validated and before its files are written): the WP07 class test pauses a child process there. Unset in production.
#[doc(hidden)]
pub fn set_step_hook(f: fn(&str)) {
    let _ = STEP_HOOK.set(f);
}

pub(crate) fn step_hook(point: &str) {
    if let Some(f) = STEP_HOOK.get() {
        f(point);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_is_bankers() {
        assert_eq!(round_half_even(2.5), 2);
        assert_eq!(round_half_even(3.5), 4);
        assert_eq!(round_half_even(0.25), 0);
        assert_eq!(round_half_even(2.4), 2);
        assert_eq!(round_half_even(2.6), 3);
    }

    #[test]
    fn decimal_digits() {
        assert_eq!(decimal_value('7'), Some(7));
        assert_eq!(decimal_value('\u{0663}'), Some(3)); // ARABIC-INDIC DIGIT THREE
        assert_eq!(decimal_value('\u{1D7D8}'), Some(0)); // MATHEMATICAL DOUBLE-STRUCK DIGIT ZERO
        assert_eq!(decimal_value('\u{1D7E1}'), Some(9));
        assert_eq!(decimal_value('\u{1D7E2}'), Some(0)); // next run (sans-serif)
        assert_eq!(decimal_value('x'), None);
    }

    #[test]
    fn bad_text_paths() {
        let v: Value = serde_json::json!({"a": [1, {"b": "ok"}]});
        assert_eq!(find_bad_text(&v, "the answer", 0), None);
    }
}
