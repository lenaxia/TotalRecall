//! Python value semantics the reference relies on: `str()` and `repr()` of JSON values, `float.__repr__`, truthiness and
//! `shlex.split`. Everything the contract text or a hashed form depends on goes through here, so a port difference shows up in
//! one file. (Split out of the former tks-sources, DECISIONS WP1-1, so it could stay at opt-level 3 in the dist
//! profile; tks-sources itself is gone since sources-prune SP-2.)

use crate::Fault;
use crate::SortDyn;
use regex::Regex;
use serde_json::Value;
use std::fmt::Write as _;
use unicode_general_category::{GeneralCategory, get_general_category};

/// Python `bool(v)` of a JSON value.
#[must_use]
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_none_or(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `type(v).__name__` of the Python value a JSON value decodes to (`NoneType`, `bool`, `int`, `float`, `str`, `list`, `dict`).
#[must_use]
pub fn py_type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

/// The JSON type name of a value (`null`, `boolean`, `number`, `string`, `array`, `object`).
#[must_use]
pub fn json_type(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// `repr(float)`: shortest round-trip digits, exponent form below 1e-4 and from 1e16.
#[must_use]
pub fn py_float_repr(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x < 0.0 { "-inf".into() } else { "inf".into() };
    }
    if x == 0.0 {
        return if x.is_sign_negative() {
            "-0.0".into()
        } else {
            "0.0".into()
        };
    }
    let sign = if x < 0.0 { "-" } else { "" };
    let e = format!("{:e}", x.abs());
    let (mant, exp) = e.split_once('e').unwrap_or((&e, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits: String = mant.chars().filter(char::is_ascii_digit).collect();
    let n = i32::try_from(digits.len()).unwrap_or(i32::MAX);
    let decpt = exp + 1;
    let body = if (-4..16).contains(&exp) {
        if decpt <= 0 {
            format!("0.{}{digits}", "0".repeat(usize::try_from(-decpt).unwrap_or(0)))
        } else if decpt >= n {
            format!(
                "{digits}{}.0",
                "0".repeat(usize::try_from(decpt - n).unwrap_or(0))
            )
        } else {
            let k = usize::try_from(decpt).unwrap_or(0);
            format!("{}.{}", &digits[..k], &digits[k..])
        }
    } else {
        let first = &digits[..1];
        let rest = &digits[1..];
        let m = if rest.is_empty() {
            first.to_string()
        } else {
            format!("{first}.{rest}")
        };
        format!("{m}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs())
    };
    format!("{sign}{body}")
}

fn printable(c: char) -> bool {
    if c == ' ' {
        return true;
    }
    !matches!(
        get_general_category(c),
        GeneralCategory::Control
            | GeneralCategory::Format
            | GeneralCategory::Surrogate
            | GeneralCategory::PrivateUse
            | GeneralCategory::Unassigned
            | GeneralCategory::LineSeparator
            | GeneralCategory::ParagraphSeparator
            | GeneralCategory::SpaceSeparator
    )
}

/// `repr(str)`.
#[must_use]
pub fn py_repr_str(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(s.len() + 2);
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
            c if printable(c) => out.push(c),
            c if (c as u32) < 0x100 => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c if (c as u32) < 0x10000 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => {
                let _ = write!(out, "\\U{:08x}", c as u32);
            }
        }
    }
    out.push(quote);
    out
}

/// `repr(value)` of a JSON value read by Python's `json`.
#[must_use]
pub fn py_repr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) => {
            if n.is_f64() {
                py_float_repr(n.as_f64().unwrap_or(0.0))
            } else {
                n.to_string()
            }
        }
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

/// `str(value)`: the text itself for a string, `repr` for everything else.
#[must_use]
pub fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => py_repr(other),
    }
}

/// `str[:n]` by code points (negative `n` counts from the end, as Python slices do).
#[must_use]
pub fn clip_chars(s: &str, n: i64) -> String {
    let len = i64::try_from(s.chars().count()).unwrap_or(i64::MAX);
    let take = if n >= 0 { n.min(len) } else { (len + n).max(0) };
    s.chars().take(usize::try_from(take).unwrap_or(0)).collect()
}

/// `shlex.split(s)` (POSIX rules, no comments, whitespace splitting). A dangling quote or escape is `invalid_value`
/// (Python raises `ValueError`).
pub fn shlex_split(s: &str) -> Result<Vec<String>, Fault> {
    #[derive(Clone, Copy, PartialEq)]
    enum St {
        Space,
        Word,
        Quote(char),
        Escape(Option<char>),
    }
    let mut out: Vec<String> = Vec::new();
    let mut tok = String::new();
    let mut quoted = false;
    let mut st = St::Space;
    let is_ws = |c: char| matches!(c, ' ' | '\t' | '\r' | '\n');
    for c in s.chars() {
        match st {
            St::Space | St::Word => {
                if is_ws(c) {
                    if !tok.is_empty() || quoted {
                        out.push(std::mem::take(&mut tok));
                    }
                    quoted = false;
                    st = St::Space;
                } else if c == '\\' {
                    st = St::Escape(None);
                } else if c == '\'' || c == '"' {
                    st = St::Quote(c);
                } else {
                    tok.push(c);
                    st = St::Word;
                }
            }
            St::Quote(q) => {
                quoted = true;
                if c == q {
                    st = St::Word;
                } else if c == '\\' && q == '"' {
                    st = St::Escape(Some(q));
                } else {
                    tok.push(c);
                }
            }
            St::Escape(back) => {
                if let Some(q) = back {
                    // inside double quotes a backslash only escapes the quote and itself
                    if c != q && c != '\\' {
                        tok.push('\\');
                    }
                    tok.push(c);
                    st = St::Quote(q);
                } else {
                    tok.push(c);
                    st = St::Word;
                }
            }
        }
    }
    match st {
        St::Quote(_) => return Err(Fault::invalid_value("No closing quotation")),
        St::Escape(_) => return Err(Fault::invalid_value("No escaped character")),
        _ => {}
    }
    if !tok.is_empty() || quoted {
        out.push(tok);
    }
    Ok(out)
}

/// Compile a constant pattern; a failure is a bug of this crate and is caught by its unit tests.
#[allow(clippy::expect_used)]
#[must_use]
pub fn static_regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("constant pattern of tks-core pyval")
}

/// `v` with every object's keys in code point order (what `sort_keys=True` does while writing).
#[must_use]
pub fn sorted_keys(v: &Value) -> Value {
    match v {
        Value::Array(a) => Value::Array(a.iter().map(sorted_keys).collect()),
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort_dyn();
            Value::Object(
                keys.into_iter()
                    .map(|k| (k.clone(), sorted_keys(&m[k])))
                    .collect(),
            )
        }
        other => other.clone(),
    }
}

/// Python `json.dumps(v, sort_keys=True)` with the other defaults (`", "` and `": "`, ASCII-escaped).
#[must_use]
pub fn py_json_dumps_sorted(v: &Value) -> String {
    py_json_dumps(&sorted_keys(v))
}

/// Python `json.dumps(v)` with its defaults: ASCII-escaped, `", "` and `": "` separators, keys in the order given.
#[must_use]
pub fn py_json_dumps(v: &Value) -> String {
    fn esc(s: &str, out: &mut String) {
        use std::fmt::Write;
        out.push('"');
        let mut buf = [0u16; 2];
        for c in s.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '\u{8}' => out.push_str("\\b"),
                '\u{c}' => out.push_str("\\f"),
                ' '..='~' => out.push(c),
                c => {
                    for u in c.encode_utf16(&mut buf) {
                        let _ = write!(out, "\\u{u:04x}");
                    }
                }
            }
        }
        out.push('"');
    }
    fn go(v: &Value, out: &mut String) {
        match v {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Number(n) => {
                if n.is_f64() {
                    out.push_str(&py_float_repr(n.as_f64().unwrap_or(0.0)));
                } else {
                    out.push_str(&n.to_string());
                }
            }
            Value::String(s) => esc(s, out),
            Value::Array(a) => {
                out.push('[');
                for (i, x) in a.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    go(x, out);
                }
                out.push(']');
            }
            Value::Object(m) => {
                out.push('{');
                for (i, (k, x)) in m.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    esc(k, out);
                    out.push_str(": ");
                    go(x, out);
                }
                out.push('}');
            }
        }
    }
    let mut out = String::new();
    go(v, &mut out);
    out
}

/// Python `json.dumps(v, indent=indent, ensure_ascii=ensure_ascii)`: with an indent, items one per line (`",\n"` + indent, `": "`
/// after a key, `[]` / `{}` for empty containers); without one, `", "` and `": "`. Keys in the order given.
#[must_use]
pub fn py_dumps(v: &Value, indent: Option<usize>, ensure_ascii: bool) -> String {
    fn esc(s: &str, ascii: bool, out: &mut String) {
        use std::fmt::Write;
        out.push('"');
        let mut buf = [0u16; 2];
        for c in s.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '\u{8}' => out.push_str("\\b"),
                '\u{c}' => out.push_str("\\f"),
                ' '..='~' => out.push(c),
                c if !ascii && c >= ' ' => out.push(c),
                c => {
                    for u in c.encode_utf16(&mut buf) {
                        let _ = write!(out, "\\u{u:04x}");
                    }
                }
            }
        }
        out.push('"');
    }
    fn nl(out: &mut String, indent: Option<usize>, level: usize) {
        if let Some(n) = indent {
            out.push('\n');
            out.push_str(&" ".repeat(n * level));
        }
    }
    fn go(v: &Value, indent: Option<usize>, ascii: bool, level: usize, out: &mut String) {
        let sep = if indent.is_some() { "," } else { ", " };
        match v {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Number(n) => {
                if n.is_f64() {
                    out.push_str(&py_float_repr(n.as_f64().unwrap_or(0.0)));
                } else {
                    out.push_str(&n.to_string());
                }
            }
            Value::String(s) => esc(s, ascii, out),
            Value::Array(a) if a.is_empty() => out.push_str("[]"),
            Value::Object(m) if m.is_empty() => out.push_str("{}"),
            Value::Array(a) => {
                out.push('[');
                for (i, x) in a.iter().enumerate() {
                    if i > 0 {
                        out.push_str(sep);
                    }
                    nl(out, indent, level + 1);
                    go(x, indent, ascii, level + 1, out);
                }
                nl(out, indent, level);
                out.push(']');
            }
            Value::Object(m) => {
                out.push('{');
                for (i, (k, x)) in m.iter().enumerate() {
                    if i > 0 {
                        out.push_str(sep);
                    }
                    nl(out, indent, level + 1);
                    esc(k, ascii, out);
                    out.push_str(": ");
                    go(x, indent, ascii, level + 1, out);
                }
                nl(out, indent, level);
                out.push('}');
            }
        }
    }
    let mut out = String::new();
    go(v, indent, ensure_ascii, 0, &mut out);
    out
}
