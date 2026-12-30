//! Python `str` predicates the rules use.

use tks_candidates::pychars;
use unicode_general_category::{GeneralCategory, get_general_category};

fn cased(c: char) -> bool {
    c.is_lowercase() || c.is_uppercase() || get_general_category(c) == GeneralCategory::TitlecaseLetter
}

/// `s.islower()`: at least one cased character and no cased character that is not lowercase.
pub fn islower(s: &str) -> bool {
    let mut any = false;
    for c in s.chars() {
        if cased(c) {
            if !c.is_lowercase() {
                return false;
            }
            any = true;
        }
    }
    any
}

/// `c.isupper()` of one character.
pub fn char_isupper(c: char) -> bool {
    c.is_uppercase()
}

/// `c.islower()` of one character.
pub fn char_islower(c: char) -> bool {
    c.is_lowercase()
}

/// `s.isalpha()`.
pub fn isalpha(s: &str) -> bool {
    pychars::str_isalpha(s)
}

/// `c.isdigit()`.
pub fn char_isdigit(c: char) -> bool {
    pychars::is_digit(c)
}

/// `s.strip()` (Python whitespace).
pub fn strip(s: &str) -> &str {
    s.trim_matches(tks_textnorm::is_py_space)
}

/// `s.split()[0]`, or `""`.
pub fn first_word(s: &str) -> &str {
    s.split(tks_textnorm::is_py_space)
        .find(|w| !w.is_empty())
        .unwrap_or("")
}

/// `int(s)` of a run of regex `\d` digits (category Nd, any script): Nd code points come in runs of whole decimal blocks, each starting
/// at its zero, so a digit's value is its distance from the run's start modulo ten.
pub fn int_digits(s: &str) -> Option<i64> {
    let mut v: i64 = 0;
    for c in s.chars() {
        if !pychars::is_decimal(c) {
            return None;
        }
        let cp = c as u32;
        let mut start = cp;
        while start > 0 && char::from_u32(start - 1).is_some_and(pychars::is_decimal) {
            start -= 1;
        }
        v = v.checked_mul(10)?.checked_add(i64::from((cp - start) % 10))?;
    }
    Some(v)
}
