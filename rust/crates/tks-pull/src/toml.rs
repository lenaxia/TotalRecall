//! `tks_agent/tomlmini.py` (the reader the reference runs on Python 3.9, which has no `tomllib`): comments, `[table]` / `[a.b]` headers,
//! `key = value` with basic `"..."` (JSON escapes) and literal `'...'` strings, integers, floats, booleans, arrays (also over several
//! lines) and inline tables. Anything else is a [`TomlError`]. Tables keep their key order.

use serde_json::{Map, Value};
use std::sync::LazyLock;

use crate::pyrx::Regex;
use crate::pystr;

/// `tomlmini.TomlError` (a `ValueError`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TomlError(pub String);

impl std::fmt::Display for TomlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TomlError {}

type R<T> = Result<T, TomlError>;

fn err<T>(m: impl Into<String>) -> R<T> {
    Err(TomlError(m.into()))
}

static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::constant(r"[A-Za-z0-9_-]+", 0));
static NUM: LazyLock<Regex> =
    LazyLock::new(|| Regex::constant(r"[+-]?\d[\d_]*(\.\d[\d_]*)?([eE][+-]?\d+)?", 0));

fn strip_comment(line: &[char]) -> String {
    let mut out = String::new();
    let mut q: Option<char> = None;
    let mut i = 0;
    while i < line.len() {
        let c = line[i];
        if let Some(qc) = q {
            out.push(c);
            if c == '\\' && qc == '"' && i + 1 < line.len() {
                out.push(line[i + 1]);
                i += 1;
            } else if c == qc {
                q = None;
            }
        } else if c == '"' || c == '\'' {
            q = Some(c);
            out.push(c);
        } else if c == '#' {
            break;
        } else {
            out.push(c);
        }
        i += 1;
    }
    pystr::rstrip(&out).to_string()
}

fn balanced(s: &[char]) -> bool {
    let (mut depth, mut q, mut i) = (0i64, None::<char>, 0);
    while i < s.len() {
        let c = s[i];
        if let Some(qc) = q {
            if c == '\\' && qc == '"' {
                i += 1;
            } else if c == qc {
                q = None;
            }
        } else if c == '"' || c == '\'' {
            q = Some(c);
        } else if c == '[' || c == '{' {
            depth += 1;
        } else if c == ']' || c == '}' {
            depth -= 1;
        }
        i += 1;
    }
    depth <= 0
}

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

/// `tomlmini.loads(text)`.
pub fn loads(text: &str) -> R<Value> {
    let mut root = Map::new();
    let mut path: Vec<String> = Vec::new();
    let lines = pystr::splitlines(text);
    let mut i = 0;
    while i < lines.len() {
        let line = strip_comment(&chars(lines[i]));
        let line = pystr::strip(&line).to_string();
        i += 1;
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            if line.starts_with("[[") {
                return err("arrays of tables are not supported");
            }
            if !line.ends_with(']') {
                return err(format!("bad table header: {line}"));
            }
            path.clear();
            let inner: String = line[1..line.len() - 1].to_string();
            let mut cur = &mut root;
            for part in pystr::strip(&inner).split('.') {
                let part = pystr::strip(part);
                if !KEY.full(part) {
                    return err(format!("bad table name: {line}"));
                }
                let e = cur
                    .entry(part.to_string())
                    .or_insert_with(|| Value::Object(Map::new()));
                let Value::Object(m) = e else {
                    return err(format!("{part} is not a table"));
                };
                cur = m;
                path.push(part.to_string());
            }
            continue;
        }
        let lc = chars(&line);
        let Some(m) = KEY.match_at(&lc, 0) else {
            return err(format!("expected key = value: {}", pystr::head(&line, 40)));
        };
        let after: String = lc[m.end()..].iter().collect();
        if !pystr::lstrip(&after).starts_with('=') {
            return err(format!("expected key = value: {}", pystr::head(&line, 40)));
        }
        let key: String = lc[..m.end()].iter().collect();
        let mut rest = pystr::strip(&pystr::lstrip(&after)[1..]).to_string();
        while !balanced(&chars(&rest)) && i < lines.len() {
            rest.push(' ');
            rest.push_str(pystr::strip(&strip_comment(&chars(lines[i]))));
            i += 1;
        }
        let rc = chars(&rest);
        let (val, pos) = value(&rc, 0)?;
        if !pystr::strip(&rc[pos..].iter().collect::<String>()).is_empty() {
            return err(format!("unexpected text after the value of {key}"));
        }
        let mut cur = &mut root;
        for p in &path {
            match cur.get_mut(p) {
                Some(Value::Object(m)) => cur = m,
                _ => return err(format!("{p} is not a table")),
            }
        }
        if cur.contains_key(&key) {
            return err(format!("duplicate key {key}"));
        }
        cur.insert(key, val);
    }
    Ok(Value::Object(root))
}

fn ws(s: &[char], mut i: usize) -> usize {
    while i < s.len() && (s[i] == ' ' || s[i] == '\t') {
        i += 1;
    }
    i
}

fn value(s: &[char], i: usize) -> R<(Value, usize)> {
    let i = ws(s, i);
    let Some(&c) = s.get(i) else {
        return err("missing value");
    };
    match c {
        '"' => {
            let mut j = i + 1;
            while j < s.len() && s[j] != '"' {
                j += if s[j] == '\\' { 2 } else { 1 };
            }
            if j >= s.len() {
                return err("unterminated string");
            }
            let lit: String = s[i..=j].iter().collect();
            serde_json::from_str::<String>(&lit)
                .map(|v| (Value::String(v), j + 1))
                .or_else(|_| err("bad escape in string"))
        }
        '\'' => match s[i + 1..].iter().position(|x| *x == '\'') {
            Some(p) => Ok((Value::String(s[i + 1..i + 1 + p].iter().collect()), i + 2 + p)),
            None => err("unterminated string"),
        },
        '[' => {
            let mut out = Vec::new();
            let mut i = i + 1;
            loop {
                i = ws(s, i);
                if s.get(i) == Some(&']') {
                    return Ok((Value::Array(out), i + 1));
                }
                let (v, j) = value(s, i)?;
                out.push(v);
                i = ws(s, j);
                if s.get(i) == Some(&',') {
                    i += 1;
                } else if s.get(i) != Some(&']') {
                    return err("expected , or ] in array");
                }
            }
        }
        '{' => {
            let mut out = Map::new();
            let mut i = i + 1;
            loop {
                i = ws(s, i);
                if s.get(i) == Some(&'}') {
                    return Ok((Value::Object(out), i + 1));
                }
                let Some(m) = KEY.match_at(s, i) else {
                    return err("bad inline table key");
                };
                let k: String = s[i..m.end()].iter().collect();
                i = ws(s, m.end());
                if s.get(i) != Some(&'=') {
                    return err("expected = in inline table");
                }
                let (v, j) = value(s, i + 1)?;
                out.insert(k, v);
                i = ws(s, j);
                if s.get(i) == Some(&',') {
                    i += 1;
                } else if s.get(i) != Some(&'}') {
                    return err("expected , or } in inline table");
                }
            }
        }
        _ => {
            for (lit, v) in [("true", true), ("false", false)] {
                let l: Vec<char> = lit.chars().collect();
                if s.len() >= i + l.len() && s[i..i + l.len()] == l[..] {
                    return Ok((Value::Bool(v), i + l.len()));
                }
            }
            if let Some(m) = NUM.match_at(s, i) {
                let t: String = s[i..m.end()].iter().filter(|c| **c != '_').collect();
                let v = if m.span(1).is_some() || m.span(2).is_some() {
                    t.parse::<f64>()
                        .ok()
                        .and_then(serde_json::Number::from_f64)
                        .map(Value::Number)
                } else {
                    t.parse::<i64>().ok().map(Value::from)
                };
                return v
                    .map(|v| (v, m.end()))
                    .ok_or_else(|| TomlError(format!("cannot read value: {t}")));
            }
            err(format!(
                "cannot read value: {}",
                s[i..(i + 20).min(s.len())].iter().collect::<String>()
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn subset() {
        let v = loads("a = 1 # c\n[t.u]\nb = [\n 'x',\n \"y\\n\", ]\nc = {k = true, f = 1.5}\n")
            .unwrap_or_default();
        assert_eq!(
            v,
            json!({"a": 1, "t": {"u": {"b": ["x", "y\n"], "c": {"k": true, "f": 1.5}}}})
        );
        assert!(loads("[[x]]").is_err());
        assert!(loads("a = 1\na = 2").is_err());
    }
}
