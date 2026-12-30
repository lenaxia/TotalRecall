//! Lone surrogates. A Rust `String` cannot hold one, but JSON can write one (`"\ud800"`) and the reference (`json.loads`) keeps
//! it as a `str` that fails the first UTF-8 encode. The convention of the whole workspace (it began in the conformance loader):
//! a lone surrogate unit `U+D800..=U+DFFF` is carried as the plane-15 private use character `U+F0000 + (unit - 0xD800)`;
//! [`has_lone`] is the port of `ontology.utf8_ok` (inverted). A genuine character in `U+F0000..=U+F07FF` is therefore treated as a
//! lone surrogate (documented port deviation; the code points are unassigned private use and never occur in documents).

/// First code point of the marker range (`U+F0000`).
pub const LONE_BASE: u32 = 0xF0000;

/// The marker for the lone surrogate `unit` (`0xD800..=0xDFFF`).
#[must_use]
pub fn lone_marker(unit: u16) -> Option<char> {
    if (0xD800..=0xDFFF).contains(&unit) {
        char::from_u32(LONE_BASE + u32::from(unit) - 0xD800)
    } else {
        None
    }
}

/// Is `c` the marker of a lone surrogate?
#[must_use]
pub fn is_lone_marker(c: char) -> bool {
    (LONE_BASE..LONE_BASE + 0x800).contains(&(c as u32))
}

/// The UTF-16 unit a marker stands for.
#[must_use]
pub fn marker_unit(c: char) -> Option<u16> {
    is_lone_marker(c).then(|| u16::try_from(c as u32 - LONE_BASE + 0xD800).unwrap_or(0xD800))
}

/// Does the string hold a lone surrogate (i.e. could the reference NOT encode it as UTF-8)?
#[must_use]
pub fn has_lone(s: &str) -> bool {
    s.chars().any(is_lone_marker)
}

/// `ontology.utf8_ok`: can the text be encoded as UTF-8?
#[must_use]
pub fn utf8_ok(s: &str) -> bool {
    !has_lone(s)
}

fn hex4(b: &[u8]) -> Option<u16> {
    if b.len() < 4 {
        return None;
    }
    let s = std::str::from_utf8(&b[..4]).ok()?;
    u16::from_str_radix(s, 16).ok()
}

/// Replace lone surrogate escapes (`\ud800`..`\udfff` not part of a valid pair) of JSON text by their marker characters, so that
/// `serde_json` can read the text. Properly paired surrogates are left alone.
#[must_use]
pub fn rewrite_lone_surrogates(line: &str) -> String {
    let b = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'\\' {
            let ch = line[i..].chars().next().unwrap_or('\u{fffd}');
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        if b.get(i + 1) == Some(&b'u')
            && let Some(u) = hex4(&b[i + 2..])
        {
            if (0xD800..0xDC00).contains(&u) {
                let low = (b.get(i + 6) == Some(&b'\\') && b.get(i + 7) == Some(&b'u'))
                    .then(|| hex4(&b[i + 8..]))
                    .flatten()
                    .filter(|l| (0xDC00..0xE000).contains(l));
                if low.is_some() {
                    out.push_str(&line[i..i + 12]);
                    i += 12;
                } else {
                    out.extend(lone_marker(u));
                    i += 6;
                }
                continue;
            }
            if (0xDC00..0xE000).contains(&u) {
                out.extend(lone_marker(u));
                i += 6;
                continue;
            }
            out.push_str(&line[i..i + 6]);
            i += 6;
            continue;
        }
        out.push('\\');
        i += 1;
        if let Some(ch) = line[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// The inverse of the marker convention for ASCII-escaped JSON text (`\\udb80\\udc05` -> `\\ud805`): a marker character written by
/// an ASCII-escaping serialiser is a surrogate pair; the reference wrote the lone surrogate itself.
#[must_use]
pub fn unmark_json_escapes(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\'
            && b.get(i + 1) == Some(&b'u')
            && let Some(hi) = hex4(&b[i + 2..]).filter(|h| (0xDB80..=0xDB81).contains(h))
            && b.get(i + 6) == Some(&b'\\')
            && b.get(i + 7) == Some(&b'u')
            && let Some(lo) = hex4(&b[i + 8..]).filter(|l| (0xDC00..0xE000).contains(l))
        {
            let n = (u32::from(hi - 0xDB80) << 10) | u32::from(lo - 0xDC00);
            if n < 0x800 {
                {
                    use std::fmt::Write as _;
                    let _ = write!(out, "\\u{:04x}", 0xD800 + n);
                }
                i += 12;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap_or('\u{fffd}');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_round_trip() {
        let m = lone_marker(0xD800).unwrap_or('x');
        assert!(is_lone_marker(m));
        assert_eq!(marker_unit(m), Some(0xD800));
        assert!(!utf8_ok(&format!("a{m}")));
        assert!(utf8_ok("abc \u{1F600}"));
        assert_eq!(lone_marker(0x41), None);
    }

    #[test]
    fn unmark_inverts_the_marker_escape() {
        let m = lone_marker(0xD805).unwrap_or('x');
        let escaped = format!("\"\\udb80\\udc05 {m}\"");
        assert_eq!(unmark_json_escapes(&escaped), format!("\"\\ud805 {m}\""));
        assert_eq!(unmark_json_escapes(r#""\ud83d\ude00""#), r#""\ud83d\ude00""#);
    }

    #[test]
    fn rewrite_keeps_pairs() {
        assert_eq!(rewrite_lone_surrogates(r#""\ud83d\ude00""#), r#""\ud83d\ude00""#);
        assert!(has_lone(&rewrite_lone_surrogates(r#""a\ud800b""#)));
        assert!(has_lone(&rewrite_lone_surrogates(r#""\udc00""#)));
        assert_eq!(rewrite_lone_surrogates(r#""\\ud800""#), r#""\\ud800""#);
    }
}
