//! Port of `tks/surface_match.py` (decision D63): match keys for owner / entity SURFACES, used by lookups and eval only. Pure,
//! deterministic; nothing here binds, merges or renames anything.
//!
//! * [`tokens`]: the normalised word tokens (`textnorm.loose_key`, `Last, First` read as `First Last`, one leading and one trailing
//!   `team` / `group` / `org` word and a leading `the` dropped);
//! * [`surface_key`]: the tokens, sorted when there are two or more;
//! * [`same_surface`]: the full comparison (initials, one middle name);
//! * [`composite_parts`]: the component surfaces of an owner text that names several owners, or `None`.

use serde_json::Value;
use tks_candidates::pychars::{is_decimal, is_digit};
use tks_textnorm::{is_alnum, is_py_space, loose_key};

/// `passes_config.SURFACE_TEAM_WORDS`
pub const TEAM_WORDS: [&str; 3] = ["team", "group", "org"];
/// `passes_config.SURFACE_LEADING_STOP`
pub const LEADING_STOP: [&str; 1] = ["the"];
/// `passes_config.COMPOSITE_FLAG`: `commitments.flags` value / record key
pub const COMPOSITE_FLAG: &str = "owner_composite";

fn toks(s: &str) -> Vec<String> {
    loose_key(s, false)
        .split(' ')
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

use tks_core::SortDyn;
use tks_textnorm::py_strip as strip;

/// `tokens(surface)` for a value: anything that is not a non-blank string has no tokens.
#[must_use]
pub fn tokens_value(surface: &Value) -> Vec<String> {
    surface.as_str().map_or_else(Vec::new, tokens)
}

/// The normalised word tokens of `surface` (empty for a blank string).
#[must_use]
pub fn tokens(surface: &str) -> Vec<String> {
    let s = strip(surface);
    if s.is_empty() {
        return Vec::new();
    }
    let mut t = if s.matches(',').count() == 1 {
        let (before, after) = s.split_once(',').map_or((s, ""), |(b, a)| (strip(b), strip(a)));
        if !before.is_empty() && !after.is_empty() {
            // `Last, First` -> First Last
            let mut t = toks(after);
            t.extend(toks(before));
            t
        } else {
            toks(s)
        }
    } else {
        toks(s)
    };
    while t.len() > 1 && LEADING_STOP.contains(&t[0].as_str()) {
        t.remove(0);
    }
    for end in [0_usize, 1] {
        // one leading and one trailing team word
        if t.len() > 1 {
            let idx = if end == 0 { 0 } else { t.len() - 1 };
            if TEAM_WORDS.contains(&t[idx].as_str()) {
                let rest: Vec<String> = if end == 0 {
                    t[1..].to_vec()
                } else {
                    t[..t.len() - 1].to_vec()
                };
                if !rest.iter().all(|x| x.chars().all(is_digit) && !x.is_empty()) {
                    t = rest;
                }
            }
        }
    }
    t
}

/// Canonical key: the tokens joined by one space, sorted when there are two or more.
#[must_use]
pub fn surface_key(surface: &str) -> String {
    let mut t = tokens(surface);
    if t.len() >= 2 {
        t.sort_dyn();
    }
    t.join(" ")
}

fn tok_eq(x: &str, y: &str) -> bool {
    let one = |s: &str| s.chars().count() == 1;
    x == y || (one(x) && y.starts_with(x)) || (one(y) && x.starts_with(y))
}

/// The full comparison of two surfaces.
#[must_use]
pub fn same_surface(a: &str, b: &str) -> bool {
    let (ta, tb) = (tokens(a), tokens(b));
    same_tokens(&ta, &tb)
}

/// [`same_surface`] on token lists already computed.
#[must_use]
pub fn same_tokens(ta: &[String], tb: &[String]) -> bool {
    if ta.is_empty() || tb.is_empty() {
        return false;
    }
    if ta == tb {
        return true;
    }
    if ta.len() < 2 || tb.len() < 2 {
        return false;
    }
    let (mut sa, mut sb) = (ta.to_vec(), tb.to_vec());
    sa.sort_dyn();
    sb.sort_dyn();
    if sa == sb {
        return true;
    }
    let (small, big) = if ta.len() <= tb.len() { (ta, tb) } else { (tb, ta) };
    if big.len() - small.len() > 1 {
        return false;
    }
    // small index -> big index; equal tokens claim their partner first, initials take what is left
    let mut used: Vec<Option<usize>> = vec![None; small.len()];
    let mut taken = vec![false; big.len()];
    for exact in [true, false] {
        for (i, t) in small.iter().enumerate() {
            if used[i].is_some() {
                continue;
            }
            for (j, u) in big.iter().enumerate() {
                if taken[j] {
                    continue;
                }
                if if exact { t == u } else { tok_eq(t, u) } {
                    used[i] = Some(j);
                    taken[j] = true;
                    break;
                }
            }
        }
    }
    if used.iter().any(Option::is_none) {
        return false;
    }
    let Some(j) = taken.iter().position(|t| !t) else {
        return true;
    };
    big[j].chars().count() == 1 || (0 < j && j + 1 < big.len())
}

/// `re.sub(r"^(?:and|&)\s+", "", x, flags=re.I)`
fn drop_leading_and(x: &str) -> String {
    let rest = if x.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("and")) {
        &x[3..]
    } else if let Some(r) = x.strip_prefix('&') {
        r
    } else {
        return x.to_string();
    };
    let trimmed = rest.trim_start_matches(is_py_space);
    if trimmed.len() == rest.len() {
        x.to_string() // `\s+` needs at least one whitespace character
    } else {
        trimmed.to_string()
    }
}

/// The first match of `_SEP` (`\s+/\s+|\s+&\s+|\s+and\s+`, `re.I`) at or after byte `from` in text whose only whitespace is
/// single spaces: `(start, end)`.
fn find_sep(s: &str, from: usize) -> Option<(usize, usize)> {
    let b = s.as_bytes();
    let mut i = from;
    while i < b.len() {
        if b[i] == b' ' {
            let rest = &b[i + 1..];
            if rest.len() >= 2 && (rest[0] == b'/' || rest[0] == b'&') && rest[1] == b' ' {
                return Some((i, i + 3));
            }
            if rest.len() >= 4 && rest[..3].eq_ignore_ascii_case(b"and") && rest[3] == b' ' {
                return Some((i, i + 5));
            }
        }
        i += 1;
    }
    None
}

/// `_OXFORD.search(s)`: `,\s+(?:and|&)\s+`, `re.I`, on text whose only whitespace is single spaces.
fn has_oxford(s: &str) -> bool {
    let b = s.as_bytes();
    (0..b.len()).any(|i| {
        if b[i] != b',' || b.get(i + 1) != Some(&b' ') {
            return false;
        }
        let rest = &b[i + 2..];
        (rest.len() >= 2 && rest[0] == b'&' && rest[1] == b' ')
            || (rest.len() >= 4 && rest[..3].eq_ignore_ascii_case(b"and") && rest[3] == b' ')
    })
}

fn words_of(s: &str) -> Vec<String> {
    // re.findall(r"[^\W\d_]+", s), lower-cased
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in s.chars() {
        if is_alnum(c) && !is_decimal(c) && c != '_' {
            cur.push(c);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur).to_lowercase());
        }
    }
    if !cur.is_empty() {
        out.push(cur.to_lowercase());
    }
    out
}

fn split_ws_join(s: &str) -> String {
    s.split(is_py_space)
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The component surfaces of an owner text that names SEVERAL owners (`A / B`, `A & B`, `A and B`, `A, B, C`), in order, or `None`.
/// A comma before the `and` (`A, B, and C`) makes the text a list. `Last, First` is one name: a text with exactly one comma and no
/// other separator is composite only when both sides have two or more words. `and` / `&` are not read as a separator when the text
/// starts or ends with a team word or when `is_known(surface)` says the whole text is a registered form.
#[must_use]
pub fn composite_parts(surface: &str, is_known: Option<&dyn Fn(&str) -> bool>) -> Option<Vec<String>> {
    if strip(surface).is_empty() {
        return None;
    }
    let s = split_ws_join(surface);
    if is_known.is_some_and(|f| f(&s)) {
        return None;
    }
    let words = words_of(&s);
    let team_edge = words.first().is_some_and(|w| TEAM_WORDS.contains(&w.as_str()))
        || words.last().is_some_and(|w| TEAM_WORDS.contains(&w.as_str()));
    if has_oxford(&s) {
        let parts: Vec<String> = s
            .split(',')
            .map(|x| drop_leading_and(strip(x)))
            .filter(|x| !x.is_empty())
            .collect();
        return (parts.len() >= 2).then_some(parts);
    }
    let mut pieces: Vec<String> = vec![s.clone()];
    let mut seps = false;
    if find_sep(&s, 0).is_some() {
        let mut cand = Vec::new();
        let mut at = 0;
        while let Some((a, b)) = find_sep(&s, at) {
            cand.push(s[at..a].to_string());
            at = b;
        }
        cand.push(s[at..].to_string());
        let slashes = s.contains(" / ");
        if slashes || !team_edge {
            pieces = cand;
            seps = true;
        }
    }
    let mut parts: Vec<String> = Vec::new();
    for p in &pieces {
        let p = p.trim_matches(|c: char| c == ' ' || c == ',' || c == ';');
        let commas = p.matches(',').count();
        if commas >= 2 {
            parts.extend(p.split(',').map(|x| strip(x).to_string()));
        } else if commas == 1 && !seps {
            let (a, b) = p.split_once(',').map_or((p, ""), |(a, b)| (strip(a), strip(b)));
            if a.split(is_py_space).filter(|w| !w.is_empty()).count() >= 2
                && b.split(is_py_space).filter(|w| !w.is_empty()).count() >= 2
            {
                parts.push(a.to_string());
                parts.push(b.to_string());
            } else {
                parts.push(p.to_string());
            }
        } else {
            parts.push(p.to_string());
        }
    }
    let parts: Vec<String> = parts
        .iter()
        .map(|p| strip(&drop_leading_and_ws(p)).to_string())
        .filter(|p| !p.is_empty())
        .collect();
    (parts.len() >= 2).then_some(parts)
}

/// `re.sub(r"^and\s+", "", p, flags=re.I)` (no `&` form in this call)
fn drop_leading_and_ws(p: &str) -> String {
    if p.get(..3).is_some_and(|x| x.eq_ignore_ascii_case("and")) {
        let rest = &p[3..];
        let trimmed = rest.trim_start_matches(is_py_space);
        if trimmed.len() != rest.len() {
            return trimmed.to_string();
        }
    }
    p.to_string()
}

/// `composite_parts` of a JSON value: anything that is not a non-blank string is `None`.
#[must_use]
pub fn composite_parts_value(
    surface: &Value,
    is_known: Option<&dyn Fn(&str) -> bool>,
) -> Option<Vec<String>> {
    surface.as_str().and_then(|s| composite_parts(s, is_known))
}
