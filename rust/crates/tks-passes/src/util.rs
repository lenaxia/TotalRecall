//! Small Python-shaped helpers on JSON values.

use serde_json::Value;
use tks_chunker::norm_ws;

/// `d.get(k)` truthiness of a JSON value (Python `bool(x)`).
#[must_use]
pub fn truthy(v: Option<&Value>) -> bool {
    v.is_some_and(tks_ontology::truthy)
}

/// The string at `k`, when it is one.
#[must_use]
pub fn str_at<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

/// `norm_ws(d.get(k))`: whitespace collapsed; null / absent / not a string is the empty string.
#[must_use]
pub fn nws(v: &Value, k: &str) -> String {
    str_at(v, k).map_or_else(String::new, norm_ws)
}

/// Number of code points.
#[must_use]
pub fn clen(s: &str) -> usize {
    s.chars().count()
}
