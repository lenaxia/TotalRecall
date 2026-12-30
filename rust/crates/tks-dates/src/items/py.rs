//! Small Python string semantics the rules depend on: `" ".join(s.split())`, `str.strip()`, `re.escape`, and a cache of compiled
//! patterns built from data (a subject's names).

use crate::pyre::Regex;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use tks_textnorm::is_py_space;

/// `" ".join(s.split())`: runs of `str.isspace()` characters become one space, the ends are stripped.
#[must_use]
pub fn join_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for w in s.split(is_py_space).filter(|w| !w.is_empty()) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    out
}

/// `s.split()`: the whitespace-separated words.
#[must_use]
pub fn split_ws(s: &str) -> Vec<&str> {
    s.split(is_py_space).filter(|w| !w.is_empty()).collect()
}

/// `str.strip()`.
#[must_use]
pub fn strip(s: &str) -> &str {
    s.trim_matches(is_py_space)
}

/// `str.rstrip()`.
#[must_use]
pub fn rstrip(s: &str) -> &str {
    s.trim_end_matches(is_py_space)
}

/// `re.escape` of Python 3.7+: a backslash before each of `()[]{}?*+-|^$\.&~#` and the whitespace `space \t \n \r \v \f`.
#[must_use]
pub fn re_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        if "()[]{}?*+-|^$\\.&~# \t\n\r\u{b}\u{c}".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A string as a vector of code points (pyre matches on `&[char]`).
#[must_use]
pub fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

/// `text[a:b]` of a code point vector as a `String`.
#[must_use]
pub fn slice(t: &[char], a: usize, b: usize) -> String {
    t[a.min(t.len())..b.min(t.len())].iter().collect()
}

const CACHE_MAX: usize = 4096;

thread_local! {
    static CACHE: RefCell<HashMap<(String, bool), Rc<Regex>>> = RefCell::new(HashMap::new());
}

/// A compiled pattern built at run time (`re.compile(pattern, re.I if icase else 0)` with Python's own folding), memoised per thread.
/// A pattern that does not compile matches nothing (only data-built patterns come here; every one is escaped).
#[must_use]
pub fn rx(pattern: &str, icase: bool) -> Rc<Regex> {
    CACHE.with(|c| {
        let key = (pattern.to_string(), icase);
        if let Some(r) = c.borrow().get(&key) {
            return Rc::clone(r);
        }
        let r = Rc::new(Regex::new_py(pattern, icase).unwrap_or_else(|_| Regex::never()));
        let mut m = c.borrow_mut();
        if m.len() >= CACHE_MAX {
            m.clear();
        }
        m.insert(key, Rc::clone(&r));
        r
    })
}

/// `re.search(pattern, text, flags)` is not None.
#[must_use]
pub fn found(pattern: &str, icase: bool, text: &str) -> bool {
    rx(pattern, icase).search(&chars(text)).is_some()
}

/// A constant pattern of the reference, compiled once (a unit test proves every constant compiles).
#[must_use]
pub fn constant(pattern: &str, icase: bool) -> Regex {
    Regex::new_py(pattern, icase).unwrap_or_else(|_| Regex::never())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_and_join() {
        assert_eq!(re_escape("a b.c-d"), "a\\ b\\.c\\-d");
        assert_eq!(join_ws("  a \u{a0} b\n"), "a b");
        assert_eq!(join_ws("a\u{200b}b"), "a\u{200b}b");
    }
}
