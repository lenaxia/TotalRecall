//! Python string and `re` semantics the rules depend on, over the Python-compatible engine of `tks-dates` (`pyre`): `re.sub`,
//! `re.split`, `str.splitlines`, `str.strip(chars)`, `str.casefold`, and a constant-pattern helper. Offsets are code points.

use std::sync::OnceLock;
pub use tks_dates::items::py::{chars, re_escape, rx, split_ws, strip};
use tks_dates::pyre::{Caps, Regex};

/// A constant pattern of the reference, compiled on first use with Python's own `re.I` folding.
#[derive(Debug)]
pub struct Rx {
    pub pattern: &'static str,
    pub icase: bool,
    cell: OnceLock<Regex>,
}

impl Rx {
    /// `re.compile(pattern, re.I if icase else 0)`; a pattern that does not compile never matches (the unit tests compile every
    /// constant with [`Rx::check`]).
    #[must_use]
    pub const fn new(pattern: &'static str, icase: bool) -> Self {
        Self {
            pattern,
            icase,
            cell: OnceLock::new(),
        }
    }

    pub fn get(&self) -> &Regex {
        self.cell.get_or_init(|| compile(self.pattern, self.icase))
    }

    /// The pattern compiles.
    pub fn check(&self) -> Result<(), String> {
        Regex::new_py(self.pattern, self.icase)
            .map(|_| ())
            .map_err(|e| format!("{}: {e}", self.pattern))
    }

    /// `pattern.search(text) is not None`.
    pub fn found(&self, text: &str) -> bool {
        self.get().search(&chars(text)).is_some()
    }

    /// `pattern.match(text)` with its code points (for group texts).
    pub fn match_at0(&self, text: &str) -> Option<(Vec<char>, Caps)> {
        let t = chars(text);
        let m = self.get().match_start(&t)?;
        Some((t, m))
    }

    /// `pattern.fullmatch(text) is not None`.
    pub fn full(&self, text: &str) -> bool {
        self.get().fullmatch(&chars(text)).is_some()
    }

    /// `pattern.sub(repl, text)` with a literal replacement.
    pub fn sub(&self, repl: &str, text: &str) -> String {
        sub(self.get(), repl, text)
    }
}

/// Compile a constant (`re.compile`) for [`Rx::new`].
#[must_use]
pub fn compile(pattern: &str, icase: bool) -> Regex {
    Regex::new_py(pattern, icase).unwrap_or_else(|_| Regex::never())
}

/// `re.sub(pattern, repl, text)` with a literal replacement (`\1` .. `\9` refer to groups).
#[must_use]
pub fn sub(re: &Regex, repl: &str, text: &str) -> String {
    let t = chars(text);
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    let rc: Vec<char> = repl.chars().collect();
    for m in re.find_all(&t) {
        out.extend(&t[pos..m.start()]);
        let mut i = 0;
        while i < rc.len() {
            if rc[i] == '\\' && i + 1 < rc.len() && rc[i + 1].is_ascii_digit() {
                let g = rc[i + 1] as usize - '0' as usize;
                if let Some((a, b)) = m.span(g) {
                    out.extend(&t[a..b]);
                }
                i += 2;
                continue;
            }
            out.push(rc[i]);
            i += 1;
        }
        pos = m.end();
    }
    out.extend(&t[pos..]);
    out
}

/// `re.split(pattern, text)` for a pattern without groups.
#[must_use]
pub fn split(re: &Regex, text: &str) -> Vec<String> {
    let t = chars(text);
    let mut out = Vec::new();
    let mut pos = 0;
    for m in re.find_all(&t) {
        if m.start() == m.end() && m.start() == pos && pos != 0 {
            continue;
        }
        out.push(t[pos..m.start()].iter().collect());
        pos = m.end();
    }
    out.push(t[pos..].iter().collect());
    out
}

/// `str.splitlines()`.
#[must_use]
pub fn splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if matches!(
            c,
            '\n' | '\r'
                | '\u{0b}'
                | '\u{0c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        ) {
            out.push(&s[start..i]);
            let mut next = i + c.len_utf8();
            if c == '\r' && it.peek().is_some_and(|(_, d)| *d == '\n') {
                it.next();
                next += 1;
            }
            start = next;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// `str.strip(chars)`.
#[must_use]
pub fn strip_chars<'a>(s: &'a str, set: &str) -> &'a str {
    s.trim_matches(|c| set.contains(c))
}

/// `str.casefold()`.
#[must_use]
pub fn casefold(s: &str) -> String {
    tks_textnorm::casefold(s)
}

/// `len(s)` (code points).
#[must_use]
pub fn plen(s: &str) -> usize {
    s.chars().count()
}

/// `s[a:b]` by code points.
#[must_use]
pub fn cslice(s: &str, a: usize, b: usize) -> String {
    s.chars().skip(a).take(b.saturating_sub(a)).collect()
}

/// `s.find(sub)` by code points (`-1` as `None`).
#[must_use]
pub fn find(s: &str, sub: &str) -> Option<usize> {
    s.find(sub).map(|b| s[..b].chars().count())
}

/// `str.isalpha()`.
#[must_use]
pub fn isalpha(s: &str) -> bool {
    !s.is_empty() && s.chars().all(char::is_alphabetic)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_and_sub_follow_python() {
        let r = compile(r",|&|/|\band\b", false);
        assert_eq!(split(&r, "A, B and C"), vec!["A", " B ", " C"]);
        let s = compile(r"\[([^\]]*)\]\([^)]*\)", false);
        assert_eq!(
            sub(&s, r"\1", "Hello [jdoe@](https://x/y) there"),
            "Hello jdoe@ there"
        );
        assert_eq!(splitlines("a\r\nb\n\nc\n"), vec!["a", "b", "", "c"]);
    }
}
