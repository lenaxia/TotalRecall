//! Text semantics in ONE place (port of `tks/textnorm.py`, the reference).
//!
//! Everything that compares, verifies, matches or locates text goes through this crate. The normative text is the module
//! docstring of the Python reference and the cases `conformance/cases/textnorm.*.jsonl`; the summary:
//!
//! 1. **Newlines** ([`normalize_newlines`], [`decode_bytes`]): CRLF and lone CR become LF once, where a document enters the
//!    system. U+2028, U+2029 and U+0085 are not newlines.
//! 2. **Whitespace** ([`is_ws`], [`collapse_ws`], [`words`]): Python `str.isspace()` (includes U+001C..U+001F and U+0085, which
//!    Rust's `char::is_whitespace` does not) plus U+200B, U+2060, U+FEFF. ZWNJ/ZWJ and bidi controls are not whitespace.
//! 3. **Quotes** ([`quote_in_text`], [`find_quote`]): whitespace-insensitive, NFC, case-sensitive.
//! 4. **Offsets** ([`from_char_offset`], [`to_char_offset`], [`CharIndex`]): Unicode scalar values, converted at the boundary.
//! 5. **Keys** ([`match_key`], [`loose_key`]): identity key and fuzzy key.
//!
//! # Unicode version
//!
//! The reference runs on Unicode 13.0.0 (Python 3.9.25). This crate uses `unicode-normalization` (NFC/NFD/NFKD/ccc),
//! `caseless` (full case folding) and `unicode-general-category`, which ship newer tables ([`unicode_versions`]). Results differ
//! from the reference only for code points assigned after 13.0 (or whose properties changed after 13.0). The ignored test
//! `unicode_differential` (`TKS_PY_DIFF=1`) compares every code point against a Python 3.9 process and lists the differences.

pub mod kind;
pub mod lone;

use tks_core::Fault;
use unicode_general_category::{GeneralCategory, get_general_category};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::canonical_combining_class;

/// Zero-width code points treated as whitespace: ZERO WIDTH SPACE, WORD JOINER, ZERO WIDTH NO-BREAK SPACE (BOM).
pub const ZERO_WIDTH_WS: [char; 3] = ['\u{200b}', '\u{2060}', '\u{feff}'];

/// Versions of the Unicode data compiled into the dependencies: `(normalization, case folding, general category)`.
/// The reference is 13.0.0.
#[must_use]
pub fn unicode_versions() -> [(&'static str, (u64, u64, u64)); 3] {
    let n = unicode_normalization::UNICODE_VERSION;
    [
        (
            "unicode-normalization",
            (u64::from(n.0), u64::from(n.1), u64::from(n.2)),
        ),
        ("caseless", caseless::UNICODE_VERSION),
        (
            "unicode-general-category",
            unicode_general_category::UNICODE_VERSION,
        ),
    ]
}

// ---------------------------------------------------------------------------------------------
// newlines + reading
// ---------------------------------------------------------------------------------------------

/// CRLF and lone CR -> LF.
#[must_use]
pub fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// UTF-8 (one leading BOM dropped; invalid bytes become U+FFFD), then normalised newlines.
#[must_use]
pub fn decode_bytes(data: &[u8]) -> String {
    let data = data.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(data);
    normalize_newlines(&String::from_utf8_lossy(data))
}

// ---------------------------------------------------------------------------------------------
// whitespace
// ---------------------------------------------------------------------------------------------

/// Whitespace as defined by the reference: `str.isspace()` plus the three zero-width code points.
///
/// Rust's `char::is_whitespace` is the Unicode `White_Space` property; Python's `isspace` additionally accepts
/// U+001C..U+001F (bidi class B/S).
#[must_use]
pub fn is_ws(c: char) -> bool {
    is_py_space(c) || ZERO_WIDTH_WS.contains(&c)
}

/// Python's `\s` for `str` patterns and `str.isspace()`: Unicode `White_Space` plus U+001C..U+001F, **without** the three
/// zero-width code points of [`is_ws`]. Use this where the reference uses a regex `\s`, `strip()` or `split()`.
#[must_use]
pub fn is_py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// `str.strip()` with no argument (both ends, [`is_py_space`]).
#[must_use]
pub fn py_strip(s: &str) -> &str {
    s.trim_matches(is_py_space)
}

/// At most `n` characters: `t` itself, or its first `n - 1` characters and an ellipsis (U+2026), no trimming. The one clip of the lean
/// rows and pages (recall, MCP).
#[must_use]
pub fn clip_ellipsis(t: &str, n: usize) -> String {
    if t.char_indices().nth(n).is_none() {
        return t.to_string();
    }
    let end = t
        .char_indices()
        .nth(n.saturating_sub(1))
        .map_or(t.len(), |(i, _)| i);
    format!("{}\u{2026}", &t[..end])
}

/// Runs of whitespace become one space; the result is stripped.
#[must_use]
pub fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pending = false;
    for c in s.chars() {
        if is_ws(c) {
            pending = true;
        } else {
            if pending && !out.is_empty() {
                out.push(' ');
            }
            pending = false;
            out.push(c);
        }
    }
    out
}

/// Whitespace-separated words (same whitespace definition as [`collapse_ws`]).
#[must_use]
pub fn words(s: &str) -> Vec<String> {
    let c = collapse_ws(s);
    if c.is_empty() {
        Vec::new()
    } else {
        c.split(' ').map(str::to_string).collect()
    }
}

// ---------------------------------------------------------------------------------------------
// Unicode forms and keys
// ---------------------------------------------------------------------------------------------

#[must_use]
pub fn nfc(s: &str) -> String {
    s.nfc().collect()
}

#[must_use]
pub fn nfd(s: &str) -> String {
    s.nfd().collect()
}

#[must_use]
pub fn nfkd(s: &str) -> String {
    s.nfkd().collect()
}

/// Full Unicode case folding (`str.casefold()`): locale independent, no normalisation.
#[must_use]
pub fn casefold(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_lowercase(); // ASCII folds to its lowercase: the hot path of the read side
    }
    caseless::default_case_fold_str(s)
}

/// Identity key for aliases, surfaces and claims: `NFC(NFD(casefold(NFD(s))))` with whitespace collapsed
/// (Unicode D145 canonical caseless form). No accent stripping, no punctuation removal.
#[must_use]
pub fn match_key(s: &str) -> String {
    let folded = casefold(&nfd(s));
    collapse_ws(&nfc(&nfd(&folded)))
}

/// Python `str.isalnum()` as the reference uses it: categories L* (`isalpha`) and N* (`isdecimal`/`isdigit`/`isnumeric`).
///
/// Rust's `char::is_alphanumeric` is wider (Alphabetic includes `Other_Alphabetic` marks and circled letters), so the general
/// category is used instead. `unicode_differential` proves equality with Python over all code points of Unicode 13.
#[must_use]
pub fn is_alnum(c: char) -> bool {
    use GeneralCategory::{
        DecimalNumber, LetterNumber, LowercaseLetter, ModifierLetter, OtherLetter, OtherNumber,
        TitlecaseLetter, UppercaseLetter,
    };
    matches!(
        get_general_category(c),
        UppercaseLetter
            | LowercaseLetter
            | TitlecaseLetter
            | ModifierLetter
            | OtherLetter
            | DecimalNumber
            | LetterNumber
            | OtherNumber
    )
}

/// General category `M*` (Mn, Mc, Me).
#[must_use]
pub fn is_mark(c: char) -> bool {
    matches!(
        get_general_category(c),
        GeneralCategory::NonspacingMark | GeneralCategory::SpacingMark | GeneralCategory::EnclosingMark
    )
}

/// Fuzzy-matcher key: NFKD, characters with a non-zero canonical combining class dropped, casefold, apostrophes (U+0027,
/// U+2019) deleted (or, with `keep_apostrophes`, turned into separators), every other run of characters that are neither
/// letters/digits nor marks becomes one space. Letters and digits of any script are kept. No Turkish special casing.
#[must_use]
pub fn loose_key(s: &str, keep_apostrophes: bool) -> String {
    if s.is_ascii() {
        // ASCII: NFKD and the combining-class filter change nothing, casefold is lowercase, letters and digits are the alphanumerics
        let mut out = String::with_capacity(s.len());
        let mut pending = false;
        for b in s.bytes() {
            if !keep_apostrophes && b == b'\'' {
                continue;
            }
            if b.is_ascii_alphanumeric() {
                if pending && !out.is_empty() {
                    out.push(' ');
                }
                pending = false;
                out.push(char::from(b.to_ascii_lowercase()));
            } else {
                pending = true;
            }
        }
        return out;
    }
    let stripped: String = s.nfkd().filter(|c| canonical_combining_class(*c) == 0).collect();
    let mut folded = casefold(&stripped);
    if !keep_apostrophes {
        folded.retain(|c| c != '\'' && c != '\u{2019}');
    }
    let mut out = String::with_capacity(folded.len());
    let mut pending = false;
    for c in folded.chars() {
        if is_alnum(c) || is_mark(c) {
            if pending && !out.is_empty() {
                out.push(' ');
            }
            pending = false;
            out.push(c);
        } else {
            pending = true;
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// quotes
// ---------------------------------------------------------------------------------------------

/// `collapse_ws(NFC(s))`.
#[must_use]
pub fn quote_key(s: &str) -> String {
    collapse_ws(&nfc(s))
}

/// Is `quote` verbatim in `text`? Whitespace-insensitive, NFC, case- and punctuation-sensitive. An empty quote is never verbatim.
#[must_use]
pub fn quote_in_text(quote: &str, text: &str) -> bool {
    let k = quote_key(quote);
    !k.is_empty() && text_key_memo(text).contains(&k)
}

type KeyMemo = Vec<(String, std::rc::Rc<String>)>;

thread_local! {
    /// The last few long texts with their `quote_key`: the quotes of one document are checked against the same text dozens of
    /// times, and normalising a whole document each time was the dearest part of `validate_record`. Pure function of the text.
    static KEY_MEMO: std::cell::RefCell<KeyMemo> = const { std::cell::RefCell::new(Vec::new()) };
}

fn text_key_memo(text: &str) -> std::rc::Rc<String> {
    if text.len() < 2048 {
        return std::rc::Rc::new(quote_key(text));
    }
    KEY_MEMO.with(|m| {
        let mut m = m.borrow_mut();
        if let Some((_, k)) = m.iter().find(|(t, _)| t == text) {
            return std::rc::Rc::clone(k);
        }
        let k = std::rc::Rc::new(quote_key(text));
        if m.len() >= 4 {
            m.remove(0);
        }
        m.push((text.to_string(), std::rc::Rc::clone(&k)));
        k
    })
}

fn match_words_at(t: &[char], p: usize, ws: &[Vec<char>]) -> Option<usize> {
    let mut pos = p;
    for (i, w) in ws.iter().enumerate() {
        if i > 0 {
            let before = pos;
            while pos < t.len() && is_ws(t[pos]) {
                pos += 1;
            }
            if pos == before {
                return None;
            }
        }
        let end = pos.checked_add(w.len())?;
        if t.get(pos..end)? != w.as_slice() {
            return None;
        }
        pos = end;
    }
    Some(pos)
}

/// `(start, end)` in code points of a whitespace-insensitive occurrence of `quote` in `text` at or after `start`.
///
/// Like the reference it also tries the NFC and NFD spelling of the quote (in that order, the first spelling that matches
/// wins, not the earliest match), so a document stored decomposed still locates an NFC quote. Zero-width characters inside a
/// word are not removed. A negative `start` is 0; a `start` past the end finds nothing.
#[must_use]
pub fn find_quote(text: &str, quote: &str, start: i64) -> Option<(usize, usize)> {
    let t: Vec<char> = text.chars().collect();
    let from = usize::try_from(start.max(0)).unwrap_or(usize::MAX);
    let mut seen: Vec<String> = Vec::new();
    for form in [quote.to_string(), nfc(quote), nfd(quote)] {
        if seen.contains(&form) {
            continue;
        }
        let ws: Vec<Vec<char>> = words(&form).iter().map(|w| w.chars().collect()).collect();
        if ws.is_empty() {
            continue;
        }
        seen.push(form);
        let mut p = from;
        while p <= t.len() {
            // first word must start here; cheap pre-check on its first char
            if t.get(p) == ws[0].first()
                && let Some(end) = match_words_at(&t, p, &ws)
            {
                return Some((p, end));
            }
            p += 1;
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------
// offsets
// ---------------------------------------------------------------------------------------------

/// Unit of an offset exchanged with a client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OffsetUnit {
    /// UTF-8 bytes.
    Utf8,
    /// UTF-16 code units (JavaScript).
    Utf16,
    /// Unicode scalar values (what the system stores).
    Char,
}

impl OffsetUnit {
    /// Parse the wire name (`utf8`, `utf16`, `char`).
    pub fn parse(name: &str) -> Result<Self, Fault> {
        match name {
            "utf8" => Ok(Self::Utf8),
            "utf16" => Ok(Self::Utf16),
            "char" => Ok(Self::Char),
            other => Err(Fault::invalid_value(format!("unknown unit {other:?}"))),
        }
    }

    fn width(self, c: char) -> usize {
        match self {
            Self::Utf8 => c.len_utf8(),
            Self::Utf16 => c.len_utf16(),
            Self::Char => 1,
        }
    }
}

fn char_len(text: &str) -> usize {
    text.chars().count()
}

/// `textnorm.tail`: the last `n` items of a sequence. `n <= 0` is EMPTY (`seq[-0:]` is the whole sequence in Python and a negative `n`
/// drops the first `|n|` items; no caller means either: D35).
#[must_use]
pub fn tail<T>(seq: &[T], n: i64) -> &[T] {
    let Ok(n) = usize::try_from(n) else {
        return &seq[seq.len()..];
    };
    if n == 0 {
        return &seq[seq.len()..];
    }
    &seq[seq.len().saturating_sub(n)..]
}

/// [`tail`] of a string, counted in code points.
#[must_use]
pub fn tail_str(s: &str, n: i64) -> String {
    let chars: Vec<char> = s.chars().collect();
    tail(&chars, n).iter().collect()
}

/// Code point index -> offset in `unit`. `out_of_range` outside `0..=len`.
pub fn from_char_offset(text: &str, idx: i64, unit: OffsetUnit) -> Result<usize, Fault> {
    let len = char_len(text);
    let i = usize::try_from(idx)
        .ok()
        .filter(|i| *i <= len)
        .ok_or_else(|| Fault::out_of_range(format!("offset {idx} outside 0..{len}")))?;
    Ok(text.chars().take(i).map(|c| unit.width(c)).sum())
}

/// Same, with the unit given by wire name; checks happen in the reference's order (range first, then the unit), which is
/// observable for an invalid unit with an out-of-range index.
pub fn from_char_offset_named(text: &str, idx: i64, unit: &str) -> Result<usize, Fault> {
    let len = char_len(text);
    let i = usize::try_from(idx)
        .ok()
        .filter(|i| *i <= len)
        .ok_or_else(|| Fault::out_of_range(format!("offset {idx} outside 0..{len}")))?;
    let unit = OffsetUnit::parse(unit)?;
    Ok(text.chars().take(i).map(|c| unit.width(c)).sum())
}

/// Offset in `unit` -> code point index. `out_of_range` outside the text, `invalid_value` when the offset falls inside one
/// character.
pub fn to_char_offset(text: &str, offset: i64, unit: OffsetUnit) -> Result<usize, Fault> {
    if unit == OffsetUnit::Char {
        let len = char_len(text);
        return usize::try_from(offset)
            .ok()
            .filter(|o| *o <= len)
            .ok_or_else(|| Fault::out_of_range(format!("offset {offset} outside 0..{len}")));
    }
    let target =
        usize::try_from(offset).map_err(|_| Fault::out_of_range(format!("offset {offset} is negative")))?;
    let mut pos = 0usize;
    for (i, c) in text.chars().enumerate() {
        if pos == target {
            return Ok(i);
        }
        if pos > target {
            return Err(Fault::invalid_value(format!(
                "offset {offset} is inside a character"
            )));
        }
        pos += unit.width(c);
    }
    match pos.cmp(&target) {
        std::cmp::Ordering::Equal => Ok(char_len(text)),
        std::cmp::Ordering::Greater => Err(Fault::invalid_value(format!(
            "offset {offset} is inside a character"
        ))),
        std::cmp::Ordering::Less => Err(Fault::out_of_range(format!(
            "offset {offset} is past the end ({pos})"
        ))),
    }
}

/// Same, with the unit given by wire name, in the reference's check order (`char` first, then the unit, then the sign).
pub fn to_char_offset_named(text: &str, offset: i64, unit: &str) -> Result<usize, Fault> {
    to_char_offset(text, offset, OffsetUnit::parse(unit)?)
}

/// Byte <-> code point index map of one text, built once. Rust regex and `&str` slicing use byte offsets; everything stored
/// or exchanged by TKS is a code point index.
#[derive(Debug, Clone)]
pub struct CharIndex {
    /// Byte offset of every char, plus a final entry for the text length.
    starts: Vec<usize>,
}

impl CharIndex {
    #[must_use]
    pub fn new(text: &str) -> Self {
        let mut starts: Vec<usize> = text.char_indices().map(|(b, _)| b).collect();
        starts.push(text.len());
        Self { starts }
    }

    /// Number of code points.
    #[must_use]
    pub fn len(&self) -> usize {
        self.starts.len() - 1
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Byte offset of code point index `i` (`None` past the end).
    #[must_use]
    pub fn byte_of(&self, i: usize) -> Option<usize> {
        self.starts.get(i).copied()
    }

    /// Code point index of byte offset `b` (`None` when `b` is not on a character boundary).
    #[must_use]
    pub fn char_of(&self, b: usize) -> Option<usize> {
        self.starts.binary_search(&b).ok()
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod ascii_fast_path {
    use super::*;

    #[test]
    fn ascii_paths_equal_the_general_ones() {
        for s in ["Sync-Engine's 2nd  PASS", "it's O'Brien", "a__b..c", "", "  X  "] {
            let general = |x: &str, k: bool| {
                let stripped: String = x.nfkd().filter(|c| canonical_combining_class(*c) == 0).collect();
                let mut folded = caseless::default_case_fold_str(&stripped);
                if !k {
                    folded.retain(|c| c != '\'' && c != '\u{2019}');
                }
                let mut out = String::new();
                let mut pending = false;
                for c in folded.chars() {
                    if is_alnum(c) || is_mark(c) {
                        if pending && !out.is_empty() {
                            out.push(' ');
                        }
                        pending = false;
                        out.push(c);
                    } else {
                        pending = true;
                    }
                }
                out
            };
            assert_eq!(loose_key(s, false), general(s, false));
            assert_eq!(loose_key(s, true), general(s, true));
            assert_eq!(casefold(s), caseless::default_case_fold_str(s));
        }
    }
}
