//! Person shapes and trust caps: `triage.person_shape`, `scope_match.is_person_like` and `scope_match.trust_cap`.

use tks_candidates::cues::{DETERMINERS, GENERIC_TOKENS, PHRASE_FILLERS};
use tks_candidates::{is_generic, normalize};
use tks_textnorm::is_py_space;

const NOT_NAME_END: [&str; 13] = [
    "tion", "sion", "ment", "ness", "ity", "ure", "ing", "ics", "ogy", "ware", "work", "works", "ers",
];

fn is_cap_word(w: &str) -> bool {
    // [A-Z][a-z'-]+
    let mut cs = w.chars();
    cs.next().is_some_and(|c| c.is_ascii_uppercase())
        && w.chars().count() >= 2
        && cs.all(|c| c.is_ascii_lowercase() || c == '\'' || c == '-')
}

fn is_initial(w: &str) -> bool {
    // [A-Z]\.?
    matches!(w.chars().collect::<Vec<_>>().as_slice(), [c] | [c, '.'] if c.is_ascii_uppercase())
}

fn is_first(s: &str) -> bool {
    // ^[A-Z][a-z]{1,19}$
    let n = s.chars().count();
    (2..=20).contains(&n)
        && s.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        && s.chars().skip(1).all(|c| c.is_ascii_lowercase())
}

fn is_handle(s: &str) -> bool {
    // ^@?[a-z][a-z0-9._-]{2,19}$
    let body = s.strip_prefix('@').unwrap_or(s);
    let n = body.chars().count();
    (3..=20).contains(&n)
        && body.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && body
            .chars()
            .skip(1)
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

/// `first_name` | `handle` | `initials` | `full_name` when the surface is shaped like a person's name, else `None`.
#[must_use]
pub fn person_shape(surface: &str) -> Option<&'static str> {
    let words: Vec<&str> = surface.split(is_py_space).filter(|w| !w.is_empty()).collect();
    let s = words.join(" ");
    let low = s.to_lowercase();
    let low = low.trim_start_matches('@');
    if s.is_empty() || is_generic(&s) || NOT_NAME_END.iter().any(|x| low.ends_with(x)) {
        return None;
    }
    let toks = s
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|t| !t.is_empty())
        .map(str::to_lowercase);
    for t in toks {
        if GENERIC_TOKENS.contains(&t.as_str())
            || DETERMINERS.contains(&t.as_str())
            || PHRASE_FILLERS.contains(&t.as_str())
        {
            return None;
        }
    }
    if is_first(&s) {
        return Some("first_name");
    }
    // the surface holds single spaces only (split/join above)
    let parts: Vec<&str> = s.split(' ').collect();
    if parts.len() == 2
        && ((is_initial(parts[0]) && is_cap_word(parts[1]))
            || (is_cap_word(parts[0]) && is_initial(parts[1])))
    {
        return Some("initials");
    }
    if (2..=3).contains(&parts.len()) && parts.iter().all(|p| is_cap_word(p)) {
        return Some("full_name");
    }
    is_handle(&s).then_some("handle")
}

/// Typed `Person`, or untyped and shaped like a person's name (never when typed as something else).
#[must_use]
pub fn is_person_like(surface: &str, type_guess: Option<&str>) -> bool {
    let tg = type_guess.unwrap_or("").trim_matches(is_py_space).to_lowercase();
    if !tg.is_empty() && tg != "unknown" && tg != "person" {
        return false;
    }
    if is_generic(surface) {
        return false;
    }
    let shape = person_shape(surface);
    if tg == "person" {
        return !normalize(surface).is_empty();
    }
    shape.is_some()
}

pub const UNVERIFIED_CAP: f64 = 0.50;

/// Highest score a match vouched for by a source of this trust may get: `authoritative` 0.95, `advisory` 0.85 (0.92 when the match
/// carries a verifiable citation), `weak` 0.70, unverified 0.50. An unknown or missing trust reads as `advisory`.
#[must_use]
pub fn trust_cap(trust: Option<&str>, cited: bool, unverified: bool, verified: Option<bool>) -> f64 {
    if unverified || verified == Some(false) {
        return UNVERIFIED_CAP;
    }
    let mut cap = match trust.filter(|t| !t.is_empty()).unwrap_or("advisory") {
        "authoritative" => 0.95,
        "weak" => 0.70,
        _ => 0.85,
    };
    if cited && trust == Some("advisory") {
        cap = f64::max(cap, 0.92);
    }
    cap
}
