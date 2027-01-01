//! `tks-pyjson`: Python's `json.dumps` over an ordered [`serde_json::Value`] (keys in insertion order unless `sort_keys`), with the
//! options the Level-1 surfaces of the reference use:
//!
//! * [`dumps`]: `json.dumps(v)`: separators `", "` and `": "`, `ensure_ascii=True` (MCP stdio lines, derived idempotency keys);
//! * [`dumps_compact`]: `json.dumps(v, separators=(",", ":"))` (HTTP bodies), and with `ensure_ascii=False` (MCP write texts);
//! * [`dumps_indent`]: `json.dumps(v, indent=n)` (CLI `--json`, MCP text of an old protocol);
//! * [`Dumps`]: every combination.
//!
//! Strings escape as Python does: `"`, `\`, `\n`, `\r`, `\t`, `\b`, `\f`, other code points below U+0020 as `\u00XX`; with
//! `ensure_ascii` everything outside U+0020..U+007E is `\uXXXX` (astral code points as surrogate pairs). The marker of a lone surrogate
//! (`tks_textnorm::lone`, U+F0000 + offset) is written as its `\udXXX` escape in both modes. Floats are `repr(float)`, `NaN` and
//! `Infinity` as Python writes them.

use crate::SortDyn;
use crate::pyval::py_float_repr;
use serde_json::{Number, Value};
use std::fmt::Write as _;

/// The options of one `json.dumps` call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dumps {
    /// `separators[0]` (Python: `", "`, or `","` with an indent)
    pub item_sep: &'static str,
    /// `separators[1]`
    pub key_sep: &'static str,
    pub ensure_ascii: bool,
    pub sort_keys: bool,
    pub indent: Option<usize>,
    /// write the marker of a lone surrogate (`tks_textnorm::lone`, U+F0000 + offset) as its `\\udXXX` escape (the default); off,
    /// it is an ordinary code point (raw, or its surrogate pair under `ensure_ascii`), as the state-file writers of tks-store,
    /// tks-engine revisions and tks-tasks wrote it before simp-e (SE-1)
    pub lone: bool,
}

impl Default for Dumps {
    fn default() -> Self {
        Self {
            item_sep: ", ",
            key_sep: ": ",
            ensure_ascii: true,
            sort_keys: false,
            indent: None,
            lone: true,
        }
    }
}

impl Dumps {
    /// `separators=(",", ":")`
    #[must_use]
    pub fn compact() -> Self {
        Self {
            item_sep: ",",
            key_sep: ":",
            ..Self::default()
        }
    }

    #[must_use]
    pub fn ascii(mut self, on: bool) -> Self {
        self.ensure_ascii = on;
        self
    }

    /// see [`Dumps::lone`]
    #[must_use]
    pub fn lone(mut self, on: bool) -> Self {
        self.lone = on;
        self
    }

    #[must_use]
    pub fn sorted(mut self, on: bool) -> Self {
        self.sort_keys = on;
        self
    }

    /// `indent=n` (the item separator becomes `","`, as in Python when `separators` is not given)
    #[must_use]
    pub fn indent(mut self, n: usize) -> Self {
        self.indent = Some(n);
        if self.item_sep == ", " {
            self.item_sep = ",";
        }
        self
    }

    #[must_use]
    pub fn dumps(&self, v: &Value) -> String {
        let mut out = String::new();
        self.value(v, 0, Hints::NONE, &mut out);
        out
    }

    /// [`Dumps::dumps`] with key hints: in every object the keys of `first` come first, in that order, then the other keys in
    /// insertion order (or sorted, with `sort_keys`); below a key of `plain_under` no hints apply (the passes state files of
    /// tks-tasks, `json::write_json`).
    #[must_use]
    pub fn dumps_hinted(&self, v: &Value, first: &[&str], plain_under: &[&str]) -> String {
        let mut out = String::new();
        self.value(v, 0, Hints { first, plain_under }, &mut out);
        out
    }

    fn value(&self, v: &Value, level: usize, hints: Hints<'_>, out: &mut String) {
        match v {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Number(n) => number(n, out),
            Value::String(s) => escape(s, self.ensure_ascii, self.lone, out),
            Value::Array(a) => {
                if a.is_empty() {
                    out.push_str("[]");
                    return;
                }
                out.push('[');
                for (i, x) in a.iter().enumerate() {
                    self.sep(i, level + 1, out);
                    self.value(x, level + 1, hints, out);
                }
                self.close(level, out);
                out.push(']');
            }
            Value::Object(m) => {
                if m.is_empty() {
                    out.push_str("{}");
                    return;
                }
                out.push('{');
                let mut entries: Vec<(&String, &Value)> = Vec::with_capacity(m.len());
                for h in hints.first {
                    if let Some(e) = m.get_key_value(*h) {
                        entries.push(e);
                    }
                }
                let hinted = entries.len();
                entries.extend(m.iter().filter(|(k, _)| !hints.first.contains(&k.as_str())));
                if self.sort_keys {
                    entries[hinted..].sort_by_dyn(|a, b| a.0.cmp(b.0));
                }
                for (i, (k, x)) in entries.into_iter().enumerate() {
                    self.sep(i, level + 1, out);
                    escape(k, self.ensure_ascii, self.lone, out);
                    out.push_str(self.key_sep);
                    let below = if hints.plain_under.contains(&k.as_str()) {
                        Hints::NONE
                    } else {
                        hints
                    };
                    self.value(x, level + 1, below, out);
                }
                self.close(level, out);
                out.push('}');
            }
        }
    }

    fn sep(&self, i: usize, level: usize, out: &mut String) {
        if i > 0 {
            out.push_str(self.item_sep);
        }
        if let Some(n) = self.indent {
            out.push('\n');
            out.extend(std::iter::repeat_n(' ', n * level));
        }
    }

    fn close(&self, level: usize, out: &mut String) {
        if let Some(n) = self.indent {
            out.push('\n');
            out.extend(std::iter::repeat_n(' ', n * level));
        }
    }
}

/// The key hints of [`Dumps::dumps_hinted`].
#[derive(Clone, Copy)]
struct Hints<'a> {
    first: &'a [&'a str],
    plain_under: &'a [&'a str],
}

impl Hints<'_> {
    const NONE: Hints<'static> = Hints {
        first: &[],
        plain_under: &[],
    };
}

/// A `serde_json::Number` never holds NaN or an infinity (`Number::from_f64` refuses them; the `NaN` / `Infinity` arms are
/// Python's spelling should one ever appear).
fn number(n: &Number, out: &mut String) {
    if n.is_f64() {
        let f = n.as_f64().unwrap_or(0.0);
        if f.is_nan() {
            out.push_str("NaN");
        } else if f.is_infinite() {
            out.push_str(if f > 0.0 { "Infinity" } else { "-Infinity" });
        } else {
            out.push_str(&py_float_repr(f));
        }
    } else {
        out.push_str(&n.to_string());
    }
}

fn escape(s: &str, ascii: bool, lone: bool, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c if lone && (0xF_0000..=0xF_07FF).contains(&(c as u32)) => {
                let _ = write!(out, "\\u{:04x}", 0xD800 + (c as u32 - 0xF_0000));
            }
            ' '..='~' => out.push(c),
            c if ascii => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    let _ = write!(out, "\\u{u:04x}");
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `json.dumps(v)`
#[must_use]
pub fn dumps(v: &Value) -> String {
    Dumps::default().dumps(v)
}

/// `json.dumps(v, separators=(",", ":"), ensure_ascii=ascii)`
#[must_use]
pub fn dumps_compact(v: &Value, ascii: bool) -> String {
    Dumps::compact().ascii(ascii).dumps(v)
}

/// `json.dumps(v, indent=n)`
#[must_use]
pub fn dumps_indent(v: &Value, n: usize) -> String {
    Dumps::default().indent(n).dumps(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn matches_python() {
        let v = json!({"b": [1, 2.5, 1.0, null, true], "a": {"x": "é\u{1F600}\"\n\u{7f}"}, "e": [], "o": {}});
        assert_eq!(
            dumps(&v),
            r#"{"b": [1, 2.5, 1.0, null, true], "a": {"x": "\u00e9\ud83d\ude00\"\n\u007f"}, "e": [], "o": {}}"#
        );
        assert_eq!(
            dumps_compact(&v, false),
            "{\"b\":[1,2.5,1.0,null,true],\"a\":{\"x\":\"é\u{1F600}\\\"\\n\u{7f}\"},\"e\":[],\"o\":{}}"
        );
        assert_eq!(
            Dumps::default().sorted(true).dumps(&json!({"b": 1, "a": 2})),
            r#"{"a": 2, "b": 1}"#
        );
        assert_eq!(
            dumps_indent(&json!({"a": [1, {}], "b": []}), 1),
            "{\n \"a\": [\n  1,\n  {}\n ],\n \"b\": []\n}"
        );
        assert_eq!(dumps(&json!(1e-5)), "1e-05");
    }

    #[test]
    fn lone_marker_and_hints() {
        let v = json!({"z": "\u{F0001}", "stats": {"b": 1, "a": 2}, "a": [{"b": 1, "a": 2}]});
        assert_eq!(
            Dumps::compact().dumps(&v),
            r#"{"z":"\ud801","stats":{"b":1,"a":2},"a":[{"b":1,"a":2}]}"#
        );
        assert_eq!(
            Dumps::compact().ascii(false).lone(false).dumps(&v),
            "{\"z\":\"\u{F0001}\",\"stats\":{\"b\":1,\"a\":2},\"a\":[{\"b\":1,\"a\":2}]}"
        );
        assert_eq!(
            Dumps::compact().lone(false).dumps(&json!("\u{F0001}")),
            r#""\udb80\udc01""#
        );
        assert_eq!(
            Dumps::compact().dumps_hinted(&v, &["a", "x"], &["stats"]),
            r#"{"a":[{"a":2,"b":1}],"z":"\ud801","stats":{"b":1,"a":2}}"#
        );
    }
}
