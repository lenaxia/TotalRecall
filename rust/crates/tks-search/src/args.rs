//! Argument checks and the two commitment predicates (`tks/search.py`, "filters shared by `search()` and `commitments_query()`").
//!
//! The checks take JSON values because the reference duck-types them: a bool is not an int, a float is not an int, a string
//! is a comma separated list.

use serde_json::Value;
use std::collections::BTreeSet;
use tks_core::{ErrorCode, Fault};
use tks_textnorm::casefold;

pub const DEFAULT_LIMIT: i64 = 20;
pub const MAX_LIMIT: i64 = 200;
/// A commitment in one of these statuses is not finished.
pub const OPEN_STATUSES: [&str; 4] = ["open", "planned", "blocked", "hedged"];
pub const RECORD_STATUSES: [&str; 5] = ["open", "planned", "done", "blocked", "hedged"];

fn bad(msg: String) -> Fault {
    Fault::code(ErrorCode::InvalidRequest, msg)
}

use tks_core::SortDyn;
use tks_textnorm::py_strip;

/// `check_date(name, v)`: `None` for an absent value (`None` or `""`), else the ISO date itself.
pub fn check_date(name: &str, v: &Value) -> Result<Option<String>, Fault> {
    match v {
        Value::Null => Ok(None),
        Value::String(s) if s.is_empty() => Ok(None),
        Value::String(s) if tks_dates::is_iso_date_str(s) => Ok(Some(s.clone())),
        _ => Err(bad(format!("{name} must be an ISO date (YYYY-MM-DD)"))),
    }
}

/// `check_limit(limit, default)`: an integer >= 1 clamped to [`MAX_LIMIT`]; `None` gives the default.
pub fn check_limit(limit: &Value, default: i64) -> Result<i64, Fault> {
    match limit {
        Value::Null => Ok(default),
        Value::Number(n) if !n.is_f64() => match n.as_i64() {
            Some(x) if x < 1 => Err(bad("limit must be an integer >= 1".into())),
            Some(x) => Ok(x.min(MAX_LIMIT)),
            // a u64 above i64::MAX
            None => Ok(MAX_LIMIT),
        },
        _ => Err(bad("limit must be an integer >= 1".into())),
    }
}

/// `check_offset(offset)`: an integer >= 0; `None` gives 0.
pub fn check_offset(offset: &Value) -> Result<u64, Fault> {
    match offset {
        Value::Null => Ok(0),
        Value::Number(n) if !n.is_f64() => n
            .as_u64()
            .ok_or_else(|| bad("offset must be an integer >= 0".into())),
        _ => Err(bad("offset must be an integer >= 0".into())),
    }
}

/// Python `str(x)` of a JSON value (the reference calls it on every list item); containers use the `repr` of their items.
#[must_use]
pub fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => py_repr(other),
    }
}

fn py_float(f: f64) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f < 0.0 { "-inf" } else { "inf" }.into();
    }
    let e = format!("{f:e}");
    let (mant, exp) = e.split_once('e').unwrap_or((&e, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    if !(-4..16).contains(&exp) {
        let sign = if exp < 0 { '-' } else { '+' };
        return format!("{mant}e{sign}{:02}", exp.abs());
    }
    let s = format!("{f}");
    if s.contains('.') { s } else { format!("{s}.0") }
}

fn py_repr_str(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

fn py_repr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) if n.is_f64() => py_float(n.as_f64().unwrap_or(f64::NAN)),
        Value::Number(n) => n.to_string(),
        Value::String(s) => py_repr_str(s),
        Value::Array(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, x)| format!("{}: {}", py_repr_str(k), py_repr(x)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// `as_set(name, v, allowed)`: `None` for an absent value (`None`, `""`, `[]`), else the lower-cased set; a string is split on
/// commas. A value outside `allowed` is `INVALID_REQUEST`.
pub fn as_set(name: &str, v: &Value, allowed: Option<&[String]>) -> Result<Option<BTreeSet<String>>, Fault> {
    let items: Vec<String> = match v {
        Value::Null => return Ok(None),
        Value::String(s) if s.is_empty() => return Ok(None),
        Value::Array(a) if a.is_empty() => return Ok(None),
        Value::String(s) => s
            .split(',')
            .map(py_strip)
            .filter(|x| !x.is_empty())
            .map(str::to_string)
            .collect(),
        Value::Array(a) => a.iter().map(py_str).collect(),
        _ => return Err(bad(format!("{name} must be a string or a list of strings"))),
    };
    let out: BTreeSet<String> = items.iter().map(|x| casefold(py_strip(x))).collect();
    if let Some(allowed) = allowed {
        let bad_values: Vec<&String> = out.iter().filter(|x| !allowed.contains(x)).collect();
        if !bad_values.is_empty() {
            let mut sorted = allowed.to_vec();
            sorted.sort_dyn();
            let list = |v: &[&String]| -> String {
                format!(
                    "[{}]",
                    v.iter()
                        .map(|x| tks_core::pyval::py_repr_str(x))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            let allowed_refs: Vec<&String> = sorted.iter().collect();
            return Err(bad(format!(
                "{name}: unknown value(s) {}; allowed {}",
                list(&bad_values),
                list(&allowed_refs)
            )));
        }
    }
    Ok(Some(out))
}

/// A dated commitment `[due, due_end or due]` meets the inclusive window `[after, before]`; an undated one never does.
#[must_use]
pub fn overlaps_window(
    due: Option<&str>,
    due_end: Option<&str>,
    after: Option<&str>,
    before: Option<&str>,
) -> bool {
    let Some(due) = due.filter(|d| !d.is_empty()) else {
        return false;
    };
    let end = due_end.filter(|d| !d.is_empty()).unwrap_or(due);
    if before.is_some_and(|b| !b.is_empty() && due > b) {
        return false;
    }
    if after.is_some_and(|a| !a.is_empty() && end < a) {
        return false;
    }
    true
}

/// Not finished (status in [`OPEN_STATUSES`]), dated, and its LAST day (`due_end` or `due`) is before `as_of`.
#[must_use]
pub fn is_overdue(status: Option<&str>, due: Option<&str>, due_end: Option<&str>, as_of: &str) -> bool {
    let Some(due) = due.filter(|d| !d.is_empty()) else {
        return false;
    };
    status.is_some_and(|s| OPEN_STATUSES.contains(&s))
        && due_end.filter(|d| !d.is_empty()).unwrap_or(due) < as_of
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tks_core::FaultKind;

    #[test]
    fn dates() {
        assert_eq!(
            check_date("since", &json!("2026-11-10")).unwrap().as_deref(),
            Some("2026-11-10")
        );
        assert_eq!(check_date("since", &json!("")).unwrap(), None);
        assert_eq!(check_date("since", &json!(null)).unwrap(), None);
        for bad in [
            json!("2026-02-30"),
            json!(5),
            json!(["2026-11-10"]),
            json!("2026-1-1"),
        ] {
            assert_eq!(
                check_date("since", &bad).unwrap_err().kind,
                FaultKind::Code(ErrorCode::InvalidRequest)
            );
        }
    }

    #[test]
    fn limits_and_offsets() {
        assert_eq!(check_limit(&json!(null), 20).unwrap(), 20);
        assert_eq!(check_limit(&json!(500), 20).unwrap(), 200);
        assert_eq!(check_limit(&json!(3), 20).unwrap(), 3);
        for bad in [json!(0), json!(true), json!(1.0), json!("5"), json!(-1)] {
            assert!(check_limit(&bad, 20).is_err());
        }
        assert_eq!(check_offset(&json!(null)).unwrap(), 0);
        assert_eq!(check_offset(&json!(7)).unwrap(), 7);
        for bad in [json!(-1), json!(false), json!(0.0), json!("1")] {
            assert!(check_offset(&bad).is_err());
        }
    }

    #[test]
    fn sets() {
        let allowed = vec!["fact".to_string(), "staged".to_string()];
        assert_eq!(
            as_set("kind", &json!(" Fact , staged,"), Some(&allowed))
                .unwrap()
                .unwrap()
                .into_iter()
                .collect::<Vec<_>>(),
            ["fact", "staged"]
        );
        assert_eq!(as_set("kind", &json!([]), None).unwrap(), None);
        assert_eq!(as_set("kind", &json!(" "), None).unwrap(), Some(BTreeSet::new()));
        assert!(as_set("kind", &json!("nope"), Some(&allowed)).is_err());
        assert!(as_set("kind", &json!(3), None).is_err());
        assert_eq!(
            as_set("x", &json!([1, null, true]), None)
                .unwrap()
                .unwrap()
                .into_iter()
                .collect::<Vec<_>>(),
            ["1", "none", "true"]
        );
    }

    #[test]
    fn window_and_overdue() {
        assert!(overlaps_window(Some("2026-11-20"), None, None, None));
        assert!(!overlaps_window(None, None, None, None));
        assert!(overlaps_window(
            Some("2026-10-01"),
            Some("2026-12-31"),
            Some("2026-11-01"),
            Some("2026-11-30")
        ));
        assert!(!overlaps_window(
            Some("2026-12-01"),
            None,
            None,
            Some("2026-11-30")
        ));
        assert!(is_overdue(
            Some("open"),
            Some("2026-10-01"),
            Some("2026-12-31"),
            "2027-01-01"
        ));
        assert!(!is_overdue(Some("done"), Some("2026-10-01"), None, "2027-01-01"));
        assert!(!is_overdue(Some("open"), Some("2028-02-29"), None, "2028-02-29"));
    }
}
