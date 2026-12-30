//! Python `str` semantics the pull tools rely on: `strip` / `rstrip` (whitespace = `str.isspace`), `strip(chars)`, `splitlines`,
//! the text policy of the corpora (`clean_text`) and `one_line`.

use tks_textnorm::is_py_space;

/// `s.strip()`.
#[must_use]
pub fn strip(s: &str) -> &str {
    s.trim_matches(is_py_space)
}

/// `s.rstrip()`.
#[must_use]
pub fn rstrip(s: &str) -> &str {
    s.trim_end_matches(is_py_space)
}

/// `s.lstrip()`.
#[must_use]
pub fn lstrip(s: &str) -> &str {
    s.trim_start_matches(is_py_space)
}

/// `s.strip(chars)`.
#[must_use]
pub fn strip_chars<'a>(s: &'a str, chars: &str) -> &'a str {
    s.trim_matches(|c| chars.contains(c))
}

/// `s.splitlines()`: the line boundaries of `str.splitlines` (`\n \r \r\n \v \f \x1c \x1d \x1e \x85 \u2028 \u2029`), no ends kept.
#[must_use]
pub fn splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let b = s.as_bytes();
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if matches!(
            c,
            '\n' | '\r'
                | '\u{b}'
                | '\u{c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        ) {
            out.push(&s[start..i]);
            let mut next = i + c.len_utf8();
            if c == '\r' && b.get(next) == Some(&b'\n') {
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

const ZERO_WIDTH: [char; 5] = ['\u{200b}', '\u{200c}', '\u{200d}', '\u{2060}', '\u{feff}'];

/// `make_doc.clean_text`: LF newlines, NFC, NBSP -> space, no zero-width characters, no trailing spaces on lines, no leading or trailing
/// newlines.
#[must_use]
pub fn clean_text(s: &str) -> String {
    let s = s.replace("\r\n", "\n").replace('\r', "\n").replace('\u{a0}', " ");
    let s: String = s.chars().filter(|c| !ZERO_WIDTH.contains(c)).collect();
    let s = tks_textnorm::nfc(&s);
    let joined = s.split('\n').map(rstrip).collect::<Vec<_>>().join("\n");
    joined.trim_matches('\n').to_string()
}

/// `make_doc.one_line`: a header value, every whitespace run one space.
#[must_use]
pub fn one_line(s: &str) -> String {
    collapse(&clean_text(s), " ")
        .trim_matches(is_py_space)
        .to_string()
}

/// `re.sub(r"\s+", rep, s)`.
#[must_use]
pub fn collapse(s: &str, rep: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_ws = false;
    for c in s.chars() {
        if is_py_space(c) {
            if !in_ws {
                out.push_str(rep);
                in_ws = true;
            }
        } else {
            out.push(c);
            in_ws = false;
        }
    }
    out
}

/// Python `str.lower()`.
#[must_use]
pub fn lower(s: &str) -> String {
    s.to_lowercase()
}

/// `str[:n]` in code points.
#[must_use]
pub fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `len(str)` in code points.
#[must_use]
pub fn clen(s: &str) -> usize {
    s.chars().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitlines_like_python() {
        assert_eq!(splitlines("a\r\nb\rc\n"), vec!["a", "b", "c"]);
        assert_eq!(splitlines(""), Vec::<&str>::new());
        assert_eq!(splitlines("a\n\nb"), vec!["a", "", "b"]);
    }

    #[test]
    fn text_policy() {
        assert_eq!(clean_text("\n a \r\nb\u{a0}\u{200b}\n\n"), " a\nb");
        assert_eq!(one_line("a\u{a0}\u{a0}b"), "a b");
    }
}
