//! Small helpers shared by the views: row access, Python value semantics, argument checks with the reference's error details.

use serde_json::{Map, Value, json};
use tks_core::{Error, ErrorCode};
use tks_store::Row;

pub type Obj = Map<String, Value>;

/// A string column (`None` for null or a non-string).
#[must_use]
pub fn s<'a>(r: &'a Row, k: &str) -> Option<&'a str> {
    r.get(k).and_then(Value::as_str)
}

/// A string column that is set and non-empty (Python truthiness).
#[must_use]
pub fn t<'a>(r: &'a Row, k: &str) -> Option<&'a str> {
    s(r, k).filter(|x| !x.is_empty())
}

/// An integer column.
#[must_use]
pub fn i(r: &Row, k: &str) -> Option<i64> {
    r.get(k).and_then(Value::as_i64)
}

/// `(s or "")[:10]`.
#[must_use]
pub fn day(v: Option<&str>) -> String {
    v.unwrap_or("").chars().take(10).collect()
}

/// `Some(x)` as a JSON string, `None` as null.
#[must_use]
pub fn js(v: Option<&str>) -> Value {
    v.map_or(Value::Null, |x| Value::String(x.to_string()))
}

/// Python truthiness of a JSON value.
#[must_use]
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(x) => !x.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `INVALID_REQUEST` naming the offending key in `details.path` (D26: one key for every refusal; the reference wrote `field`).
#[must_use]
pub fn bad(msg: impl Into<String>, field: &str) -> Error {
    let mut e = Error::new(ErrorCode::InvalidRequest, msg);
    e.details = Some(json!({"path": field}));
    e
}

/// `search.check_date(name, v)`: `None` for an absent value (`None` or `""`), else the ISO date itself.
pub fn check_date(name: &str, v: &Value) -> Result<Option<String>, Error> {
    match v {
        Value::Null => Ok(None),
        Value::String(x) if x.is_empty() => Ok(None),
        Value::String(x) if tks_dates::is_iso_date_str(x) => Ok(Some(x.clone())),
        _ => Err(bad(format!("{name} must be an ISO date (YYYY-MM-DD)"), name)),
    }
}

/// `search.check_limit(limit, default)`: an integer >= 1 clamped to 200.
pub fn check_limit(limit: &Value, default: i64) -> Result<i64, Error> {
    let fail = || {
        let mut e = Error::new(ErrorCode::InvalidRequest, "limit must be an integer >= 1");
        e.details = Some(
            json!({"path": "limit", "fix": "send an integer from 1 to 200 (larger values are lowered to 200), or leave limit out for the default"}),
        );
        e
    };
    match limit {
        Value::Null => Ok(default),
        Value::Number(n) if !n.is_f64() => match n.as_i64() {
            Some(x) if x < 1 => Err(fail()),
            Some(x) => Ok(x.min(200)),
            None => Ok(200),
        },
        _ => Err(fail()),
    }
}

/// `int(offset or 0)` (a bool is an int; a numeric string parses), negative is refused by the caller.
pub fn int_or_zero(v: &Value, field: &str) -> Result<i64, Error> {
    match v {
        Value::Null => Ok(0),
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| {
                n.as_f64().filter(|f| f.abs() < 9.0e15).map(|f| {
                    #[allow(clippy::cast_possible_truncation)]
                    let x = f.trunc() as i64;
                    x
                })
            })
            .ok_or_else(|| bad(format!("{field} must be an integer"), field)),
        Value::String(x) if x.is_empty() => Ok(0),
        Value::String(x) => x
            .trim_matches(tks_textnorm::is_py_space)
            .parse::<i64>()
            .map_err(|_| {
                bad(
                    format!(
                        "invalid literal for int() with base 10: {}",
                        tks_core::pyval::py_repr_str(x)
                    ),
                    field,
                )
            }),
        _ => Err(bad(format!("{field} must be an integer"), field)),
    }
}

/// `round(x, 2)` of Python: the correctly rounded decimal of the exact binary value, ties to even.
#[must_use]
pub fn round2(x: f64) -> f64 {
    format!("{x:.2}").parse().unwrap_or(x)
}

/// `str.isdigit()`: every character is a decimal digit or a digit sign (superscripts, subscripts, circled digits).
#[must_use]
pub fn py_isdigit(x: &str) -> bool {
    !x.is_empty()
        && x.chars().all(|c| {
            unicode_general_category::get_general_category(c) == unicode_general_category::GeneralCategory::DecimalNumber
                || matches!(c, '\u{b2}' | '\u{b3}' | '\u{b9}' | '\u{2070}' | '\u{2074}'..='\u{2079}' | '\u{2080}'..='\u{2089}'
                    | '\u{2460}'..='\u{2468}' | '\u{2474}'..='\u{247c}' | '\u{2488}'..='\u{2490}' | '\u{24ea}' | '\u{24f5}'..='\u{24fd}'
                    | '\u{24ff}' | '\u{2776}'..='\u{277e}' | '\u{2780}'..='\u{2788}' | '\u{278a}'..='\u{2792}' | '\u{1369}'..='\u{1371}')
        })
}

/// `x in d` for a JSON array of strings.
#[must_use]
pub fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// `date.fromisoformat(s[:10])` of Python 3.9 (`YYYY-MM-DD`, ASCII digits).
#[must_use]
pub fn iso_day(v: &str) -> Option<chrono::NaiveDate> {
    let d: String = v.chars().take(10).collect();
    let b = d.as_bytes();
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || !b
            .iter()
            .enumerate()
            .all(|(k, c)| k == 4 || k == 7 || c.is_ascii_digit())
    {
        return None;
    }
    chrono::NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok()
}
