//! `spec/tools/minischema.py`, ported: the JSON Schema 2020-12 subset the TKS spec uses, with the reference's messages, so a refused tool
//! call carries the same `issues`. Only local references (`#/...`, the tool schema itself) are resolved; a tool schema has no others.

#![allow(clippy::cast_precision_loss)] // lengths and counts compared with a schema bound: far below 2^52

use serde_json::{Map, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use tks_core::SortDyn;
use tks_dates::pyre::Regex;

/// `(json path, message)`, as `minischema.validate` returns them.
pub type Issues = Vec<(String, String)>;

use tks_core::pyval::py_type_name as type_name;

fn is_type(v: &Value, t: &str) -> bool {
    match t {
        "object" => v.is_object(),
        "array" => v.is_array(),
        "string" => v.is_string(),
        "boolean" => v.is_boolean(),
        "null" => v.is_null(),
        "integer" => match v {
            Value::Number(n) if n.is_f64() => n.as_f64().is_some_and(|f| f.is_finite() && f.fract() == 0.0),
            Value::Number(_) => true,
            _ => false,
        },
        "number" => v.is_number(),
        _ => false,
    }
}

fn dumps(v: &Value) -> String {
    tks_core::pyjson::dumps(v)
}

fn dumps_sorted(v: &Value) -> String {
    tks_core::pyjson::Dumps::default().sorted(true).dumps(v)
}

fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `str(number)` as Python prints a schema bound.
fn num_str(v: &Value) -> String {
    tks_core::pyval::py_str(v)
}

fn as_f64(v: &Value) -> Option<f64> {
    v.as_f64()
}

fn pattern_search(pattern: &str, s: &str) -> bool {
    thread_local! {
        static CACHE: RefCell<HashMap<String, Option<Regex>>> = RefCell::new(HashMap::new());
    }
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let re = c
            .entry(pattern.to_string())
            .or_insert_with(|| Regex::new_py(pattern, false).ok());
        let chars: Vec<char> = s.chars().collect();
        re.as_ref().is_some_and(|r| r.search(&chars).is_some())
    })
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn valid_date(y: &str, m: &str, d: &str) -> bool {
    let (Ok(y), Ok(m), Ok(d)) = (y.parse::<i32>(), m.parse::<u32>(), d.parse::<u32>()) else {
        return false;
    };
    if y < 1 || !(1..=12).contains(&m) || d < 1 {
        return false;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    d <= days[usize::try_from(m - 1).unwrap_or(0)]
}

fn is_date(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && digits(&v[..4])
        && digits(&v[5..7])
        && digits(&v[8..10])
        && valid_date(&v[..4], &v[5..7], &v[8..10])
}

fn is_date_time(v: &str) -> bool {
    // ^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})$ and a real instant
    if !pattern_search(
        r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})$",
        v,
    ) || !v.is_ascii()
        || v.len() < 20
    {
        return false;
    }
    let (h, mi, s) = (&v[11..13], &v[14..16], &v[17..19]);
    let ok_time = h.parse::<u32>().is_ok_and(|x| x < 24)
        && mi.parse::<u32>().is_ok_and(|x| x < 60)
        && s.parse::<u32>().is_ok_and(|x| x < 60);
    let tz = v.rsplit(['Z', '+', '-']).next().unwrap_or("");
    let ok_tz = v.ends_with('Z')
        || (tz.len() == 5
            && tz[..2].parse::<u32>().is_ok_and(|x| x < 24)
            && tz[3..].parse::<u32>().is_ok_and(|x| x < 60));
    is_date(&v[..10]) && ok_time && ok_tz
}

fn format_ok(fmt: &str, v: &str) -> bool {
    match fmt {
        "date" => is_date(v),
        "date-time" => is_date_time(v),
        "uri" => pattern_search(r"^[A-Za-z][A-Za-z0-9+.-]*:[^\s]+$", v),
        _ => true,
    }
}

/// `minischema.validate(instance, schema, Registry(preloaded={"tool": root}), "tool")`.
#[must_use]
pub fn validate(instance: &Value, root: &Value) -> Issues {
    let mut errs = Vec::new();
    check(instance, root, root, "", &mut errs);
    errs
}

fn resolve<'a>(root: &'a Value, r: &str) -> Option<&'a Value> {
    let (_, frag) = r.split_once('#').unwrap_or((r, ""));
    let mut node = root;
    for part in frag.trim_start_matches('/').split('/').filter(|p| !p.is_empty()) {
        let part = part.replace("~1", "/").replace("~0", "~");
        node = node.as_object()?.get(&part)?;
    }
    Some(node)
}

fn ok(instance: &Value, schema: &Value, root: &Value, path: &str) -> bool {
    let mut e = Vec::new();
    check(instance, schema, root, path, &mut e);
    e.is_empty()
}

#[allow(clippy::too_many_lines)] // one walk over the keywords, in the reference's order
fn check(instance: &Value, schema: &Value, root: &Value, path: &str, errs: &mut Issues) {
    let push = |errs: &mut Issues, m: String| errs.push((path.to_string(), m));
    let s: &Map<String, Value> = match schema {
        Value::Bool(false) => {
            push(errs, "schema is false".into());
            return;
        }
        Value::Object(m) if !m.is_empty() => m,
        _ => return,
    };
    if let Some(r) = s.get("$ref").and_then(Value::as_str)
        && let Some(target) = resolve(root, r)
    {
        check(instance, target, root, path, errs);
    }
    if let Some(t) = s.get("type") {
        let ts: Vec<&str> = match t {
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
            Value::String(x) => vec![x.as_str()],
            _ => vec![],
        };
        if !ts.iter().any(|x| is_type(instance, x)) {
            push(
                errs,
                format!("expected type {}, got {}", ts.join("|"), type_name(instance)),
            );
            return;
        }
    }
    if let Some(en) = s.get("enum").and_then(Value::as_array) {
        let me = dumps_sorted(instance);
        if !en.iter().any(|x| dumps_sorted(x) == me) {
            push(
                errs,
                format!(
                    "value {} not in enum {}",
                    clip(&dumps(instance), 60),
                    clip(&dumps(&Value::Array(en.clone())), 100)
                ),
            );
        }
    }
    if let Some(c) = s.get("const")
        && dumps_sorted(c) != dumps_sorted(instance)
    {
        push(errs, format!("expected const {}", dumps(c)));
    }
    if let Value::String(st) = instance {
        let len = st.chars().count();
        if let Some(n) = s.get("minLength")
            && as_f64(n).is_some_and(|n| (len as f64) < n)
        {
            push(errs, format!("string shorter than {}", num_str(n)));
        }
        if let Some(n) = s.get("maxLength")
            && as_f64(n).is_some_and(|n| (len as f64) > n)
        {
            push(errs, format!("string longer than {}", num_str(n)));
        }
        if let Some(p) = s.get("pattern").and_then(Value::as_str)
            && !pattern_search(p, st)
        {
            push(errs, format!("does not match pattern {p}"));
        }
        if let Some(f) = s.get("format").and_then(Value::as_str)
            && !format_ok(f, st)
        {
            push(errs, format!("not a valid {f}"));
        }
    }
    if let Value::Number(n) = instance {
        let x = n.as_f64().unwrap_or(0.0);
        for (key, msg) in [
            ("minimum", ">="),
            ("maximum", "<="),
            ("exclusiveMinimum", ">"),
            ("exclusiveMaximum", "<"),
        ] {
            if let Some(b) = s.get(key) {
                let Some(bv) = as_f64(b) else { continue };
                let good = match key {
                    "minimum" => x >= bv,
                    "maximum" => x <= bv,
                    "exclusiveMinimum" => x > bv,
                    _ => x < bv,
                };
                if !good {
                    push(errs, format!("number must be {msg} {}", num_str(b)));
                }
            }
        }
    }
    if let Value::Array(a) = instance {
        if let Some(n) = s.get("minItems").and_then(as_f64)
            && (a.len() as f64) < n
        {
            push(errs, format!("fewer than {} items", num_str(&s["minItems"])));
        }
        if let Some(n) = s.get("maxItems").and_then(as_f64)
            && (a.len() as f64) > n
        {
            push(errs, format!("more than {} items", num_str(&s["maxItems"])));
        }
        if s.get("uniqueItems").is_some_and(tks_core::pyval::truthy) {
            let mut seen: Vec<String> = a.iter().map(dumps_sorted).collect();
            let n = seen.len();
            seen.sort_dyn();
            seen.dedup();
            if seen.len() != n {
                push(errs, "items are not unique".into());
            }
        }
        if let Some(items) = s.get("items") {
            for (i, x) in a.iter().enumerate() {
                check(x, items, root, &format!("{path}/{i}"), errs);
            }
        }
    }
    if let Value::Object(o) = instance {
        let empty = Map::new();
        let props = s.get("properties").and_then(Value::as_object).unwrap_or(&empty);
        for r in s.get("required").and_then(Value::as_array).into_iter().flatten() {
            if let Some(r) = r.as_str()
                && !o.contains_key(r)
            {
                push(
                    errs,
                    format!("missing required property {}", tks_core::pyval::py_repr_str(r)),
                );
            }
        }
        if let Some(n) = s.get("minProperties").and_then(as_f64)
            && (o.len() as f64) < n
        {
            push(
                errs,
                format!("fewer than {} properties", num_str(&s["minProperties"])),
            );
        }
        if let Some(n) = s.get("maxProperties").and_then(as_f64)
            && (o.len() as f64) > n
        {
            push(
                errs,
                format!("more than {} properties", num_str(&s["maxProperties"])),
            );
        }
        for (k, deps) in s
            .get("dependentRequired")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if o.contains_key(k) {
                for d in deps.as_array().into_iter().flatten().filter_map(Value::as_str) {
                    if !o.contains_key(d) {
                        push(
                            errs,
                            format!(
                                "{} requires {}",
                                tks_core::pyval::py_repr_str(k),
                                tks_core::pyval::py_repr_str(d)
                            ),
                        );
                    }
                }
            }
        }
        for (k, v) in o {
            if let Some(ps) = props.get(k) {
                check(v, ps, root, &format!("{path}/{k}"), errs);
            } else {
                match s.get("additionalProperties") {
                    Some(Value::Bool(false)) => push(
                        errs,
                        format!("unknown property {}", tks_core::pyval::py_repr_str(k)),
                    ),
                    Some(ap @ Value::Object(_)) => check(v, ap, root, &format!("{path}/{k}"), errs),
                    _ => {}
                }
            }
        }
    }
    for sub in s.get("allOf").and_then(Value::as_array).into_iter().flatten() {
        check(instance, sub, root, path, errs);
    }
    if let Some(any) = s.get("anyOf").and_then(Value::as_array)
        && !any.iter().any(|x| ok(instance, x, root, path))
    {
        push(errs, "matches none of anyOf".into());
    }
    if let Some(one) = s.get("oneOf").and_then(Value::as_array) {
        let n = one.iter().filter(|x| ok(instance, x, root, path)).count();
        if n != 1 {
            push(errs, format!("matches {n} of oneOf (expected exactly 1)"));
        }
    }
    if let Some(not) = s.get("not")
        && ok(instance, not, root, path)
    {
        push(errs, "matches a forbidden schema".into());
    }
    if let Some(cond) = s.get("if") {
        if ok(instance, cond, root, path) {
            if let Some(t) = s.get("then") {
                check(instance, t, root, path, errs);
            }
        } else if let Some(e) = s.get("else") {
            check(instance, e, root, path, errs);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn messages_follow_the_reference() {
        let s = json!({"type": "object", "additionalProperties": false, "required": ["a"],
                       "properties": {"a": {"type": "integer", "minimum": 1}, "d": {"type": "string", "format": "date"}}});
        assert_eq!(
            validate(&json!({"a": 0}), &s),
            vec![("/a".to_string(), "number must be >= 1".to_string())]
        );
        assert_eq!(validate(&json!({"a": 2.0}), &s), Issues::new());
        assert_eq!(
            validate(&json!({"a": 2.5}), &s)[0].1,
            "expected type integer, got float"
        );
        assert_eq!(validate(&json!({}), &s)[0].1, "missing required property 'a'");
        assert_eq!(
            validate(&json!({"a": 1, "x": 1}), &s)[0].1,
            "unknown property 'x'"
        );
        assert_eq!(
            validate(&json!({"a": 1, "d": "2026-02-30"}), &s)[0].1,
            "not a valid date"
        );
        assert_eq!(validate(&json!({"a": 1, "d": "2024-02-29"}), &s), Issues::new());
    }
}
