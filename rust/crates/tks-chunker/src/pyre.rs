//! Python `re` compatibility helpers: patterns are written in Python syntax (so they can be compared with the reference line by
//! line) and translated to the `regex` crate by [`translate`].
//!
//! The differences that matter, and how they are closed:
//!
//! * `\s` / `\S` in Python (`str` patterns) is `str.isspace()`: Unicode `White_Space` plus U+001C..U+001F; the crate lacks the
//!   second range, so `\s` becomes `[\s\x1c-\x1f]`.
//! * `\w` / `\W` in Python is `isalnum()` or `_`: translated to `[\p{L}\p{N}_]` (Rust's `\w` also holds marks and joiners).
//! * `\d` is `Nd` in both; `.` excludes only `\n` in both; `$` is only used on text without `\n` (a line), where both agree.
//! * `\b` is left to the crate (Unicode `\w`); it differs from Python only for a combining mark right after an ASCII letter, a case the
//!   callers either hand-code or cannot reach.
//! * `re.I` uses the crate's simple case folding; Python additionally equates `i` with U+0130/U+0131 (and `[a-z]` with them).
//!   Documented difference, not exercised by any case.

use regex::Regex;
use std::fmt::Write as _;

const WS: &str = r"\s\x1c-\x1f";
const WORD: &str = r"\p{L}\p{N}_";

/// Translate the class shorthands of a Python pattern (see the module doc).
#[must_use]
pub fn translate(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len() + 16);
    let mut in_class = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            let n = chars[i + 1];
            i += 2;
            match (n, in_class) {
                ('s', true) => out.push_str(WS),
                ('s', false) => {
                    let _ = write!(out, "[{WS}]");
                }
                ('S', false) => {
                    let _ = write!(out, "[^{WS}]");
                }
                ('w', true) => out.push_str(WORD),
                ('w', false) => {
                    let _ = write!(out, "[{WORD}]");
                }
                ('W', _) => {
                    let _ = write!(out, "[^{WORD}]");
                }
                _ => {
                    out.push('\\');
                    out.push(n);
                }
            }
            continue;
        }
        if c == '[' && !in_class {
            in_class = true;
            out.push(c);
            i += 1;
            if chars.get(i) == Some(&'^') {
                out.push('^');
                i += 1;
            }
            continue;
        }
        if c == ']' && in_class {
            in_class = false;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Compile a Python-syntax pattern. `flags` is a prefix such as `(?i)` or `(?is)`.
///
/// The patterns are constants of this crate and are all compiled by the unit test `every_pattern_compiles`, so a failure here is a
/// programming error that no input can trigger.
#[must_use]
#[allow(clippy::expect_used)]
pub fn compile(pattern: &str, flags: &str) -> Regex {
    Regex::new(&format!("{flags}{}", translate(pattern))).expect("constant pattern of tks-chunker")
}

/// Declare a lazily compiled pattern: `py_regex!(NAME, r"...")` or `py_regex!(NAME, "(?i)", r"...")`.
macro_rules! py_regex {
    ($name:ident, $pat:expr) => {
        static $name: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| $crate::pyre::compile($pat, ""));
    };
    ($name:ident, $flags:expr, $pat:expr) => {
        static $name: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| $crate::pyre::compile($pat, $flags));
    };
}
pub(crate) use py_regex;

/// Python `str.strip()` / `isspace()` character test.
#[must_use]
pub fn is_space(c: char) -> bool {
    tks_textnorm::is_py_space(c)
}

/// `str.strip()`.
#[must_use]
pub fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// `not s.strip()`.
#[must_use]
pub fn is_blank(s: &str) -> bool {
    s.chars().all(is_space)
}

/// `len(s.split())`.
#[must_use]
pub fn word_count(s: &str) -> usize {
    s.split(is_space).filter(|w| !w.is_empty()).count()
}

/// Python `\w` for one character.
#[must_use]
pub fn is_word(c: char) -> bool {
    c == '_' || tks_textnorm::is_alnum(c)
}

/// Number of characters.
#[must_use]
pub fn clen(s: &str) -> usize {
    s.chars().count()
}

/// `rstrip("\r")`.
#[must_use]
pub fn rstrip_cr(s: &str) -> &str {
    s.trim_end_matches('\r')
}

/// `str.isalpha()` for one character: categories L*, i.e. alphanumeric by the reference definition and not a number (`Nd`, `Nl`, `No`).
#[must_use]
pub fn is_alpha(c: char) -> bool {
    tks_textnorm::is_alnum(c) && !c.is_numeric()
}

/// Byte offset of every character of a string (plus the end), for slicing by code point index and for turning match
/// offsets of the `regex` crate (bytes) back into the code point offsets the reference reports.
#[derive(Debug, Clone)]
pub struct CharMap {
    byte_of: Vec<usize>,
}

impl CharMap {
    #[must_use]
    pub fn new(s: &str) -> Self {
        let mut byte_of: Vec<usize> = s.char_indices().map(|(b, _)| b).collect();
        byte_of.push(s.len());
        Self { byte_of }
    }

    /// Number of characters.
    #[must_use]
    pub fn len(&self) -> usize {
        self.byte_of.len() - 1
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Byte offset of character `i` (clamped to the end).
    #[must_use]
    pub fn byte(&self, i: usize) -> usize {
        self.byte_of[i.min(self.len())]
    }

    /// Character index of the character starting at byte `b` (or the number of characters before it).
    #[must_use]
    pub fn char_at(&self, b: usize) -> usize {
        match self.byte_of.binary_search(&b) {
            Ok(i) | Err(i) => i,
        }
    }

    /// `text[a:b]` by character index.
    #[must_use]
    pub fn slice<'a>(&self, text: &'a str, a: usize, b: usize) -> &'a str {
        &text[self.byte(a)..self.byte(b.max(a))]
    }
}

/// One block found by [`html_blocks`]: byte spans of the whole match and of the inner text.
#[derive(Debug, Clone, Copy)]
pub struct Block {
    pub start: usize,
    pub end: usize,
    pub inner_start: usize,
    pub inner_end: usize,
}

/// `re.finditer(r"<NAME\b[^>]*>(.*?)</CLOSE\s*>", text, re.I | re.S)` (`attrs = true`, the layout detectors' row and cell patterns) or
/// `re.finditer(r"<NAME\b.*?</CLOSE\s*>", text, re.I | re.S)` (`attrs = false`, the chunker's row pattern), hand-coded so that `\b` is
/// Python's (the character after the tag name must not be `isalnum()` or `_`). `open` finds `<name` case-insensitively and `close`
/// the closing tag.
#[must_use]
pub fn html_blocks(text: &str, open: &Regex, close: &Regex, attrs: bool) -> Vec<Block> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos <= text.len() {
        let Some(m) = open.find_at(text, pos) else { break };
        let boundary = text[m.end()..].chars().next().is_none_or(|c| !is_word(c));
        if !boundary {
            pos = m.start() + 1;
            while !text.is_char_boundary(pos) {
                pos += 1;
            }
            continue;
        }
        let inner_start = if attrs {
            let Some(gt) = text[m.end()..].find('>').map(|g| m.end() + g) else {
                break;
            };
            gt + 1
        } else {
            m.end()
        };
        let Some(c) = close.find_at(text, inner_start) else {
            break;
        };
        out.push(Block {
            start: m.start(),
            end: c.end(),
            inner_start,
            inner_end: c.start(),
        });
        pos = c.end();
    }
    out
}

/// Python `round(x, 2)` on a float (exact decimal expansion, ties to even, as `{:.2}` does).
#[must_use]
pub fn round2(x: f64) -> f64 {
    format!("{x:.2}").parse().unwrap_or(x)
}
