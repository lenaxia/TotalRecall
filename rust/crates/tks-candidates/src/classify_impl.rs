//! `classify` / `is_generic`: surfaces that name nothing in particular (determiner and pronoun phrases, bare numbers, dates, URLs,
//! single characters). The regexes of the reference are written out as small scanners over the same character classes
//! (`\d` = Nd, `\s` = Python whitespace, `\w` = alnum or `_`).

use crate::cues::{DETERMINERS, MONTH_WORDS, NUMBER_WORDS, PHRASE_FILLERS, PRONOUNS, TIME_WORDS};
use crate::normalize;
use crate::pychars::{clen, is_decimal, is_word, str_isdigit};
use tks_textnorm::{is_alnum, is_py_space};

fn is_filler(t: &str) -> bool {
    PHRASE_FILLERS.contains(&t)
        || NUMBER_WORDS.contains(&t)
        || TIME_WORDS.contains(&t)
        || MONTH_WORDS.contains(&t)
}

/// Run of 1..=n (or `lo..=hi`) `\d` characters.
fn digits(s: &str, lo: usize, hi: usize) -> bool {
    let n = clen(s);
    n >= lo && n <= hi && s.chars().all(is_decimal)
}

fn no_space(s: &str) -> bool {
    !s.chars().any(is_py_space)
}

/// `^[a-z][a-z0-9+.-]*://\S+$`
fn url_scheme(low: &str) -> bool {
    let Some((scheme, rest)) = low.split_once("://") else {
        return false;
    };
    let mut cs = scheme.chars();
    let first_ok = cs.next().is_some_and(|c| c.is_ascii_lowercase());
    first_ok
        && cs.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '+' | '.' | '-'))
        && !rest.is_empty()
        && no_space(rest)
}

fn word_dash(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| is_word(c) || c == '-')
}

/// `^[\w-]+(\.[\w-]+)+/\S*$`
fn url_path(low: &str) -> bool {
    let Some((host, rest)) = low.split_once('/') else {
        return false;
    };
    let segs: Vec<&str> = host.split('.').collect();
    segs.len() >= 2 && segs.iter().all(|s| word_dash(s)) && no_space(rest)
}

/// `^[\w-]+(\.[\w-]+)*\.(com|org|net|edu|gov)$`
fn url_tld(low: &str) -> bool {
    let segs: Vec<&str> = low.split('.').collect();
    segs.len() >= 2
        && segs.iter().all(|s| word_dash(s))
        && matches!(segs[segs.len() - 1], "com" | "org" | "net" | "edu" | "gov")
}

fn is_url(low: &str) -> bool {
    url_scheme(low)
        || (low.starts_with("www.") && low.len() > 4 && no_space(&low[4..]))
        || url_path(low)
        || url_tld(low)
}

/// Optional ` \d{4}` tail of the quarter / half patterns.
fn year_tail(rest: &str) -> bool {
    rest.is_empty() || rest.strip_prefix(' ').is_some_and(|y| digits(y, 4, 4))
}

fn is_date(low: &str) -> bool {
    // ^\d{4}-\d{1,2}-\d{1,2}$
    let dash: Vec<&str> = low.split('-').collect();
    if dash.len() == 3 && digits(dash[0], 4, 4) && digits(dash[1], 1, 2) && digits(dash[2], 1, 2) {
        return true;
    }
    // ^\d{1,2}/\d{1,2}(/\d{2,4})?$
    let slash: Vec<&str> = low.split('/').collect();
    if (slash.len() == 2 || slash.len() == 3)
        && digits(slash[0], 1, 2)
        && digits(slash[1], 1, 2)
        && (slash.len() == 2 || digits(slash[2], 2, 4))
    {
        return true;
    }
    // ^\d{1,2}\.\d{1,2}\.\d{2,4}$
    let dot: Vec<&str> = low.split('.').collect();
    if dot.len() == 3 && digits(dot[0], 1, 2) && digits(dot[1], 1, 2) && digits(dot[2], 2, 4) {
        return true;
    }
    // ^q[1-4]( \d{4})?$   ^h[12]( \d{4})?$
    let mut cs = low.chars();
    match cs.next() {
        Some('q') if cs.clone().next().is_some_and(|c| ('1'..='4').contains(&c)) => {
            cs.next();
            if year_tail(cs.as_str()) {
                return true;
            }
        }
        Some('h') if cs.clone().next().is_some_and(|c| c == '1' || c == '2') => {
            cs.next();
            if year_tail(cs.as_str()) {
                return true;
            }
        }
        _ => {}
    }
    // ^fy ?\d{2,4}$
    low.strip_prefix("fy").is_some_and(|r| {
        let r = r.strip_prefix(' ').unwrap_or(r);
        digits(r, 2, 4)
    })
}

/// `re.fullmatch(r"[\W_]*\d[\d\s.,:/%-]*[\W_]*", raw)`: a bare number, digit string or numeric date.
fn is_bare_number(raw: &str) -> bool {
    let non_word = |c: char| !is_alnum(c);
    let in_c = |c: char| is_decimal(c) || is_py_space(c) || matches!(c, '.' | ',' | ':' | '/' | '%' | '-');
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < chars.len() && non_word(chars[i]) {
        i += 1;
    }
    if i >= chars.len() || !is_decimal(chars[i]) {
        return false;
    }
    let rest = &chars[i + 1..];
    let last_digit = rest.iter().rposition(|c| is_decimal(*c));
    match last_digit {
        Some(p) => rest[..=p].iter().all(|c| in_c(*c)) && rest[p + 1..].iter().all(|c| non_word(*c)),
        None => rest.iter().all(|c| non_word(*c)),
    }
}

/// Python `str.isupper()` for a word of ASCII letters, digits and apostrophes.
fn ascii_isupper(w: &str) -> bool {
    w.chars().any(|c| c.is_ascii_uppercase()) && !w.chars().any(|c| c.is_ascii_lowercase())
}

/// `re.findall(r"[A-Za-z0-9']+", raw)`
fn ascii_words(raw: &str) -> Vec<&str> {
    raw.split(|c: char| !(c.is_ascii_alphanumeric() || c == '\''))
        .filter(|w| !w.is_empty())
        .collect()
}

const DATE_CONNECTORS: [&str; 11] = [
    "of", "next", "last", "this", "early", "mid", "late", "end", "the", "in", "by",
];

/// `Some("generic")` for surfaces that name nothing in particular, `None` for everything else. All-caps tokens (acronyms such as
/// `WHO`) are never generic by word cues.
#[must_use]
pub fn classify(surface: &str) -> Option<&'static str> {
    let raw = surface.trim_matches(is_py_space);
    if raw.is_empty() {
        return Some("generic");
    }
    let low = raw.to_lowercase();
    if is_url(&low) || is_date(&low) || is_bare_number(raw) {
        return Some("generic");
    }
    let norm = normalize(raw);
    let toks: Vec<&str> = norm.split(' ').filter(|t| !t.is_empty()).collect();
    if toks.is_empty() || toks.iter().all(|t| clen(t) == 1) {
        return Some("generic");
    }
    if ascii_words(raw)
        .iter()
        .any(|w| w.chars().count() > 1 && ascii_isupper(w))
    {
        return None;
    }
    let first = toks[0];
    if toks.len() == 1 {
        let g = PRONOUNS.contains(&first)
            || NUMBER_WORDS.contains(&first)
            || TIME_WORDS.contains(&first)
            || MONTH_WORDS.contains(&first);
        return g.then_some("generic");
    }
    if (DETERMINERS.contains(&first) || PRONOUNS.contains(&first))
        && toks[1..]
            .iter()
            .all(|t| is_filler(t) || DETERMINERS.contains(t) || PRONOUNS.contains(t) || str_isdigit(t))
    {
        return Some("generic");
    }
    let date_phrase = toks
        .iter()
        .all(|t| is_filler(t) || str_isdigit(t) || DATE_CONNECTORS.contains(t))
        && toks
            .iter()
            .any(|t| MONTH_WORDS.contains(t) || TIME_WORDS.contains(t));
    date_phrase.then_some("generic")
}

#[must_use]
pub fn is_generic(surface: &str) -> bool {
    classify(surface).is_some()
}
