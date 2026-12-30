//! Pure functions of `tks/autopromote.py` (no store): the text helpers, the definitional scanner (`scan_text` and its pattern
//! table), the fidelity and confidence model and the constants of the stateful part.
//!
//! Python semantics that matter here and are replicated: `str.split()` / `strip()` use `str.isspace`; lengths and offsets count
//! Unicode scalar values; `re` patterns on `str` use Unicode `\w`, `\s` and `\b`. The scanner patterns are copied from the
//! reference as text and compiled by [`tks_dates::pyre`], a backtracking engine with Python's `re` semantics (alternation
//! priority, greedy and lazy repeats, lookaround); [`compile_py`] adapts the pattern syntax (named groups, `\t`, `\n`, `\uXXXX`
//! escapes, `re.M` `^`) to what that engine reads. The one pattern that Python runs with `re.M` is `is_a`.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::OnceLock;

use serde_json::{Value, json};
use tks_core::Fault;
use tks_dates::pyre::Regex;
use tks_textnorm::is_py_space;

// ---------------------------------------------------------------------------------------------
// constants
// ---------------------------------------------------------------------------------------------

/// `CONF`: the constants of the confidence model.
#[derive(Debug, Clone, Copy)]
pub struct Conf {
    pub alias_threshold: f64,
    pub new_threshold: f64,
    /// An initialism claim whose letters do not match its expansion.
    pub inconsistent: f64,
    /// The usage type guess differs from the entity type.
    pub type_mismatch: f64,
    pub bonus_per_doc: f64,
    pub bonus_cap: f64,
    pub match_base: f64,
    pub match_weight: f64,
    pub min_docs_new: i64,
    pub contradicted_cap: f64,
}

/// `CONF`.
pub const CONF: Conf = Conf {
    alias_threshold: 0.85,
    new_threshold: 0.90,
    inconsistent: 0.5,
    type_mismatch: 0.85,
    bonus_per_doc: 0.05,
    bonus_cap: 0.10,
    match_base: 0.7,
    match_weight: 0.3,
    min_docs_new: 2,
    contradicted_cap: 0.5,
};

/// `FIDELITY_FACTOR` (with the `SOURCE_*` entries the reference adds right after the table).
pub const FIDELITY_FACTOR: &[(&str, f64)] = &[
    ("DESIGN_DOC", 1.0),
    ("RAW_TRANSCRIPT", 0.97),
    ("EMAIL", 0.97),
    ("TICKET", 0.97),
    ("NOTE", 0.97),
    ("STT_SUMMARY", 0.95),
    ("SUMMARY", 0.95),
    ("DERIVED", 0.92),
    ("SOURCE_AUTHORITATIVE", 1.0),
    ("SOURCE_ADVISORY", 0.95),
    ("SOURCE_WEAK", 0.6),
];

/// `FIDELITY_DEFAULT`.
pub const FIDELITY_DEFAULT: f64 = 0.95;

/// `SOURCE_FACTOR`: weight of a source's evidence by trust.
pub const SOURCE_FACTOR: &[(&str, f64)] = &[("authoritative", 1.0), ("advisory", 0.95), ("weak", 0.6)];

/// `SOURCE_STRENGTH`: unique in-scope match, by how it matched.
pub const SOURCE_STRENGTH: &[(&str, f64)] = &[
    ("id", 1.0),
    ("exact", 1.0),
    ("alias", 0.95),
    ("reordered", 0.92),
    ("name_variant", 0.92),
    ("initial", 0.90),
    ("first_name", 0.90),
];

/// `SOURCE_UNVERIFIED_CAP`.
pub const SOURCE_UNVERIFIED_CAP: f64 = 0.5;

/// `HELD_REASON`: advisory/weak source evidence alone cannot create.
pub const HELD_REASON: &str = "advisory_source_cannot_create";

/// `TABLE_TERM_HEADERS`.
pub const TABLE_TERM_HEADERS: &[&str] = &[
    "term",
    "name",
    "acronym",
    "abbreviation",
    "glossary",
    "word",
    "concept",
    "entity",
];

/// `TABLE_DEF_HEADERS`.
pub const TABLE_DEF_HEADERS: &[&str] = &[
    "definition",
    "meaning",
    "description",
    "expansion",
    "stands for",
    "explanation",
    "full form",
];

/// `HEADER_WORDS`.
pub const HEADER_WORDS: &[&str] = &[
    "from",
    "to",
    "cc",
    "bcc",
    "subject",
    "date",
    "sent",
    "re",
    "fw",
    "fwd",
    "note",
    "notes",
    "todo",
    "action",
    "actions",
    "summary",
    "agenda",
    "attendees",
    "owner",
    "status",
    "priority",
    "update",
    "decision",
    "decisions",
    "next steps",
    "background",
    "context",
    "goal",
    "goals",
    "example",
    "reminder",
    "important",
    "warning",
    "question",
    "answer",
    "q",
    "a",
    "http",
    "https",
    "time",
    "location",
    "when",
    "where",
    "who",
    "what",
    "why",
    "how",
    "link",
    "links",
];

/// `LEAD_STOP`.
pub const LEAD_STOP: &[&str] = &[
    "the", "a", "an", "in", "on", "at", "we", "our", "this", "that", "these", "those", "it", "see", "and",
    "but", "for", "to", "with", "from", "by", "of", "if", "when", "as", "so", "then", "also", "i", "you",
    "they",
];

/// `SUBJECT_STOP`.
pub const SUBJECT_STOP: &[&str] = &[
    "this", "that", "it", "there", "he", "she", "they", "we", "what", "which", "here", "who", "one", "these",
    "those", "i", "you", "so", "if", "when",
];

/// `CUT`.
pub const CUT: &[&str] = &[
    "is", "are", "was", "were", "which", "that", "who", "whose", "because", "but", "so", "when", "where",
    "while", "since", "used", "uses", "will", "would", "has", "have", "had", "can", "should", "as", "by",
    "from", "with", "at", "we", "our", "it", "to", "in", "on", "means",
];

/// `INIT_STOP`.
pub const INIT_STOP: &[&str] = &["of", "and", "the", "for", "to", "in", "on", "a", "an", "&"];

/// `TYPE_WORDS`, in the reference's dict order (the first kind that holds a word of the definition wins).
pub const TYPE_WORDS: &[(&str, &[&str])] = &[
    (
        "Service",
        &[
            "service",
            "system",
            "platform",
            "tool",
            "api",
            "library",
            "pipeline",
            "database",
            "server",
            "application",
            "app",
            "framework",
            "engine",
            "dashboard",
            "cluster",
            "queue",
            "cache",
            "bot",
        ],
    ),
    (
        "Project",
        &[
            "project",
            "initiative",
            "program",
            "effort",
            "migration",
            "launch",
            "workstream",
        ],
    ),
    (
        "Team",
        &["team", "group", "organization", "org", "department", "squad"],
    ),
    (
        "Person",
        &[
            "engineer",
            "manager",
            "person",
            "developer",
            "director",
            "analyst",
            "designer",
            "intern",
        ],
    ),
];

/// `EXPANSION_FORMS`.
pub const EXPANSION_FORMS: &[&str] = &[
    "expansion",
    "acronym",
    "abbreviation",
    "initialism",
    "alias",
    "aka",
    "synonym",
    "short_for",
];

/// `GLOSSARY_FORMS`.
pub const GLOSSARY_FORMS: &[&str] = &["glossary", "glossary_table", "table"];

// ---------------------------------------------------------------------------------------------
// Python `str` helpers
// ---------------------------------------------------------------------------------------------

use tks_textnorm::py_strip;

fn py_split(s: &str) -> Vec<&str> {
    s.split(is_py_space).filter(|w| !w.is_empty()).collect()
}

fn norm_ws(s: &str) -> String {
    py_split(s).join(" ")
}

/// `len(s)`.
fn clen(s: &str) -> usize {
    s.chars().count()
}

/// `s[start:end]` over code points, with Python's slice rules (a negative start counts from the end).
fn py_slice(chars: &[char], start: i64, end: i64) -> String {
    let n = i64::try_from(chars.len()).unwrap_or(i64::MAX);
    let norm = |i: i64| if i < 0 { (i + n).max(0) } else { i.min(n) };
    let (a, b) = (norm(start), norm(end));
    if a >= b {
        return String::new();
    }
    chars[usize::try_from(a).unwrap_or(0)..usize::try_from(b).unwrap_or(0)]
        .iter()
        .collect()
}

/// `text.find(needle, from)` in code points: the first index at or after `from`, or -1.
fn find_from(hay: &[char], needle: &[char], from: usize) -> i64 {
    if needle.len() > hay.len() {
        return -1;
    }
    (from..=hay.len() - needle.len())
        .find(|&i| hay[i..i + needle.len()] == *needle)
        .map_or(-1, |i| i64::try_from(i).unwrap_or(-1))
}

/// `_start_of`: the offset of the cleaned `term` at or after `base`; the match start `base` when the term is not found verbatim
/// (a term written with a double space or a tab): never -1 (row 38, D90).
fn start_of(hay: &[char], needle: &[char], base: i64) -> i64 {
    let from = usize::try_from(base).unwrap_or(0);
    let at = find_from(hay, needle, from);
    if at >= 0 { at } else { base }
}

fn to_i64(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// `c.islower()` for one character, with the Unicode 13.0 data of the reference (Python 3.9): the three code points below changed
/// their `Lowercase` property in later versions (U+0295 became `Lo`; U+10FC and U+AB69 became `Other_Lowercase`).
fn is_lower_char(c: char) -> bool {
    match c {
        '\u{295}' => true,
        '\u{10fc}' | '\u{ab69}' => false,
        _ => c.is_lowercase() && !c.is_uppercase(),
    }
}

/// `re.findall(r"[A-Za-z0-9&]+", s)`.
#[must_use]
pub fn tokens(s: &str) -> Vec<String> {
    runs(s, |c| c.is_ascii_alphanumeric() || c == '&')
}

fn runs(s: &str, keep: impl Fn(char) -> bool) -> Vec<String> {
    s.split(|c| !keep(c))
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

/// `re.findall(r"\d+", s)` (Unicode decimal digits).
#[must_use]
pub fn digits(s: &str) -> Vec<String> {
    s.split(|c| !tks_candidates::pychars::is_decimal(c))
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

/// `digest(s)`: the first 20 hex digits of the SHA-256 of the UTF-8 text.
#[must_use]
pub fn digest(s: &str) -> String {
    use sha2::{Digest, Sha256};
    let h = Sha256::digest(s.as_bytes());
    let mut hex = String::with_capacity(40);
    for b in &h[..10] {
        let _ = write!(hex, "{b:02x}");
    }
    hex
}

// ---------------------------------------------------------------------------------------------
// text helpers
// ---------------------------------------------------------------------------------------------

/// `nkey(surface)`: the normalised key of the matcher's form.
#[must_use]
pub fn nkey(surface: &str) -> String {
    tks_candidates::make_form(surface).key
}

/// `key_eq(a, b)`.
#[must_use]
pub fn key_eq(a: &str, b: &str) -> bool {
    nkey(a) == nkey(b)
}

/// `initials_ok(acr, phrase)`: the letters of `acr` are the initials of `phrase` (stop words optional, hyphen splits optional).
#[must_use]
pub fn initials_ok(acr: &str, phrase: &str) -> bool {
    let a_full: String = acr
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_uppercase();
    if a_full.len() < 2 {
        return false;
    }
    let phrase = py_strip(phrase);
    let strip_non_alnum = |t: &str| -> String { t.chars().filter(char::is_ascii_alphanumeric).collect() };
    let mut variants: Vec<String> = Vec::with_capacity(4);
    for by_non_alnum in [true, false] {
        let raw: Vec<&str> = if by_non_alnum {
            phrase.split(|c: char| !c.is_ascii_alphanumeric()).collect()
        } else {
            phrase.split([' ', '\t']).collect()
        };
        let toks: Vec<String> = raw
            .into_iter()
            .filter(|t| !t.is_empty())
            .map(strip_non_alnum)
            .filter(|t| !t.is_empty())
            .collect();
        let first = |t: &String| t.chars().next().map(|c| c.to_ascii_uppercase());
        variants.push(toks.iter().filter_map(first).collect());
        variants.push(
            toks.iter()
                .filter(|t| !INIT_STOP.contains(&t.to_lowercase().as_str()))
                .filter_map(first)
                .collect(),
        );
    }
    variants.contains(&a_full)
}

/// `_stem(tok)`: -ion(s) / -ing / -or(s) / -er(s), else a plural -s (not -ss), then a final -e.
#[must_use]
pub fn stem(tok: &str) -> String {
    const SUFFIXES: [&str; 7] = ["ions", "ion", "ing", "ors", "or", "ers", "er"];
    let mut t = tok.to_string();
    let mut cut = false;
    for suf in SUFFIXES {
        if let Some(head) = t.strip_suffix(suf)
            && clen(head) >= 4
        {
            t = head.to_string();
            cut = true;
            break;
        }
    }
    if !cut && t.ends_with('s') && !t.ends_with("ss") && clen(&t) > 4 {
        t.pop();
    }
    if t.ends_with('e') && clen(&t) > 4 {
        t.pop();
    }
    t
}

/// `expansions_equivalent(a, b)`: equal stemmed token sequences once stop words are dropped, case and punctuation ignored.
#[must_use]
pub fn expansions_equivalent(a: &str, b: &str) -> bool {
    let norm = |x: &str| -> Vec<String> {
        runs(x, |c| c.is_ascii_alphanumeric())
            .into_iter()
            .map(|t| t.to_ascii_lowercase())
            .filter(|t| !INIT_STOP.contains(&t.as_str()))
            .map(|t| stem(&t))
            .collect()
    };
    let (na, nb) = (norm(a), norm(b));
    !na.is_empty() && na == nb
}

/// `looks_acronym(s)`: `[A-Z][A-Z0-9]{1,9}s?` after stripping.
#[must_use]
pub fn looks_acronym(s: &str) -> bool {
    let chars: Vec<char> = py_strip(s).chars().collect();
    // a final `s` can only be the optional plural (the class before it has no lowercase letters)
    let body = match chars.split_last() {
        Some(('s', rest)) => rest,
        _ => &chars[..],
    };
    (2..=10).contains(&body.len())
        && body[0].is_ascii_uppercase()
        && body[1..]
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// `_clean_phrase(text)`: cut an expansion at the first stop word, sentence end or clause punctuation (at most 8 tokens).
#[must_use]
pub fn clean_phrase(text: &str) -> String {
    let toks = py_split(text);
    let mut out: Vec<String> = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        let low = t.to_lowercase();
        let low = low.trim_matches(|c| ".,;:".contains(c));
        if CUT.contains(&low) && !out.is_empty() {
            break;
        }
        if (low == "and" || low == "or")
            && toks
                .get(i + 1)
                .and_then(|n| n.chars().next())
                .is_some_and(is_lower_char)
        {
            break;
        }
        let end = t.ends_with('.') && !has_word_dot_word(t);
        let last_punct = t.chars().last().is_some_and(|c| ",;:".contains(c));
        out.push(if end || last_punct {
            t.trim_end_matches(|c| ".,;:".contains(c)).to_string()
        } else {
            (*t).to_string()
        });
        if end || last_punct || out.len() >= 8 {
            break;
        }
    }
    out.join(" ")
        .trim_matches(|c| c == ' ' || c == '\t' || c == '-')
        .to_string()
}

/// `re.search(r"\w\.\w", t)`.
fn has_word_dot_word(t: &str) -> bool {
    let c: Vec<char> = t.chars().collect();
    c.windows(3)
        .any(|w| tks_dates::pyre::is_word(w[0]) && w[1] == '.' && tks_dates::pyre::is_word(w[2]))
}

/// `_clean_term(term)`: drop leading stop words and trailing `of` / `and` / `for` / `the`.
#[must_use]
pub fn clean_term(term: &str) -> String {
    let mut toks = py_split(term);
    let mut from = 0;
    while toks.len() - from > 1 && LEAD_STOP.contains(&toks[from].to_lowercase().as_str()) {
        from += 1;
    }
    toks.drain(..from);
    while toks.len() > 1
        && ["of", "and", "for", "the"].contains(&toks[toks.len() - 1].to_lowercase().as_str())
    {
        toks.pop();
    }
    toks.join(" ")
}

/// `kind_from_definition(defn)`: the entity type named by one of the first 8 words of a definition.
#[must_use]
pub fn kind_from_definition(defn: &str) -> Option<&'static str> {
    let toks = runs(defn, |c| c.is_ascii_alphabetic());
    for t in toks.iter().take(8) {
        let t = t.to_ascii_lowercase();
        for (kind, words) in TYPE_WORDS {
            if words.contains(&t.as_str()) {
                return Some(*kind);
            }
        }
    }
    None
}

/// `_term_ok(term)`: not generic, not led by a pronoun-like word, at least 2 characters.
#[must_use]
pub fn term_ok(term: &str) -> bool {
    if term.is_empty() || tks_candidates::is_generic(term) {
        return false;
    }
    let Some(first) = py_split(term).first().map(|w| w.to_lowercase()) else {
        return false;
    };
    !SUBJECT_STOP.contains(&first.as_str()) && clen(term) >= 2
}

/// `_phrase_end(raw, phrase, base)`: offset just after the last token of `phrase` inside `raw`, trailing `.,;:` excluded.
#[must_use]
pub fn phrase_end(raw: &str, phrase: &str, base: usize) -> usize {
    let n = py_split(phrase).len();
    let chars: Vec<char> = raw.chars().collect();
    let mut ends: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if is_py_space(chars[i]) {
            i += 1;
            continue;
        }
        while i < chars.len() && !is_py_space(chars[i]) {
            i += 1;
        }
        ends.push(i);
    }
    let picked = if n == 0 {
        None
    } else {
        ends.get(n - 1).or_else(|| ends.last())
    };
    let mut end = picked.copied().unwrap_or(chars.len());
    while end > 0 && ".,;:".contains(chars[end - 1]) {
        end -= 1;
    }
    base + end
}

// ---------------------------------------------------------------------------------------------
// fidelity and confidence
// ---------------------------------------------------------------------------------------------

/// `FIDELITY_FACTOR.get(ftype, FIDELITY_DEFAULT)`.
#[must_use]
pub fn fidelity_of(ftype: Option<&str>) -> f64 {
    ftype
        .and_then(|t| FIDELITY_FACTOR.iter().find(|(k, _)| *k == t))
        .map_or(FIDELITY_DEFAULT, |(_, f)| *f)
}

/// `fidelity_factor(ev, meta_of)`: the evidence row's own `fidelity`, else the document's metadata `type`.
#[must_use]
pub fn fidelity_factor(fidelity: Option<&str>, meta_type: Option<&str>) -> f64 {
    fidelity_of(fidelity.filter(|f| !f.is_empty()).or(meta_type))
}

/// The bonus of `ndocs` distinct agreeing documents: `min(bonus_cap, bonus_per_doc * (ndocs - 1))`.
#[must_use]
pub fn bonus_for(ndocs: f64) -> f64 {
    let b = CONF.bonus_per_doc * (ndocs - 1.0);
    if b < CONF.bonus_cap { b } else { CONF.bonus_cap }
}

/// `match_base + match_weight * score` (alias route; 1.0 when the expansion is the entity itself).
#[must_use]
pub fn match_factor(score: f64) -> f64 {
    CONF.match_base + CONF.match_weight * score
}

/// `max(0, min(1, strength * fidelity * consistency * match * type + bonus))`, evaluated left to right as the reference does
/// (not yet quantised).
#[must_use]
pub fn confidence_raw(
    strength: f64,
    fidelity: f64,
    consistency: f64,
    match_f: f64,
    type_f: f64,
    bonus: f64,
) -> f64 {
    let v = strength * fidelity * consistency * match_f * type_f + bonus;
    let capped = if v < 1.0 { v } else { 1.0 };
    if capped > 0.0 { capped } else { 0.0 }
}

/// Inputs of the closed-form confidence of one evidence row (`adapters2.py::ap_confidence`).
#[derive(Debug, Clone, Copy)]
pub struct ConfidenceIn<'a> {
    pub strength: f64,
    pub fidelity: Option<&'a str>,
    pub inconsistent: bool,
    pub match_score: f64,
    pub type_mismatch: bool,
    pub docs: f64,
}

/// The quantised confidence and its parts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConfidenceOut {
    /// `q3f(confidence)`.
    pub confidence: f64,
    pub bonus: f64,
    pub match_factor: f64,
    pub alias_ok: bool,
    pub new_ok: bool,
}

/// The closed form: `q3f(clamp(strength * fidelity * consistency * match * type + bonus))` with the thresholds applied to the
/// quantised value.
pub fn confidence(i: &ConfidenceIn<'_>) -> Result<ConfidenceOut, Fault> {
    let f = fidelity_of(i.fidelity);
    let cons = if i.inconsistent { CONF.inconsistent } else { 1.0 };
    let match_f = match_factor(i.match_score);
    let type_f = if i.type_mismatch { CONF.type_mismatch } else { 1.0 };
    let bonus = bonus_for(i.docs);
    let c = tks_core::numeric::q3f(confidence_raw(i.strength, f, cons, match_f, type_f, bonus))?;
    Ok(ConfidenceOut {
        confidence: c,
        bonus: tks_core::numeric::q3f(bonus)?,
        match_factor: tks_core::numeric::q3f(match_f)?,
        alias_ok: c >= CONF.alias_threshold,
        new_ok: c >= CONF.new_threshold,
    })
}

// ---------------------------------------------------------------------------------------------
// the pattern table
// ---------------------------------------------------------------------------------------------

const CAP: &str = r"[A-Z][\w&'/-]*(?:\.\w+)*";
const ACR: &str = r"[A-Z][A-Z0-9]{1,9}";
const PHRASE: &str = r"[\w&'/-][\w&'/ \t.-]{1,80}";

/// One scanner pattern (`PATTERNS`): the regex text is the reference's.
#[derive(Debug, Clone)]
pub struct Pattern {
    pub name: &'static str,
    pub strength: f64,
    pub kind: &'static str,
    pub symmetric: bool,
    /// Runs per line (`re.match`) instead of over the whole text (`re.finditer(..., re.M)`).
    pub line: bool,
    /// The glossary table scanner (no regex).
    pub table: bool,
    pub regex: String,
}

/// `PATTERNS`.
#[must_use]
pub fn patterns() -> &'static [Pattern] {
    static P: OnceLock<Vec<Pattern>> = OnceLock::new();
    P.get_or_init(|| {
        let term = format!(r"{CAP}(?:[ \t]+(?:{CAP}|of|and|for|the))*");
        let mk = |name, strength, kind, symmetric, line, regex: String| Pattern {
            name,
            strength,
            kind,
            symmetric,
            line,
            table: false,
            regex,
        };
        vec![
            mk(
                "aka",
                0.95,
                "expansion",
                true,
                false,
                format!(r"(?P<term>{term})(?P<sep>[ \t]*[(,]?[ \t]*)(?P<rel>also known as|a\.k\.a\.?|aka|also called)[ \t]+(?P<exp>{PHRASE})"),
            ),
            mk(
                "short_for",
                0.95,
                "expansion",
                false,
                false,
                format!(
                    r"(?P<term>{term})(?P<sep>[ \t]*[(,]?[ \t]*)(?P<rel>is short for|short for|stands for|is an abbreviation of|abbreviation of|abbreviated as)[ \t]+(?P<exp>{PHRASE})"
                ),
            ),
            mk(
                "phrase_initialism",
                0.92,
                "initialism",
                false,
                false,
                format!(r"(?P<pre>(?:[\w&'/-]+[ \t]+){{1,8}})\((?P<term>{ACR})\)"),
            ),
            mk(
                "initialism_phrase",
                0.92,
                "initialism",
                false,
                false,
                format!(r"(?P<term>{ACR})[ \t]*\((?P<exp>[^()\n]{{4,90}})\)"),
            ),
            mk(
                "means",
                0.80,
                "definition",
                false,
                false,
                format!(r"(?P<term>{term})[ \t]+(?:means|refers to|denotes)[ \t]+(?P<def>[^.\n]{{4,200}})"),
            ),
            mk(
                "colon_line",
                0.70,
                "definition",
                false,
                true,
                r"^[ \t]*(?:[-*\u2022][ \t]+)?\**(?P<term>[A-Z][\w&'./ \t-]{1,40}?)\**[ \t]*:\**[ \t]+(?P<def>\S[^\n]{8,300})$".to_string(),
            ),
            mk(
                "dash_item",
                0.60,
                "definition",
                false,
                true,
                r"^[ \t]*[-*\u2022][ \t]+(?P<term>[A-Z][\w&'./ \t-]{1,40}?)[ \t]+(?:\u2014|\u2013|--)[ \t]+(?P<def>\S[^\n]{6,300})$".to_string(),
            ),
            mk(
                "is_a",
                0.55,
                "definition",
                false,
                false,
                format!(r"(?:^|(?<=[.!?][ \t]))(?P<term>{term})[ \t]+(?:is|are)[ \t]+(?:a|an|the)[ \t]+(?P<def>[^.\n]{{8,200}})"),
            ),
            Pattern {
                name: "glossary_table",
                strength: 1.0,
                kind: "definition",
                symmetric: false,
                line: false,
                table: true,
                regex: String::new(),
            },
        ]
    })
}

/// A compiled pattern: the engine program and the group number of each named group.
#[derive(Debug)]
pub struct Compiled {
    re: Regex,
    groups: HashMap<String, usize>,
}

impl Compiled {
    fn g(&self, name: &str) -> usize {
        self.groups.get(name).copied().unwrap_or(0)
    }
}

/// Compile a Python `re` pattern for [`tks_dates::pyre`]: `(?P<name>` becomes a numbered group, `\t` `\n` `\uXXXX` become the
/// characters, and `^` becomes `(?<![^\n])` when `multiline` (`re.M`).
pub fn compile_py(pattern: &str, multiline: bool) -> Result<Compiled, String> {
    let c: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut groups = HashMap::new();
    let (mut i, mut n_groups, mut in_class) = (0, 0usize, false);
    while i < c.len() {
        let ch = c[i];
        if ch == '\\' && i + 1 < c.len() {
            match c[i + 1] {
                't' => out.push('\t'),
                'n' => out.push('\n'),
                'u' if i + 6 <= c.len() && c[i + 2..i + 6].iter().all(char::is_ascii_hexdigit) => {
                    let hex: String = c[i + 2..i + 6].iter().collect();
                    let cp = u32::from_str_radix(&hex, 16).map_err(|e| e.to_string())?;
                    out.push(char::from_u32(cp).ok_or("bad \\u escape")?);
                    i += 4;
                }
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
            i += 2;
            continue;
        }
        if in_class {
            if ch == ']' {
                in_class = false;
            }
            out.push(ch);
        } else if ch == '[' {
            in_class = true;
            out.push(ch);
            if c.get(i + 1) == Some(&'^') {
                out.push('^');
                i += 1;
            }
        } else if ch == '(' {
            if c.get(i + 1) == Some(&'?') && c.get(i + 2) == Some(&'P') && c.get(i + 3) == Some(&'<') {
                let close = c[i + 4..]
                    .iter()
                    .position(|x| *x == '>')
                    .ok_or("unterminated group name")?;
                let name: String = c[i + 4..i + 4 + close].iter().collect();
                n_groups += 1;
                groups.insert(name, n_groups);
                out.push('(');
                i += 4 + close + 1;
                continue;
            }
            if c.get(i + 1) != Some(&'?') {
                n_groups += 1;
            }
            out.push('(');
        } else if ch == '^' && multiline {
            out.push_str("(?<![^\n])");
        } else {
            out.push(ch);
        }
        i += 1;
    }
    Ok(Compiled {
        re: Regex::new(&out, false)?,
        groups,
    })
}

fn compiled() -> &'static HashMap<&'static str, Compiled> {
    static C: OnceLock<HashMap<&'static str, Compiled>> = OnceLock::new();
    C.get_or_init(|| {
        patterns()
            .iter()
            .filter(|p| !p.table)
            .filter_map(|p| compile_py(&p.regex, !p.line).ok().map(|c| (p.name, c)))
            .collect()
    })
}

// ---------------------------------------------------------------------------------------------
// the scanner
// ---------------------------------------------------------------------------------------------

/// One hit of [`scan_text`] (a row of the reference's list of dicts).
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub term: String,
    pub term_norm: String,
    pub expansion: Option<String>,
    pub definition: Option<String>,
    pub pattern: &'static str,
    pub strength: f64,
    /// Code point offset of the term; -1 when the cleaned term is not found in the text (the reference's `str.find`).
    pub start: i64,
    pub end: i64,
    pub quote: String,
    pub kind_guess: Option<&'static str>,
    pub consistent: Option<bool>,
    /// The hit that states the long form's claim ("Compost Tracker (CT)" also says "Compost Tracker" is "CT").
    pub reverse: bool,
}

impl Hit {
    /// The reference's dict of this hit (`reverse` only on reverse hits, as the reference sets it).
    #[must_use]
    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "term": self.term, "term_norm": self.term_norm, "expansion": self.expansion, "definition": self.definition,
            "pattern": self.pattern, "strength": self.strength, "start": self.start, "end": self.end, "quote": self.quote,
            "kind_guess": self.kind_guess, "consistent": self.consistent,
        });
        if self.reverse {
            v["reverse"] = json!(true);
        }
        v
    }
}

struct Spec<'a> {
    pattern: &'static Pattern,
    term: &'a str,
    start: i64,
    end: i64,
    expansion: Option<&'a str>,
    definition: Option<&'a str>,
    consistent: Option<bool>,
}

/// `_hit(pat, term, start, end, text, ...)`.
fn make_hit(chars: &[char], s: &Spec<'_>) -> Hit {
    Hit {
        term: s.term.to_string(),
        term_norm: nkey(s.term),
        expansion: s.expansion.map(str::to_string),
        definition: s.definition.map(str::to_string),
        pattern: s.pattern.name,
        strength: s.pattern.strength,
        start: s.start,
        end: s.end,
        quote: norm_ws(&py_slice(chars, s.start, s.end)),
        kind_guess: kind_from_definition(s.definition.or(s.expansion).unwrap_or("")),
        consistent: s.consistent,
        reverse: false,
    }
}

fn pattern(name: &str) -> Option<&'static Pattern> {
    patterns().iter().find(|p| p.name == name)
}

fn group_text(caps: &tks_dates::pyre::Caps, chars: &[char], idx: usize) -> String {
    caps.text(chars, idx).unwrap_or_default()
}

fn group_start(caps: &tks_dates::pyre::Caps, idx: usize) -> usize {
    caps.span(idx).map_or(0, |s| s.0)
}

/// `scan_text(text)`: deterministic definitional-pattern hits (verbatim quote, offsets, strength).
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn scan_text(text: &str) -> Vec<Hit> {
    let chars: Vec<char> = text.chars().collect();
    let mut hits: Vec<Hit> = Vec::new();
    let comp = compiled();

    // aka / short_for
    for name in ["aka", "short_for"] {
        let (Some(p), Some(rx)) = (pattern(name), comp.get(name)) else {
            continue;
        };
        for m in rx.re.find_all(&chars) {
            let term = clean_term(&group_text(&m, &chars, rx.g("term")));
            let exp_raw = group_text(&m, &chars, rx.g("exp"));
            let exp = clean_phrase(&exp_raw);
            if !term_ok(&term) || exp.is_empty() || key_eq(&term, &exp) {
                continue;
            }
            let cons = (name == "short_for" && looks_acronym(&term)).then(|| initials_ok(&term, &exp));
            let term_chars: Vec<char> = term.chars().collect();
            let start = start_of(&chars, &term_chars, to_i64(group_start(&m, rx.g("term"))));
            let end = to_i64(phrase_end(&exp_raw, &exp, group_start(&m, rx.g("exp"))));
            hits.push(make_hit(
                &chars,
                &Spec {
                    pattern: p,
                    term: &term,
                    start,
                    end,
                    expansion: Some(&exp),
                    definition: None,
                    consistent: cons,
                },
            ));
            if p.symmetric && term_ok(&exp) && exp.chars().next().is_some_and(char::is_uppercase) {
                let mut rev = make_hit(
                    &chars,
                    &Spec {
                        pattern: p,
                        term: &exp,
                        start,
                        end,
                        expansion: Some(&term),
                        definition: None,
                        consistent: None,
                    },
                );
                rev.reverse = true;
                hits.push(rev);
            }
        }
    }

    // phrase_initialism
    if let (Some(p), Some(rx)) = (pattern("phrase_initialism"), comp.get("phrase_initialism")) {
        for m in rx.re.find_all(&chars) {
            let acr = group_text(&m, &chars, rx.g("term"));
            let pre_start = group_start(&m, rx.g("pre"));
            let pre = group_text(&m, &chars, rx.g("pre"));
            let spans = word_spans(&pre);
            for k in 2..=spans.len().min(8) {
                let tail = &spans[spans.len() - k..];
                let phrase = tail.iter().map(|(_, w)| w.as_str()).collect::<Vec<_>>().join(" ");
                if initials_ok(&acr, &phrase) {
                    let start = to_i64(pre_start + tail[0].0);
                    hits.push(make_hit(
                        &chars,
                        &Spec {
                            pattern: p,
                            term: &acr,
                            start,
                            end: to_i64(m.end()),
                            expansion: Some(&phrase),
                            definition: None,
                            consistent: Some(true),
                        },
                    ));
                    break;
                }
            }
        }
    }

    // initialism_phrase
    if let (Some(p), Some(rx)) = (pattern("initialism_phrase"), comp.get("initialism_phrase")) {
        for m in rx.re.find_all(&chars) {
            let exp_raw = group_text(&m, &chars, rx.g("exp"));
            let exp = py_strip(&exp_raw);
            let acr = group_text(&m, &chars, rx.g("term"));
            if initials_ok(&acr, exp) {
                hits.push(make_hit(
                    &chars,
                    &Spec {
                        pattern: p,
                        term: &acr,
                        start: to_i64(m.start()),
                        end: to_i64(m.end()),
                        expansion: Some(exp),
                        definition: None,
                        consistent: Some(true),
                    },
                ));
            }
        }
    }

    // means / is_a
    for name in ["means", "is_a"] {
        let (Some(p), Some(rx)) = (pattern(name), comp.get(name)) else {
            continue;
        };
        for m in rx.re.find_all(&chars) {
            let term = clean_term(&group_text(&m, &chars, rx.g("term")));
            if term_ok(&term) {
                let term_chars: Vec<char> = term.chars().collect();
                let start = start_of(&chars, &term_chars, to_i64(group_start(&m, rx.g("term"))));
                let def = group_text(&m, &chars, rx.g("def"));
                hits.push(make_hit(
                    &chars,
                    &Spec {
                        pattern: p,
                        term: &term,
                        start,
                        end: to_i64(m.end()),
                        expansion: None,
                        definition: Some(py_strip(&def)),
                        consistent: None,
                    },
                ));
            }
        }
    }

    scan_lines(text, &chars, comp, &mut hits);

    // the long form of an acronym is evidence too
    let reversible: Vec<Hit> = hits
        .iter()
        .filter(|h| {
            h.expansion.is_some()
                && !h.reverse
                && matches!(h.pattern, "phrase_initialism" | "initialism_phrase" | "short_for")
                && h.consistent == Some(true)
        })
        .cloned()
        .collect();
    for h in reversible {
        let Some(exp) = h.expansion.clone() else { continue };
        if term_ok(&exp) {
            hits.push(Hit {
                term_norm: nkey(&exp),
                term: exp,
                expansion: Some(h.term.clone()),
                reverse: true,
                ..h
            });
        }
    }

    let mut seen = std::collections::HashSet::new();
    hits.into_iter()
        .filter(|h| {
            !h.term_norm.is_empty() && seen.insert((h.term_norm.clone(), h.pattern, h.start, h.reverse))
        })
        .collect()
}

/// `[(t.start(), t.group()) for t in re.finditer(r"\S+", s)]`.
fn word_spans(s: &str) -> Vec<(usize, String)> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if is_py_space(chars[i]) {
            i += 1;
            continue;
        }
        let st = i;
        while i < chars.len() && !is_py_space(chars[i]) {
            i += 1;
        }
        out.push((st, chars[st..i].iter().collect()));
    }
    out
}

/// The per-line scan: glossary tables, then `colon_line` / `dash_item`.
fn scan_lines(text: &str, chars: &[char], comp: &HashMap<&'static str, Compiled>, hits: &mut Vec<Hit>) {
    let mut off: usize = 0;
    let mut in_table = false;
    for line in text.split('\n') {
        let stripped = py_strip(line);
        let cells: Vec<&str> = if stripped.contains('|') {
            stripped.trim_matches('|').split('|').map(py_strip).collect()
        } else {
            Vec::new()
        };
        let line_len = clen(line);
        if cells.len() >= 2 {
            if stripped
                .chars()
                .all(|c| is_py_space(c) || matches!(c, ':' | '|' | '-'))
            {
                // separator row
            } else if TABLE_TERM_HEADERS.contains(&cells[0].to_lowercase().as_str())
                && TABLE_DEF_HEADERS.contains(&cells[1].to_lowercase().as_str())
            {
                in_table = true;
            } else if in_table
                && !cells[0].is_empty()
                && !cells[1].is_empty()
                && let Some(p) = pattern("glossary_table")
            {
                let exp = (looks_acronym(cells[0]) && initials_ok(cells[0], cells[1])).then_some(cells[1]);
                let lead = line.chars().take_while(|c| is_py_space(*c)).count();
                let s0 = to_i64(off + lead);
                hits.push(make_hit(
                    chars,
                    &Spec {
                        pattern: p,
                        term: cells[0],
                        start: s0,
                        end: s0 + to_i64(clen(stripped)),
                        expansion: exp,
                        definition: Some(cells[1]),
                        consistent: exp.map(|_| true),
                    },
                ));
            }
            off += line_len + 1;
            continue;
        }
        in_table = false;
        let lchars: Vec<char> = line.chars().collect();
        for name in ["colon_line", "dash_item"] {
            let (Some(p), Some(rx)) = (pattern(name), comp.get(name)) else {
                continue;
            };
            let Some(m) = rx.re.match_start(&lchars) else {
                continue;
            };
            let term = clean_term(&group_text(&m, &lchars, rx.g("term")));
            if name == "colon_line"
                && (HEADER_WORDS.contains(&term.to_lowercase().as_str()) || py_split(&term).len() > 5)
            {
                break;
            }
            if term_ok(&term) {
                let def = group_text(&m, &lchars, rx.g("def"));
                hits.push(make_hit(
                    chars,
                    &Spec {
                        pattern: p,
                        term: &term,
                        start: to_i64(off + group_start(&m, rx.g("term"))),
                        end: to_i64(off + clen(line.trim_end_matches(is_py_space))),
                        expansion: None,
                        definition: Some(py_strip(&def)),
                        consistent: None,
                    },
                ));
            }
            break;
        }
        off += line_len + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brief(h: &Hit) -> (&str, &str, i64, i64, &str, bool) {
        (
            h.term.as_str(),
            h.pattern,
            h.start,
            h.end,
            h.quote.as_str(),
            h.reverse,
        )
    }

    #[test]
    fn every_pattern_compiles() {
        for p in patterns().iter().filter(|p| !p.table) {
            assert!(compile_py(&p.regex, !p.line).is_ok(), "{}", p.name);
        }
        assert_eq!(compiled().len(), 8);
    }

    #[test]
    fn named_groups_and_multiline() {
        let Ok(c) = compile_py(r"^(?P<a>x)(?:y)(?P<b>[\t\n]z)", true) else {
            return;
        };
        assert_eq!((c.g("a"), c.g("b")), (1, 2));
        let t: Vec<char> = "q\nxy\tz".chars().collect();
        let m = c.re.find_all(&t);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].span(2), Some((4, 6)));
        // `^` after a newline only, not mid-line
        let t: Vec<char> = "axy\tz".chars().collect();
        assert!(c.re.find_all(&t).is_empty());
    }

    #[test]
    fn stems() {
        for (t, want) in [
            ("processes", "process"),
            ("tions", "tion"),
            ("ion", "ion"),
            ("boxes", "boxe"),
            ("runner", "runn"),
            ("class", "class"),
            ("abcing", "abcing"),
        ] {
            assert_eq!(stem(t), want, "{t}");
        }
    }

    #[test]
    fn phrase_and_term_cleaning() {
        assert_eq!(
            clean_phrase("Compost Tracker, which logs bins"),
            "Compost Tracker"
        );
        assert_eq!(clean_phrase("X and y"), "X");
        assert_eq!(
            clean_phrase("Compost Tracker and Seed Bank"),
            "Compost Tracker and Seed Bank"
        );
        assert_eq!(clean_phrase("e.g. Tracker"), "e.g. Tracker");
        assert_eq!(clean_phrase("a b c d e f g h i j"), "a b c d e f g h");
        assert_eq!(clean_phrase("  "), "");
        assert_eq!(clean_term("the Compost Tracker of"), "Compost Tracker");
        assert_eq!(clean_term("the"), "the");
        // the Unicode 13 `islower` of the three code points that changed later
        assert_eq!(clean_phrase("x and \u{295}y"), "x");
        assert_eq!(clean_phrase("x and \u{10fc}y"), "x and \u{10fc}y");
    }

    #[test]
    fn initials_and_equivalence() {
        assert!(initials_ok("CT", "The Compost Tracker"));
        assert!(initials_ok("PALS", "Parcel Archive Lookup Service"));
        assert!(initials_ok("C.T.", "Compost Tracker"));
        assert!(!initials_ok("CT", "\u{c7}ompost Tracker"));
        assert!(!initials_ok("R21", "Raised 21"));
        assert!(!initials_ok("", "Alpha"));
        assert!(expansions_equivalent(
            "Data Feed Processor",
            "data feed processing"
        ));
        assert!(expansions_equivalent("A B", "B A"));
        assert!(!expansions_equivalent("", ""));
        assert!(!expansions_equivalent("Garden Manager", "Garden Management"));
        assert!(
            looks_acronym(" CTs ")
                && looks_acronym("S3")
                && !looks_acronym("ABCDEFGHIJK")
                && !looks_acronym("Ct")
                && !looks_acronym("s")
                && !looks_acronym("")
        );
        assert!(looks_acronym("ABCDEFGHIJs") && !looks_acronym("ABCDEFGHIJKs"));
        assert_eq!(
            kind_from_definition("the lead engineer for compost"),
            Some("Person")
        );
        assert_eq!(
            kind_from_definition("the eighth word is a platform one two three four five six seven platform"),
            Some("Service")
        );
        assert_eq!(
            kind_from_definition("one two three four five six seven eight tool"),
            None
        );
    }

    #[test]
    fn scanner_double_space_term_starts_at_the_match() {
        // row 38, D90: the cleaned term is not found verbatim; the match start is the answer, never -1
        let hits = scan_text("Compost  Tracker means a tool for beds.");
        assert_eq!(hits.len(), 1);
        assert_eq!(
            brief(&hits[0]),
            (
                "Compost Tracker",
                "means",
                0,
                38,
                "Compost Tracker means a tool for beds",
                false
            )
        );
        assert_eq!(hits[0].definition.as_deref(), Some("a tool for beds"));
    }

    #[test]
    fn scanner_initialism_and_reverse() {
        let hits = scan_text("Parcel Archive Lookup Service (PALS) runs nightly.");
        let b: Vec<_> = hits.iter().map(brief).collect();
        assert_eq!(
            b,
            [
                (
                    "PALS",
                    "phrase_initialism",
                    0,
                    36,
                    "Parcel Archive Lookup Service (PALS)",
                    false
                ),
                (
                    "Parcel Archive Lookup Service",
                    "phrase_initialism",
                    0,
                    36,
                    "Parcel Archive Lookup Service (PALS)",
                    true
                ),
            ]
        );
        assert_eq!(hits[0].consistent, Some(true));
        assert_eq!(hits[0].kind_guess, Some("Service"));
        assert_eq!(hits[1].to_json()["reverse"], true);
        assert!(hits[0].to_json().get("reverse").is_none());
    }

    #[test]
    fn scanner_lines_tables_and_is_a() {
        let t = "SE, short for Sync Engine, ships.\n- Seed Bank \u{2014} the place for seeds\n";
        let b: Vec<_> = scan_text(t)
            .iter()
            .map(|h| (h.term.clone(), h.pattern, h.start, h.end))
            .collect();
        assert_eq!(
            b,
            [
                ("SE".to_string(), "short_for", 0, 25),
                ("Seed Bank".to_string(), "dash_item", 36, 67),
                ("Sync Engine".to_string(), "short_for", 0, 25),
            ]
        );
        let hits = scan_text("| Term | Definition |\n|---|---|\n| CT | Compost Tracker |\n");
        assert_eq!(hits.len(), 1);
        assert_eq!(
            (hits[0].pattern, hits[0].start, hits[0].end),
            ("glossary_table", 32, 56)
        );
        assert_eq!(hits[0].expansion.as_deref(), Some("Compost Tracker"));
        assert_eq!(hits[0].consistent, Some(true));
        let hits = scan_text("Foo is a long thing here.\nBar is a nice thing here.");
        assert_eq!(
            hits.iter()
                .map(|h| (h.term.as_str(), h.start, h.end))
                .collect::<Vec<_>>(),
            [("Foo", 0, 24), ("Bar", 26, 50)]
        );
        // header words are no term; mid-sentence `is a` is not a hit
        assert_eq!(
            scan_text("To: somebody@example.com is fine ok"),
            Vec::<Hit>::new()
        );
        assert_eq!(scan_text("we think Foo is a long thing here."), Vec::<Hit>::new());
    }

    #[test]
    fn confidence_model() {
        let i = |strength, fidelity, docs| ConfidenceIn {
            strength,
            fidelity,
            inconsistent: false,
            match_score: 1.0,
            type_mismatch: false,
            docs,
        };
        let Ok(o) = confidence(&i(1.0, Some("RAW_TRANSCRIPT"), 1.0)) else {
            return;
        };
        assert_eq!(
            (o.confidence, o.bonus, o.match_factor, o.alias_ok, o.new_ok),
            (0.97, 0.0, 1.0, true, true)
        );
        let Ok(o) = confidence(&ConfidenceIn {
            strength: 0.92,
            fidelity: Some("STT_SUMMARY"),
            inconsistent: false,
            match_score: 0.9,
            type_mismatch: false,
            docs: 1.0,
        }) else {
            return;
        };
        assert_eq!(
            (o.confidence, o.match_factor, o.alias_ok, o.new_ok),
            (0.848, 0.97, false, false)
        );
        // the bonus is capped, a document count below one subtracts
        assert!((bonus_for(9.0) - 0.10).abs() < f64::EPSILON && bonus_for(0.0) < 0.0);
        assert!((fidelity_factor(None, Some("EMAIL")) - 0.97).abs() < f64::EPSILON);
        assert!((fidelity_factor(Some(""), Some("DERIVED")) - 0.92).abs() < f64::EPSILON);
        assert!((fidelity_factor(Some("BOGUS"), Some("DESIGN_DOC")) - 0.95).abs() < f64::EPSILON);
    }

    #[test]
    fn helpers() {
        assert_eq!(digest("abc"), "ba7816bf8f01cfea4141");
        assert_eq!(digits("a12b\u{663}4"), ["12", "\u{663}4"]);
        assert_eq!(tokens("a-b&c 9"), ["a", "b&c", "9"]);
        assert_eq!(nkey("The Beds"), "the bed");
        assert!(key_eq("Compost-Tracker", "compost tracker"));
        assert_eq!(py_slice(&['a', 'b', 'c'], -1, 3), "c");
        assert_eq!(py_slice(&['a', 'b', 'c'], -1, 1), "");
        assert_eq!(find_from(&['a', 'b', 'a'], &['a'], 1), 2);
        assert_eq!(find_from(&['a'], &['b'], 0), -1);
        assert_eq!(phrase_end("Seed Bank, the bank", "Seed Bank", 10), 19);
    }
}
