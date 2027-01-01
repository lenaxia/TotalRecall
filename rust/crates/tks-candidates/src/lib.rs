//! `tks-candidates`: the pair-level half of `tks/candidates.py` (M1 of rustB).
//!
//! Everything that compares two surfaces without a registry: [`normalize`], [`stem`], [`phonetic_key`], [`levenshtein`],
//! [`make_form`], [`token_weights`], [`score_forms`] / [`pair_score`] with the identifier and token-alignment guards, [`classify`]
//! (generic surfaces), and a port of `difflib.SequenceMatcher` ([`difflib`]) for the one-to-one token alignment. The registry side
//! (`Index`, `propose`, `cluster_surfaces`) lives in `tks-matcher`.
//!
//! Scores are `f64` quantised once with [`tks_core::numeric::q3f`] where the reference quantises (`q3f`), so a band decision compares
//! the same value as the reference. Lengths are Unicode scalar values (Python `len`).
//!
//! Deliberate differences, all invisible to the shipped cases: where the reference sums weights over a Python `set` (iteration
//! order depends on the hash seed) the sum runs over sorted tokens, so it is deterministic.

#[rustfmt::skip] // generated: byte-for-byte what rust/tools/gen_cues.py prints
pub mod cues;
pub mod difflib;
pub mod memo;
pub mod pychars;
pub use memo::{MemoScope, PersistentScores, bounded_levenshtein, ratio_at_least, score_cache_path};

use pychars::{clen, is_decimal, is_digit, str_isalpha};
use std::collections::{BTreeMap, BTreeSet};
use tks_core::CollectBTree;
use tks_core::SortDyn;
use tks_textnorm::{is_py_space, loose_key};

pub const LIKELY: f64 = 0.85;
pub const POSSIBLE: f64 = 0.60;
pub const FLOOR: f64 = 0.35;
pub const GENERIC_WEIGHT: f64 = 0.35;
pub const FREQ_FLOOR: f64 = 0.25;
pub const CAP_DISTINCT: f64 = 0.74;
pub const CAP_IDENTIFIER: f64 = 0.70;
pub const SHORT_TOKEN: usize = 4;
pub const PHONETIC_LONG: usize = 6;
pub const DISTINCT_RATIO: f64 = 0.7;

const STOP: [&str; 10] = ["the", "a", "an", "of", "and", "for", "to", "in", "on", "at"];

#[must_use]
pub fn is_stop(t: &str) -> bool {
    STOP.contains(&t)
}

/// A token down-weighted by default (the reference's `GENERIC_TOKENS`).
#[must_use]
pub fn is_generic_token(t: &str) -> bool {
    cues::GENERIC_TOKENS.contains(&t)
}

/// `q3f` for a finite score (the reference's quantisation); a non-finite value is returned unchanged.
#[must_use]
pub fn q(x: f64) -> f64 {
    tks_core::numeric::q3f(x).unwrap_or(x)
}

/// A small count as `f64` (exact: lengths and counts here stay far below 2^32).
fn num(n: usize) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

/// `band(score)`.
#[must_use]
pub fn band(score: f64) -> &'static str {
    if score >= LIKELY {
        "likely_variant"
    } else if score >= POSSIBLE {
        "possible_variant"
    } else {
        "new_concept"
    }
}

// ---------------------------------------------------------------------------------------------
// normalisation, stems, phonetic key, edit distance
// ---------------------------------------------------------------------------------------------

/// `normalize(s)` = `loose_key(s)`.
#[must_use]
pub fn normalize(s: &str) -> String {
    loose_key(s, false)
}

fn drop_last_chars(t: &str, n: usize) -> String {
    let count = clen(t);
    t.chars().take(count.saturating_sub(n)).collect()
}

/// The matcher's naive plural stemmer (`_stem`): `series -> sery`, `buses -> buse` are the reference's behaviour.
#[must_use]
pub fn stem(t: &str) -> String {
    let n = clen(t);
    if t.chars().any(is_digit) || n <= 3 {
        return t.to_string();
    }
    if t.ends_with("ies") && n > 4 {
        return format!("{}y", drop_last_chars(t, 3));
    }
    // re.search(r"(ss|x|ch|sh)es$", t): `$` also matches before one final newline
    let core = t.strip_suffix('\n').unwrap_or(t);
    if ["sses", "xes", "ches", "shes"]
        .iter()
        .any(|suf| core.ends_with(suf))
    {
        return drop_last_chars(t, 2);
    }
    if t.ends_with('s') && !(t.ends_with("ss") || t.ends_with("us") || t.ends_with("is")) {
        return drop_last_chars(t, 1);
    }
    t.to_string()
}

fn replace_before(w: &str, from: char, to: char, before: &str) -> String {
    let chars: Vec<char> = w.chars().collect();
    let mut out = String::with_capacity(w.len());
    for (i, &c) in chars.iter().enumerate() {
        if c == from && chars.get(i + 1).is_some_and(|n| before.contains(*n)) {
            out.push(to);
        } else {
            out.push(c);
        }
    }
    out
}

/// Metaphone-style key: robust to vowel changes and common sound-alike spellings.
#[must_use]
pub fn phonetic_key(word: &str) -> String {
    let mut w: String = word
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect();
    if w.is_empty() {
        return String::new();
    }
    for (a, b) in [
        ("kn", "n"),
        ("gn", "n"),
        ("pn", "n"),
        ("wr", "r"),
        ("ps", "s"),
        ("wh", "w"),
        ("ae", "e"),
    ] {
        if let Some(rest) = w.strip_prefix(a) {
            w = format!("{b}{rest}");
            break;
        }
    }
    if let Some(rest) = w.strip_prefix('x') {
        w = format!("s{rest}");
    }
    for (a, b) in [
        ("sch", "sk"),
        ("tch", "X"),
        ("ph", "f"),
        ("ck", "k"),
        ("dg", "j"),
        ("gh", ""),
        ("sh", "X"),
        ("ch", "X"),
        ("th", "t"),
        ("q", "k"),
        ("z", "s"),
    ] {
        w = w.replace(a, b);
    }
    w = replace_before(&w, 'c', 's', "eiy");
    w = w.replace('c', "k");
    w = replace_before(&w, 'g', 'j', "eiy");
    w = w.replace('x', "ks").replace('X', "x");
    let mut out: Vec<char> = Vec::with_capacity(w.len());
    for (i, ch) in w.chars().enumerate() {
        if i > 0 && "aeiouyhw".contains(ch) {
            continue;
        }
        if out.last() == Some(&ch) {
            continue;
        }
        out.push(ch);
    }
    out.into_iter().collect()
}

/// Edit distance in code points.
#[must_use]
pub fn levenshtein(a: &str, b: &str) -> usize {
    if a == b {
        return 0;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = Vec::with_capacity(b.len() + 1);
        cur.push(i + 1);
        for (j, cb) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(ca != cb);
            cur.push((prev[j + 1] + 1).min(cur[j] + 1).min(sub));
        }
        prev = cur;
    }
    prev[b.len()]
}

/// `1 - levenshtein / max(len)`; two empty strings are identical.
#[must_use]
pub fn ratio(a: &str, b: &str) -> f64 {
    let m = clen(a).max(clen(b));
    if m == 0 {
        1.0
    } else {
        1.0 - num(levenshtein(a, b)) / num(m)
    }
}

// ---------------------------------------------------------------------------------------------
// forms
// ---------------------------------------------------------------------------------------------

/// A surface prepared for comparison (the reference's `Form`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    pub raw: String,
    /// normalised tokens
    pub toks: Vec<String>,
    /// stemmed tokens
    pub stoks: Vec<String>,
    /// `stoks` joined with one space
    pub key: String,
    /// `stoks` concatenated (hyphen/space/underscore insensitive)
    pub compact: String,
    /// concatenated per-token phonetic keys
    pub phon: String,
    pub has_digit: bool,
    /// signatures of identifier-like raw tokens
    pub idents: Vec<Vec<String>>,
}

fn ident_sig(token: &str) -> Vec<String> {
    let lower = token.to_lowercase();
    let chars: Vec<char> = lower.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let pred: fn(char) -> bool = if c.is_ascii_lowercase() {
            |x| x.is_ascii_lowercase()
        } else if is_decimal(c) {
            is_decimal
        } else {
            i += 1;
            continue;
        };
        let start = i;
        while i < chars.len() && pred(chars[i]) {
            i += 1;
        }
        out.push(chars[start..i].iter().collect());
    }
    out
}

fn has_separated_ident(t: &str) -> bool {
    let alnum = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    let chars: Vec<char> = t.chars().collect();
    chars
        .windows(3)
        .any(|w| alnum(w[0]) && matches!(w[1], '-' | '_' | '.' | '/') && alnum(w[2]))
}

fn idents(raw: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for t in raw.to_lowercase().split(is_py_space).filter(|t| !t.is_empty()) {
        let t = t.trim_matches(|c: char| "()[]{}<>,;:!?\"'".contains(c));
        if t.is_empty() {
            continue;
        }
        let mixed = t.chars().any(|c| c.is_ascii_lowercase()) && t.chars().any(is_decimal);
        if mixed || has_separated_ident(t) {
            let sig = ident_sig(t);
            if !sig.is_empty() {
                out.push(sig);
            }
        }
    }
    out
}

fn phon_of(toks: &[String]) -> String {
    toks.iter().map(|t| phonetic_key(t)).collect()
}

#[must_use]
pub fn make_form(raw: &str) -> Form {
    let toks: Vec<String> = normalize(raw)
        .split(' ')
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect();
    let stoks: Vec<String> = toks.iter().map(|t| stem(t)).collect();
    let has_digit = toks.concat().chars().any(is_digit);
    Form {
        raw: raw.to_string(),
        key: stoks.join(" "),
        compact: stoks.concat(),
        phon: phon_of(&toks),
        has_digit,
        idents: idents(raw),
        toks,
        stoks,
    }
}

// ---------------------------------------------------------------------------------------------
// token weights
// ---------------------------------------------------------------------------------------------

/// Token weights; a token that is not listed weighs [`GENERIC_WEIGHT`] when generic, else 1.
pub type Weights = BTreeMap<String, f64>;

fn weight(w: &Weights, t: &str) -> f64 {
    w.get(t)
        .copied()
        .unwrap_or(if is_generic_token(t) { GENERIC_WEIGHT } else { 1.0 })
}

/// Inverse-frequency weights over DISTINCT surface keys: a token seen in one form weighs 1, one that recurs `1/(1+ln df)`
/// (floor [`FREQ_FLOOR`]); generic tokens cap at [`GENERIC_WEIGHT`]. Only weights below 1 are listed, quantised with `q3f`.
#[must_use]
pub fn token_weights(forms: &[Form]) -> Weights {
    let mut df: BTreeMap<&str, usize> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for f in forms {
        if f.key.is_empty() || !seen.insert(f.key.as_str()) {
            continue;
        }
        let uniq: BTreeSet<&str> = f.stoks.iter().map(String::as_str).collect();
        for t in uniq {
            *df.entry(t).or_insert(0) += 1;
        }
    }
    let mut out = Weights::new();
    for (t, c) in df {
        let mut w = if c < 2 {
            1.0
        } else {
            FREQ_FLOOR.max(1.0 / (1.0 + num(c).ln()))
        };
        if is_generic_token(t) {
            w = w.min(GENERIC_WEIGHT);
        }
        if w < 1.0 {
            out.insert(t.to_string(), q(w));
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// conflicts and guards
// ---------------------------------------------------------------------------------------------

fn digit_runs(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in s.chars() {
        if is_decimal(c) {
            cur.push(c);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn by_len<'a>(x: &'a str, y: &'a str) -> (&'a str, &'a str) {
    if clen(y) < clen(x) { (y, x) } else { (x, y) }
}

/// `_identifier_conflict`: identifiers that differ by digits or by a short suffix.
fn digit_conflict(a: &Form, b: &Form) -> Option<&'static str> {
    if !(a.has_digit || b.has_digit) || a.compact == b.compact {
        return None;
    }
    if digit_runs(&a.compact) != digit_runs(&b.compact) {
        return Some("identifiers differ in digits");
    }
    let (short, long) = by_len(&a.compact, &b.compact);
    if long.starts_with(short) && clen(long) - clen(short) <= 2 {
        return Some("identifiers differ by a short suffix");
    }
    None
}

fn initials(toks: &[String], skip_stop: bool) -> String {
    toks.iter()
        .filter(|t| !(skip_stop && is_stop(t)))
        .filter_map(|t| t.chars().next().filter(|c| pychars::is_alpha(*c)))
        .collect()
}

fn acronym(short: &Form, long: &Form) -> Option<f64> {
    if short.toks.len() != 1 || !str_isalpha(&short.compact) || !(2..=8).contains(&clen(&short.compact)) {
        return None;
    }
    if long.toks.len() < 2 || long.has_digit {
        return None;
    }
    if short.compact == initials(&long.toks, true) || short.compact == initials(&long.toks, false) {
        return Some(if clen(&short.compact) >= 3 { 0.88 } else { 0.7 });
    }
    None
}

/// One-to-one aligned `(token_a, token_b)` pairs that DIFFER (insertions, deletions and n-to-m rewrites give none).
#[must_use]
pub fn align_pairs(a: &Form, b: &Form) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for (tag, i1, i2, j1, j2) in difflib::opcodes(&a.stoks, &b.stoks) {
        if tag == difflib::Tag::Replace && i2 - i1 == j2 - j1 {
            for (x, y) in a.stoks[i1..i2].iter().zip(&b.stoks[j1..j2]) {
                pairs.push((x.clone(), y.clone()));
            }
        }
    }
    pairs
}

/// Reason string when two differing aligned tokens are different things, else `None`.
#[must_use]
pub fn pair_conflict(x: &str, y: &str) -> Option<String> {
    let (lo, hi) = by_len(x, y);
    if clen(lo) >= 2 && hi.starts_with(lo) {
        return None;
    }
    let (px, py) = (phonetic_key(x), phonetic_key(y));
    if !px.is_empty() && px == py && clen(lo) >= PHONETIC_LONG {
        return None;
    }
    if clen(x) <= SHORT_TOKEN && clen(y) <= SHORT_TOKEN {
        return Some(format!("short tokens '{x}' / '{y}' differ"));
    }
    if ratio_at_least(x, y, DISTINCT_RATIO) < DISTINCT_RATIO {
        return Some(format!("distinct words '{x}' / '{y}'"));
    }
    None
}

/// Why two surfaces must not be treated as variants despite a high whole-string score.
#[must_use]
pub fn token_conflict(a: &Form, b: &Form) -> Option<String> {
    if !a.phon.is_empty() && a.phon == b.phon && clen(&a.phon) >= 5 {
        return None;
    }
    align_pairs(a, b).iter().find_map(|(x, y)| pair_conflict(x, y))
}

fn sig_compatible(sa: &[String], sb: &[String]) -> bool {
    if sa == sb {
        return true;
    }
    if sa.len() != sb.len() {
        return false;
    }
    sa.iter()
        .zip(sb)
        .all(|(x, y)| x == y || (str_isalpha(x) && str_isalpha(y) && pair_conflict(x, y).is_none()))
}

/// Both surfaces hold identifier-like tokens and they differ in some segment (a pure spelling difference of an alphabetic
/// segment, `harbor-view` / `harbour-view`, is not a conflict).
#[must_use]
pub fn identifier_conflict(a: &Form, b: &Form) -> Option<&'static str> {
    if a.idents.is_empty() || b.idents.is_empty() {
        return None;
    }
    let (sa, sb): (BTreeSet<&Vec<String>>, BTreeSet<&Vec<String>>) =
        (a.idents.iter().collect(), b.idents.iter().collect());
    if sa == sb {
        return None;
    }
    for (xs, ys) in [(&a.idents, &b.idents), (&b.idents, &a.idents)] {
        for sx in xs {
            if !ys.iter().any(|sy| sig_compatible(sx, sy)) {
                return Some("identifier-like tokens differ in a segment");
            }
        }
    }
    None
}

fn core(f: &Form, w: &Weights) -> String {
    let keep: String = f
        .stoks
        .iter()
        .filter(|t| weight(w, t) >= 0.5)
        .map(String::as_str)
        .collect();
    if keep.is_empty() { f.compact.clone() } else { keep }
}

// ---------------------------------------------------------------------------------------------
// scoring
// ---------------------------------------------------------------------------------------------

struct Comp {
    name: &'static str,
    score: f64,
    reason: String,
}

fn comp(name: &'static str, score: f64, reason: String) -> Comp {
    Comp { name, score, reason }
}

fn token_set(f: &Form) -> BTreeSet<&str> {
    f.stoks
        .iter()
        .map(String::as_str)
        .filter(|t| !is_stop(t))
        .collect()
}

fn wsum<'a>(w: &Weights, it: impl Iterator<Item = &'a &'a str>) -> f64 {
    it.map(|t| weight(w, t)).sum()
}

fn token_component(a: &Form, b: &Form, w: &Weights, comps: &mut Vec<Comp>) {
    let (sa, sb) = (token_set(a), token_set(b));
    if sa.is_empty() || sb.is_empty() {
        return;
    }
    if sa == sb {
        comps.push(comp(
            "tokens",
            0.97,
            "same words in a different order".to_string(),
        ));
    } else if sa.is_subset(&sb) || sb.is_subset(&sa) {
        let (small, large) = if sa.is_subset(&sb) { (&sa, &sb) } else { (&sb, &sa) };
        let (ws, wl) = (wsum(w, small.iter()), wsum(w, large.iter()));
        let mut sc = 0.55 + 0.3 * (ws / wl);
        if ws < 1.0 {
            sc = sc.min(0.45);
        }
        let words: Vec<&str> = small.iter().copied().collect();
        comps.push(comp(
            "tokens",
            sc,
            format!("all words of '{}' appear in the other form", words.join(" ")),
        ));
    } else {
        let inter: BTreeSet<&str> = sa.intersection(&sb).copied().collect();
        if !inter.is_empty() {
            let union: BTreeSet<&str> = sa.union(&sb).copied().collect();
            let j = wsum(w, inter.iter()) / wsum(w, union.iter());
            let words: Vec<&str> = inter.iter().copied().collect();
            comps.push(comp(
                "tokens",
                0.6 * j,
                format!("shared words: {}", words.join(", ")),
            ));
        }
    }
}

fn fmt2(x: f64) -> String {
    tks_core::numeric::fmt(x, 2).unwrap_or_default()
}

fn components(a: &Form, b: &Form, w: &Weights, a_person: bool, b_person: bool) -> Vec<Comp> {
    let mut comps: Vec<Comp> = Vec::new();
    token_component(a, b, w, &mut comps);

    for (s, l) in [(a, b), (b, a)] {
        if let Some(ac) = acronym(s, l) {
            comps.push(comp(
                "acronym",
                ac,
                format!("'{}' is the initialism of '{}'", s.raw, l.raw),
            ));
        }
    }

    let (ca, cb) = (core(a, w), core(b, w));
    if clen(&ca).min(clen(&cb)) >= 4 {
        let r = ratio_at_least(&ca, &cb, 0.7);
        if r >= 0.7 {
            let base = if clen(&ca).max(clen(&cb)) >= 6 { r } else { r * 0.8 };
            let sc = base.min(0.93);
            comps.push(comp("edit", sc, format!("spelling similarity {}", fmt2(r))));
        }
    }

    if !a.phon.is_empty() && !b.phon.is_empty() {
        let (la, lb) = (clen(&a.phon), clen(&b.phon));
        if a.phon == b.phon && la >= 3 {
            comps.push(comp(
                "phonetic",
                if la >= 4 { 0.9 } else { 0.65 },
                format!("sounds alike (phonetic key '{}')", a.phon),
            ));
        } else if la.min(lb) >= 5 && ratio_at_least(&a.phon, &b.phon, 0.85) >= 0.85 {
            comps.push(comp("phonetic", 0.7, "sounds nearly alike".to_string()));
        }
    }

    let (short, long) = by_len(&a.compact, &b.compact);
    if clen(short) >= 4 {
        let (ls, ll) = (num(clen(short)), num(clen(long)));
        if long.starts_with(short) {
            comps.push(comp(
                "prefix",
                0.55 + 0.3 * ls / ll,
                "prefix of the other form".to_string(),
            ));
        } else if long.contains(short) {
            comps.push(comp(
                "prefix",
                0.5 + 0.25 * ls / ll,
                "substring of the other form".to_string(),
            ));
        }
    }

    for (s, l, lp) in [(a, b, b_person), (b, a, a_person)] {
        if lp && l.toks.len() >= 2 {
            let s0 = &s.toks[0];
            if s.toks.len() == 1 && clen(s0) >= 2 && *s0 == l.toks[0] {
                comps.push(comp("first-name", 0.7, format!("first name of '{}'", l.raw)));
            } else if s.toks.len() == 2
                && clen(s0) == 1
                && s.toks[1] == l.toks[l.toks.len() - 1]
                && l.toks[0].starts_with(s0.as_str())
            {
                comps.push(comp("initial", 0.78, format!("initial + surname of '{}'", l.raw)));
            }
        }
    }

    comps
}

/// Score two surface forms: `(score, reasons)`. Pure; symmetric except for the person rules. Memoised ([`memo`]): the result is a
/// function of the two raw strings, the person flags and the listed weights of their tokens.
#[must_use]
pub fn score_forms(a: &Form, b: &Form, w: &Weights, a_person: bool, b_person: bool) -> (f64, Vec<String>) {
    if !memo::active() {
        return score_forms_uncached(a, b, w, a_person, b_person);
    }
    let hit = memo::scored(memo::KeyRef::of(a, b, w, a_person, b_person), || {
        score_forms_uncached(a, b, w, a_person, b_person)
    });
    (hit.0, hit.1.clone())
}

/// [`score_forms`] without the memo (`_score_forms`).
#[must_use]
pub fn score_forms_uncached(
    a: &Form,
    b: &Form,
    w: &Weights,
    a_person: bool,
    b_person: bool,
) -> (f64, Vec<String>) {
    if a.toks.is_empty() || b.toks.is_empty() {
        return (0.0, Vec::new());
    }
    if a.key == b.key || (a.compact == b.compact && !a.compact.is_empty()) {
        return (
            1.0,
            vec!["exact after normalisation (case/punctuation/plural)".to_string()],
        );
    }
    let mut comps = components(a, b, w, a_person, b_person);
    if comps.is_empty() {
        return (0.0, Vec::new());
    }
    comps.sort_by_dyn(|x, y| y.score.total_cmp(&x.score)); // stable, descending
    let top = comps[0].name;
    let extra: BTreeSet<&str> = comps[1..]
        .iter()
        .filter(|c| c.score >= POSSIBLE && c.name != top)
        .map(|c| c.name)
        .collect();
    let mut score = (comps[0].score + 0.02 * num(extra.len())).min(0.99);
    let mut reasons: Vec<String> = comps
        .iter()
        .filter(|c| c.score >= FLOOR)
        .map(|c| c.reason.clone())
        .collect();
    if let Some(conflict) = digit_conflict(a, b)
        && score > FLOOR
    {
        score = score.min(FLOOR);
        return (q(score), vec![format!("{conflict}: not treated as a variant")]);
    }
    let guards = [
        (CAP_IDENTIFIER, identifier_conflict(a, b).map(str::to_string)),
        (CAP_DISTINCT, token_conflict(a, b)),
    ];
    for (cap, why) in guards {
        if let Some(why) = why
            && score > cap
        {
            score = cap;
            reasons.push(format!("{why}: capped at possible_variant"));
        }
    }
    (q(score), reasons)
}

/// `pair_score(a, b, person)`.
#[must_use]
pub fn pair_score(a: &str, b: &str, person: bool) -> (f64, Vec<String>) {
    score_forms(&make_form(a), &make_form(b), &Weights::new(), person, person)
}

mod classify_impl;
pub use classify_impl::{classify, is_generic};

#[cfg(test)]
mod tests;

/// `candidates.most_frequent` over values: the most frequent non-empty value. A tie goes to the value that sorts first under
/// `casefold()`, then under code point order, so the result depends neither on the order of `values` nor on any hash seed (D33).
/// `None` when there is no value.
#[must_use]
pub fn most_frequent<S: AsRef<str>>(values: &[S]) -> Option<String> {
    let mut counts: std::collections::BTreeMap<&str, i64> = std::collections::BTreeMap::new();
    for v in values {
        let v = v.as_ref();
        if !v.is_empty() {
            *counts.entry(v).or_insert(0) += 1;
        }
    }
    pick_most_frequent(counts)
}

/// [`most_frequent`] over a mapping value -> count (non-positive counts and empty values are ignored).
#[must_use]
pub fn most_frequent_counts<'a, I: IntoIterator<Item = (&'a str, i64)>>(counts: I) -> Option<String> {
    pick_most_frequent(
        counts
            .into_iter()
            .filter(|(v, n)| !v.is_empty() && *n > 0)
            .collect_btree(),
    )
}

fn pick_most_frequent(counts: std::collections::BTreeMap<&str, i64>) -> Option<String> {
    counts
        .into_iter()
        .min_by(|(a, na), (b, nb)| {
            nb.cmp(na)
                .then_with(|| tks_textnorm::casefold(a).cmp(&tks_textnorm::casefold(b)))
                .then_with(|| a.cmp(b))
        })
        .map(|(v, _)| v.to_string())
}
