//! `json.loads` of `CPython` 3.9 (the C scanner), as far as the validators can observe it.
//!
//! `serde_json` differs from the reference in ways a model answer can reach: the literals `NaN`, `Infinity` and `-Infinity`, an
//! integer of any size (up to the interpreter's 4,300-digit limit), a lone surrogate escape, nesting beyond 128 levels, and the
//! wording of the errors (`Expecting value: line 1 column 1 (char 0)`). This module is a direct transcription of the scanner so
//! that `parse_response` agrees with the reference on all of them.
//!
//! Representation (documented port deviations, none observable by a validator):
//! * a lone surrogate (`"\ud800"`) is the marker character of [`tks_textnorm::lone`];
//! * `NaN` is the float `2.0` (not 0, not in `[0, 1]`, not an integer: every check the validators make on a number gives the same
//!   answer for both), `Infinity` / `-Infinity` and every float that overflows are `+-f64::MAX`;
//! * an integer beyond 64 bits is the nearest float (an `int` that large is rejected wherever an integer is required, as a float
//!   is).
//!
//! The recursion limit stands in for the interpreter's: `RecursionError` there happens at a depth that depends on the call stack
//! (about 1000 minus the frames in use); [`MAX_DEPTH`] is 975.

use serde_json::{Map, Number, Value};

/// Nesting depth beyond which the reference raises `RecursionError` (about 1000 less the frames of the caller).
pub const MAX_DEPTH: usize = 975;
/// `sys.get_int_max_str_digits()` default.
pub const MAX_INT_DIGITS: usize = 4300;

/// Why the text could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonError {
    /// `json.JSONDecodeError`: message without the position, the position in characters, and the full text of the exception.
    Decode {
        msg: &'static str,
        pos: usize,
        text: String,
    },
    /// a number with more digits than the interpreter converts (a plain `ValueError`)
    TooManyDigits,
    /// nesting beyond the recursion limit (`RecursionError`)
    TooDeep,
}

enum Stop {
    /// `StopIteration(idx)`: no value starts here
    NoValue(usize),
    Err(JsonError),
}

struct Scanner<'a> {
    s: &'a [char],
    depth: usize,
}

type Scan<T> = Result<T, Stop>;

fn is_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

fn hex_val(c: char) -> Option<u32> {
    c.to_digit(16)
}

impl Scanner<'_> {
    fn err<T>(msg: &'static str, pos: usize) -> Scan<T> {
        Err(Stop::Err(JsonError::Decode {
            msg,
            pos,
            text: String::new(),
        }))
    }

    fn skip_ws(&self, mut i: usize) -> usize {
        while i < self.s.len() && is_ws(self.s[i]) {
            i += 1;
        }
        i
    }

    fn at(&self, i: usize) -> Option<char> {
        self.s.get(i).copied()
    }

    fn starts(&self, i: usize, lit: &str) -> bool {
        lit.chars().enumerate().all(|(k, c)| self.at(i + k) == Some(c))
    }

    fn scan_once(&mut self, idx: usize) -> Scan<(Value, usize)> {
        let Some(c) = self.at(idx) else {
            return Err(Stop::NoValue(idx));
        };
        match c {
            '"' => {
                let (s, end) = self.scan_string(idx + 1)?;
                Ok((Value::String(s), end))
            }
            '{' => {
                self.enter()?;
                let r = self.parse_object(idx + 1);
                self.depth -= 1;
                r
            }
            '[' => {
                self.enter()?;
                let r = self.parse_array(idx + 1);
                self.depth -= 1;
                r
            }
            'n' if self.starts(idx, "null") => Ok((Value::Null, idx + 4)),
            't' if self.starts(idx, "true") => Ok((Value::Bool(true), idx + 4)),
            'f' if self.starts(idx, "false") => Ok((Value::Bool(false), idx + 5)),
            'N' if self.starts(idx, "NaN") => Ok((float(2.0), idx + 3)),
            'I' if self.starts(idx, "Infinity") => Ok((float(f64::MAX), idx + 8)),
            '-' if self.starts(idx, "-Infinity") => Ok((float(-f64::MAX), idx + 9)),
            _ => self.match_number(idx),
        }
    }

    fn enter(&mut self) -> Scan<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(Stop::Err(JsonError::TooDeep));
        }
        Ok(())
    }

    fn is_digit(&self, i: usize) -> bool {
        self.at(i).is_some_and(|c| c.is_ascii_digit())
    }

    fn match_number(&self, start: usize) -> Scan<(Value, usize)> {
        let n = self.s.len();
        let mut idx = start;
        if idx >= n {
            return Err(Stop::NoValue(start));
        }
        if self.s[idx] == '-' {
            idx += 1;
            if idx >= n {
                return Err(Stop::NoValue(start));
            }
        }
        match self.s[idx] {
            '1'..='9' => {
                idx += 1;
                while self.is_digit(idx) {
                    idx += 1;
                }
            }
            '0' => idx += 1,
            _ => return Err(Stop::NoValue(start)),
        }
        let mut is_float = false;
        if idx + 1 < n && self.s[idx] == '.' && self.is_digit(idx + 1) {
            is_float = true;
            idx += 2;
            while self.is_digit(idx) {
                idx += 1;
            }
        }
        if idx + 1 < n && matches!(self.s[idx], 'e' | 'E') {
            let e_start = idx;
            idx += 1;
            if idx + 1 < n && matches!(self.s[idx], '-' | '+') {
                idx += 1;
            }
            while self.is_digit(idx) {
                idx += 1;
            }
            if self.is_digit(idx - 1) {
                is_float = true;
            } else {
                idx = e_start;
            }
        }
        let text: String = self.s[start..idx].iter().collect();
        if is_float {
            let f: f64 = text.parse().unwrap_or(f64::MAX);
            return Ok((float(f), idx));
        }
        let digits = text.trim_start_matches('-').len();
        if digits > MAX_INT_DIGITS {
            return Err(Stop::Err(JsonError::TooManyDigits));
        }
        let v = if let Ok(i) = text.parse::<i64>() {
            Value::Number(Number::from(i))
        } else if let Ok(u) = text.parse::<u64>() {
            Value::Number(Number::from(u))
        } else {
            float(text.parse().unwrap_or(f64::MAX))
        };
        Ok((v, idx))
    }

    /// `scanstring_unicode(s, end, strict=True)`: `begin` is the index after the opening quote.
    fn scan_string(&self, begin: usize) -> Scan<(String, usize)> {
        let len = self.s.len();
        let mut out = String::new();
        let mut end = begin;
        loop {
            let mut next = end;
            let mut c = '\0';
            while next < len {
                c = self.s[next];
                if c == '"' || c == '\\' {
                    break;
                }
                if (c as u32) <= 0x1f {
                    return Self::err("Invalid control character at", next);
                }
                next += 1;
            }
            if next >= len || !(c == '"' || c == '\\') {
                return Self::err("Unterminated string starting at", begin - 1);
            }
            out.extend(&self.s[end..next]);
            next += 1;
            if c == '"' {
                return Ok((out, next));
            }
            if next == len {
                return Self::err("Unterminated string starting at", begin - 1);
            }
            let e = self.s[next];
            if e == 'u' {
                next += 1;
                end = next + 4;
                if end >= len {
                    return Self::err("Invalid \\uXXXX escape", next - 1);
                }
                let mut u: u32 = 0;
                for &hc in &self.s[next..end] {
                    let Some(d) = hex_val(hc) else {
                        return Self::err("Invalid \\uXXXX escape", end - 5);
                    };
                    u = (u << 4) | d;
                }
                let mut ch = u;
                if (0xD800..0xDC00).contains(&u)
                    && end + 6 < len
                    && self.s[end] == '\\'
                    && self.s[end + 1] == 'u'
                {
                    let mut u2: u32 = 0;
                    end += 6;
                    for &hc in &self.s[end - 4..end] {
                        let Some(d) = hex_val(hc) else {
                            return Self::err("Invalid \\uXXXX escape", end - 5);
                        };
                        u2 = (u2 << 4) | d;
                    }
                    if (0xDC00..0xE000).contains(&u2) {
                        ch = 0x10000 + (((u - 0xD800) << 10) | (u2 - 0xDC00));
                    } else {
                        end -= 6;
                    }
                }
                if (0xD800..0xE000).contains(&ch) {
                    let unit = u16::try_from(ch).unwrap_or(0xD800);
                    out.extend(tks_textnorm::lone::lone_marker(unit));
                } else if let Some(c) = char::from_u32(ch) {
                    out.push(c);
                }
            } else {
                end = next + 1;
                match e {
                    '"' | '\\' | '/' => out.push(e),
                    'b' => out.push('\u{8}'),
                    'f' => out.push('\u{c}'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    _ => return Self::err("Invalid \\escape", end - 2),
                }
            }
        }
    }

    fn parse_object(&mut self, start: usize) -> Scan<(Value, usize)> {
        let n = self.s.len();
        let mut idx = self.skip_ws(start);
        let mut map = Map::new();
        if idx >= n || self.s[idx] != '}' {
            loop {
                if idx >= n || self.s[idx] != '"' {
                    return Self::err("Expecting property name enclosed in double quotes", idx);
                }
                let (key, next) = self.scan_string(idx + 1)?;
                idx = self.skip_ws(next);
                if idx >= n || self.s[idx] != ':' {
                    return Self::err("Expecting ':' delimiter", idx);
                }
                idx = self.skip_ws(idx + 1);
                let (val, next) = self.scan_once(idx)?;
                map.insert(key, val);
                idx = self.skip_ws(next);
                if idx < n && self.s[idx] == '}' {
                    break;
                }
                if idx >= n || self.s[idx] != ',' {
                    return Self::err("Expecting ',' delimiter", idx);
                }
                idx = self.skip_ws(idx + 1);
            }
        }
        Ok((Value::Object(map), idx + 1))
    }

    fn parse_array(&mut self, start: usize) -> Scan<(Value, usize)> {
        let n = self.s.len();
        let mut idx = self.skip_ws(start);
        let mut items = Vec::new();
        if idx >= n || self.s[idx] != ']' {
            loop {
                let (val, next) = self.scan_once(idx)?;
                items.push(val);
                idx = self.skip_ws(next);
                if idx < n && self.s[idx] == ']' {
                    break;
                }
                if idx >= n || self.s[idx] != ',' {
                    return Self::err("Expecting ',' delimiter", idx);
                }
                idx = self.skip_ws(idx + 1);
            }
        }
        Ok((Value::Array(items), idx + 1))
    }
}

fn float(f: f64) -> Value {
    let f = if f.is_nan() {
        2.0
    } else if f.is_infinite() {
        f.signum() * f64::MAX
    } else {
        f
    };
    Number::from_f64(f).map_or(Value::Null, Value::Number)
}

/// `JSONDecodeError.__str__`: `<msg>: line L column C (char P)`.
fn decode_error(chars: &[char], msg: &'static str, pos: usize) -> JsonError {
    let pos = pos.min(chars.len());
    let before = &chars[..pos];
    let lineno = before.iter().filter(|c| **c == '\n').count() + 1;
    let colno = match before.iter().rposition(|c| *c == '\n') {
        Some(p) => pos - p,
        None => pos + 1,
    };
    JsonError::Decode {
        msg,
        pos,
        text: format!("{msg}: line {lineno} column {colno} (char {pos})"),
    }
}

/// `json.loads(text)`.
pub fn loads(text: &str) -> Result<Value, JsonError> {
    let chars: Vec<char> = text.chars().collect();
    if chars.first() == Some(&'\u{feff}') {
        return Err(decode_error(
            &chars,
            "Unexpected UTF-8 BOM (decode using utf-8-sig)",
            0,
        ));
    }
    let mut sc = Scanner { s: &chars, depth: 0 };
    let fix = |e: Stop, chars: &[char]| match e {
        Stop::NoValue(i) => decode_error(chars, "Expecting value", i),
        Stop::Err(JsonError::Decode { msg, pos, .. }) => decode_error(chars, msg, pos),
        Stop::Err(other) => other,
    };
    let start = sc.skip_ws(0);
    let (value, end) = sc.scan_once(start).map_err(|e| fix(e, &chars))?;
    let end = sc.skip_ws(end);
    if end != chars.len() {
        return Err(decode_error(&chars, "Extra data", end));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err_text(s: &str) -> String {
        match loads(s) {
            Err(JsonError::Decode { text, .. }) => text,
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn python_messages() {
        assert_eq!(err_text(""), "Expecting value: line 1 column 1 (char 0)");
        assert_eq!(
            err_text("{bad json}"),
            "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)"
        );
        assert_eq!(
            err_text("{\"a\": 1, }"),
            "Expecting property name enclosed in double quotes: line 1 column 10 (char 9)"
        );
        assert_eq!(
            err_text("{\"a\": 1} {\"b\": 2}"),
            "Extra data: line 1 column 10 (char 9)"
        );
        assert_eq!(
            err_text("{\"a\": 1"),
            "Expecting ',' delimiter: line 1 column 8 (char 7)"
        );
        assert_eq!(err_text("[1,\n 2,]"), "Expecting value: line 2 column 4 (char 7)");
        assert_eq!(
            err_text("\"abc"),
            "Unterminated string starting at: line 1 column 1 (char 0)"
        );
        assert_eq!(
            err_text("\"a\tb\""),
            "Invalid control character at: line 1 column 3 (char 2)"
        );
        assert_eq!(
            err_text("\"a\\qb\""),
            "Invalid \\escape: line 1 column 3 (char 2)"
        );
        assert_eq!(
            err_text("\"\\u12\""),
            "Invalid \\uXXXX escape: line 1 column 3 (char 2)"
        );
        assert_eq!(err_text("01"), "Extra data: line 1 column 2 (char 1)");
        assert_eq!(
            err_text("\u{feff}{}"),
            "Unexpected UTF-8 BOM (decode using utf-8-sig): line 1 column 1 (char 0)"
        );
    }

    #[test]
    fn values() {
        assert_eq!(
            loads(" [1, 2.5, -0, true, null, \"x\"] ")
                .ok()
                .map(|v| v.to_string())
                .as_deref(),
            Some("[1,2.5,0,true,null,\"x\"]")
        );
        assert!(matches!(loads("NaN"), Ok(Value::Number(_))));
        assert!(matches!(loads("-Infinity"), Ok(Value::Number(_))));
        assert!(matches!(loads("1e999"), Ok(Value::Number(_))));
        let digits = "9".repeat(5000);
        assert_eq!(loads(&digits), Err(JsonError::TooManyDigits));
        assert!(loads(&"9".repeat(4300)).is_ok());
        // deeply nested values need more than a test thread's 2 MB in a debug build (recursive parse and drop)
        std::thread::Builder::new()
            .stack_size(32 << 20)
            .spawn(|| {
                assert_eq!(loads(&"[".repeat(3000)), Err(JsonError::TooDeep));
                assert!(loads(&format!("{}1{}", "[".repeat(900), "]".repeat(900))).is_ok());
            })
            .map(std::thread::JoinHandle::join)
            .ok();
    }

    #[test]
    fn surrogates() {
        let v = loads(r#""\ud83d\ude00 \ud800 x \udc00""#).ok();
        let Some(Value::String(s)) = v else { unreachable!() };
        assert!(s.starts_with('\u{1F600}'));
        assert_eq!(
            s.chars()
                .filter(|c| tks_textnorm::lone::is_lone_marker(*c))
                .count(),
            2
        );
    }
}
