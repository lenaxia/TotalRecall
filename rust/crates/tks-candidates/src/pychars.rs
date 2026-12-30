//! Python `str` character predicates the matcher relies on (`isalpha`, `isdigit`, `\d`, `\w`).
//!
//! Defined by general category so they do not depend on Rust's wider `Alphabetic` property; the digit table of
//! `isdigit` (digit-valued `No` characters such as superscripts and circled digits) was generated from Python 3.9 / Unicode 13
//! (`unicodedata.digit(c, None) is not None and category != "Nd"`).

use unicode_general_category::{GeneralCategory, get_general_category};

/// `isdigit()` characters that are not `Nd` (Unicode 13.0): inclusive code point ranges.
const EXTRA_DIGITS: [(u32, u32); 20] = [
    (0xB2, 0xB3),
    (0xB9, 0xB9),
    (0x1369, 0x1371),
    (0x19DA, 0x19DA),
    (0x2070, 0x2070),
    (0x2074, 0x2079),
    (0x2080, 0x2089),
    (0x2460, 0x2468),
    (0x2474, 0x247C),
    (0x2488, 0x2490),
    (0x24EA, 0x24EA),
    (0x24F5, 0x24FD),
    (0x24FF, 0x24FF),
    (0x2776, 0x277E),
    (0x2780, 0x2788),
    (0x278A, 0x2792),
    (0x10A40, 0x10A43),
    (0x10E60, 0x10E68),
    (0x11052, 0x1105A),
    (0x1F100, 0x1F10A),
];

/// Regex `\d` (str patterns) and `str.isdecimal()`: category `Nd`.
#[must_use]
pub fn is_decimal(c: char) -> bool {
    get_general_category(c) == GeneralCategory::DecimalNumber
}

/// `str.isdigit()` for one character.
#[must_use]
pub fn is_digit(c: char) -> bool {
    if is_decimal(c) {
        return true;
    }
    let cp = c as u32;
    EXTRA_DIGITS.iter().any(|&(a, b)| (a..=b).contains(&cp))
}

/// `str.isalpha()` for one character: categories Lu, Ll, Lt, Lm, Lo.
#[must_use]
pub fn is_alpha(c: char) -> bool {
    use GeneralCategory::{LowercaseLetter, ModifierLetter, OtherLetter, TitlecaseLetter, UppercaseLetter};
    matches!(
        get_general_category(c),
        UppercaseLetter | LowercaseLetter | TitlecaseLetter | ModifierLetter | OtherLetter
    )
}

/// Regex `\w` (str patterns): `isalnum()` or underscore.
#[must_use]
pub fn is_word(c: char) -> bool {
    c == '_' || tks_textnorm::is_alnum(c)
}

/// `s.isdigit()`: non-empty and every character a digit.
#[must_use]
pub fn str_isdigit(s: &str) -> bool {
    !s.is_empty() && s.chars().all(is_digit)
}

/// `s.isalpha()`: non-empty and every character a letter.
#[must_use]
pub fn str_isalpha(s: &str) -> bool {
    !s.is_empty() && s.chars().all(is_alpha)
}

/// Number of Unicode scalar values (Python `len`).
#[must_use]
pub fn clen(s: &str) -> usize {
    s.chars().count()
}
