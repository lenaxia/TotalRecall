//! Canonical JSON: sorted keys (by code point), compact separators, ASCII-escaped (Python
//! `json.dumps(sort_keys=True, ensure_ascii=True, separators=(",", ":"))`).

use crate::SortDyn;
use serde_json::Value;
use std::fmt::Write;

/// JSON string literal (with quotes) of UTF-16 code units, ASCII only: `"` `\` and the control characters are escaped the way
/// Python does (`\n`, `\r`, `\t`, `\b`, `\f`, else `\u00xx`), every non-ASCII unit is `\uxxxx` (lower-case hex), so astral
/// characters appear as surrogate pairs and lone surrogates are representable. U+007F is escaped too (Python escapes everything outside space..`~`).
#[must_use]
pub fn ascii_escape_units(units: &[u16]) -> String {
    let mut out = String::with_capacity(units.len() + 2);
    out.push('"');
    for &u in units {
        match u {
            0x22 => out.push_str("\\\""),
            0x5c => out.push_str("\\\\"),
            0x0a => out.push_str("\\n"),
            0x0d => out.push_str("\\r"),
            0x09 => out.push_str("\\t"),
            0x08 => out.push_str("\\b"),
            0x0c => out.push_str("\\f"),
            0x20..=0x7e => out.push(char::from(u8::try_from(u).unwrap_or(b'?'))),
            _ => {
                let _ = write!(out, "\\u{u:04x}");
            }
        }
    }
    out.push('"');
    out
}

fn escape_str(s: &str) -> String {
    let units: Vec<u16> = s.encode_utf16().collect();
    ascii_escape_units(&units)
}

/// Canonical JSON text of a value. Integers are written without exponent; floats use the shortest round-trip form of
/// `serde_json` (Python's `repr` differs for exponents such as `1e-07`; no contract compares floats, and results never carry
/// them).
#[must_use]
pub fn canonical_json(v: &Value) -> String {
    let mut out = String::new();
    write_value(v, &mut out);
    out
}

fn write_value(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => out.push_str(&escape_str(s)),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(x, out);
            }
            out.push(']');
        }
        Value::Object(m) => {
            // keys sorted by code point: Rust `str` ordering is UTF-8 byte order, which equals code point order
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort_dyn();
            out.push('{');
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&escape_str(k));
                out.push(':');
                if let Some(x) = m.get(k.as_str()) {
                    write_value(x, out);
                }
            }
            out.push('}');
        }
    }
}
