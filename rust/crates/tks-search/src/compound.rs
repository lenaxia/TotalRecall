//! TF-1 (tokfold): a compound word written open, hyphenated or closed (`hard coded` / `hard-coded` / `hardcoded`, `follow up` /
//! `follow-up` / `followup`, `e-mail` / `email`) meets one search key, the stem of its closed form.
//!
//! The fold is data-driven: it applies only when the closed form is a word of the corpus (some row writes it closed). Nothing
//! here holds a word list. [`compounds`] reads the candidates of a text without any vocabulary (so a row's candidates can be cached
//! with the row); the [`crate::Corpus`] keeps a candidate only while its closed stem is one of its own terms, and the query side
//! ([`crate::query::parse_query_folded`]) folds by the same test.
//!
//! A candidate is
//! * a hyphenated word of exactly two alphabetic parts (`hard-coded`, `e-mail`, `re-run`): not a number range (`12-16`), an id
//!   (`RV-12345`, `tk-20301221-03`), a date, or a chain of three or more parts;
//! * two alphabetic words written next to each other on one line with nothing but spaces between them (`hard coded`, `follow
//!   up`), whose first word is no stop word and has two letters or more, and whose second has two letters or more and starts with
//!   no capital (`Pellow Gamma`, `Doug Rutherford` are names, not compounds), and whose first word starts with a capital only where
//!   a sentence or a line starts (`the Pellow test` is a name and a word). Neither word may be a part of a hyphenated word.
//!   TF-2: the second word of an open pair is no stop word (`fix it`, `see this`, `call me`: a pronoun, a determiner or another
//!   function word is never part of a compound), except a verb particle ([`PARTICLES`]: `set up`, `log in`, `sign off`). A particle
//!   pair is marked ([`Compound::particle`]): the corpus folds it only when it writes the closed form often enough as a plain word
//!   ([`particle_folds`]).

use crate::tokens::{is_stopword, stem};
use tks_core::SortDyn;
use tks_textnorm::loose_key;

/// TF-2: the verb particles (adverbs of direction) that make a phrasal verb with the word before them. A closed class of the language,
/// not of a corpus: `set up` / `setup`, `log in` / `login`, `sign off` / `signoff`, `back up` / `backup`.
pub const PARTICLES: &str = "back down in off on out over up";

/// TF-2: the mark a row's open particle pair is counted under (its closed stem followed by this character; never a term).
pub const PARTICLE_MARK: char = '\u{1}';

/// TF-2: a verb plus a particle written open (`set up`, `check in`, `pick up`) is as often a phrasal verb as the noun its closed form
/// names, so the open pair folds only when the corpus writes the compound as one word (closed, or hyphenated) in at least as many
/// rows as it writes the open pair: `one_word` rows write it closed or hyphenated, `open` rows write the open pair. The majority
/// spelling decides, no constant: `work in` (20 rows) against one `workin`, `pick up` (37) against 4 `pickup` stay two words;
/// `set up` (72) against 138 `setup`, `follow up` (77) against 112 `followup` / `follow-up` fold.
#[must_use]
pub fn particle_folds(one_word: usize, open: usize) -> bool {
    one_word >= open
}

fn is_particle(w: &str) -> bool {
    PARTICLES.split(' ').any(|p| p == w)
}

/// The hyphens that join the parts of a compound (not the dashes of a range).
fn is_hyphen(c: char) -> bool {
    matches!(c, '-' | '\u{2010}' | '\u{2011}')
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gap {
    /// spaces or tabs only
    Space,
    /// one hyphen, nothing else
    Hyphen,
    /// anything else (a line break, punctuation, nothing at the start or end)
    Other,
}

/// The words of a text (maximal runs of alphanumeric characters and apostrophes) with the gap before each and after the last.
fn words(text: &str) -> (Vec<(&str, Gap, usize)>, Gap) {
    let mut out: Vec<(&str, Gap, usize)> = Vec::new();
    let mut gap_start = 0usize;
    let mut i = 0usize;
    let b = text.as_bytes();
    let gap_of = |g: &str, first: bool| -> Gap {
        if first || g.is_empty() {
            return Gap::Other;
        }
        let mut cs = g.chars();
        if let (Some(c), None) = (cs.next(), cs.clone().next())
            && is_hyphen(c)
        {
            return Gap::Hyphen;
        }
        if g.chars().all(|c| c == ' ' || c == '\t' || c == '\u{a0}') {
            Gap::Space
        } else {
            Gap::Other
        }
    };
    while i < b.len() {
        let c = text[i..].chars().next().unwrap_or(' ');
        if c.is_alphanumeric() || c == '\'' || c == '\u{2019}' {
            let start = i;
            while i < b.len() {
                let d = text[i..].chars().next().unwrap_or(' ');
                if d.is_alphanumeric() || d == '\'' || d == '\u{2019}' || tks_textnorm::is_mark(d) {
                    i += d.len_utf8();
                } else {
                    break;
                }
            }
            let g = gap_of(&text[gap_start..start], out.is_empty());
            out.push((&text[start..i], g, start));
            gap_start = i;
        } else {
            i += c.len_utf8();
        }
    }
    let tail = gap_of(&text[gap_start..], false);
    let tail = if gap_start >= text.len() { Gap::Other } else { tail };
    (out, tail)
}

/// The folded (casefolded, accent-free) form of an alphabetic word, or `None` when it holds anything but letters.
fn alpha(w: &str) -> Option<String> {
    if !w.chars().all(|c| c.is_alphabetic() || tks_textnorm::is_mark(c)) {
        return None;
    }
    let k = loose_key(w, false);
    (!k.is_empty() && !k.contains(' ')).then_some(k)
}

/// One candidate: the stem of the closed form, and whether it was written hyphenated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compound {
    pub closed: String,
    pub hyphenated: bool,
    /// the closed form as written by the fold (the two folded words joined)
    pub word: String,
    /// the byte span of the two words in the text
    pub start: usize,
    pub end: usize,
    /// TF-2: an open pair whose second word is a verb particle ([`PARTICLES`])
    pub particle: bool,
}

/// Every compound candidate of a text, in text order (see the module documentation). No vocabulary: the caller keeps the ones
/// whose `closed` stem is a word of its corpus.
#[must_use]
pub fn compounds(text: &str) -> Vec<Compound> {
    let (ws, tail) = words(text);
    let gap_after = |i: usize| -> Gap { ws.get(i + 1).map_or(tail, |w| w.1) };
    let mut out = Vec::new();
    for i in 0..ws.len().saturating_sub(1) {
        let (a, gap_a, sa) = ws[i];
        let (b, gap_b, sb) = ws[i + 1];
        if gap_a == Gap::Hyphen || gap_after(i + 1) == Gap::Hyphen {
            continue;
        }
        let (Some(ka), Some(kb)) = (alpha(a), alpha(b)) else {
            continue;
        };
        let closed = match gap_b {
            Gap::Hyphen => Some(true),
            Gap::Space
                if ka.chars().count() >= 2
                    && kb.chars().count() >= 2
                    && !is_stopword(&ka)
                    && (!is_stopword(&kb) || is_particle(&kb))
                    && !b.starts_with(char::is_uppercase)
                    && (gap_a == Gap::Other || !a.starts_with(char::is_uppercase)) =>
            {
                Some(false)
            }
            _ => None,
        };
        if let Some(hyphenated) = closed {
            let word = format!("{ka}{kb}");
            out.push(Compound {
                closed: stem(&word),
                hyphenated,
                particle: !hyphenated && is_particle(&kb),
                word,
                start: sa,
                end: sb + b.len(),
            });
        }
    }
    out
}

/// The closed stems of [`compounds`]; TF-2: an open particle pair also adds its stem with [`PARTICLE_MARK`] (the corpus counts the
/// rows that write the pair open by it).
#[must_use]
pub fn compound_stems(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for c in compounds(text) {
        if c.particle {
            let mut m = c.closed.clone();
            m.push(PARTICLE_MARK);
            out.push(m);
        }
        out.push(c.closed);
    }
    out
}

/// TF-1, the query side: the compound candidates of `text` whose closed stem `live` keeps, as (closed stem, byte span, the closed
/// word), leftmost first, none overlapping, none inside a `"quoted phrase"`.
#[must_use]
pub fn live_spans(text: &str, live: &dyn Fn(&str) -> bool) -> Vec<(String, usize, usize, String)> {
    let mut spans = Vec::new();
    let mut at = 0usize;
    for c in compounds(text) {
        if c.start < at || !live(&c.closed) {
            continue;
        }
        if text[..c.start].matches('"').count() % 2 == 1 {
            continue;
        }
        at = c.end;
        spans.push((c.closed, c.start, c.end, c.word));
    }
    spans
}

/// TF-1: the stems of the words of `text` written as identifiers (a capital right after a small letter: `IteratorAge`,
/// `checkStatus`, `RegionalDNS`) and nowhere in `text` as a plain word. Such a word is a name; it does not make its stem a closed
/// compound of the corpus.
#[must_use]
pub fn camel_stems(text: &str) -> Vec<String> {
    let (ws, _) = words(text);
    let is_camel = |w: &str| {
        let cs: Vec<char> = w.chars().collect();
        cs.windows(2).any(|p| p[0].is_lowercase() && p[1].is_uppercase())
    };
    let key = |w: &str| -> Option<String> {
        let k = loose_key(w, false);
        (!k.is_empty() && !k.contains(' ')).then(|| stem(&k))
    };
    let plain: std::collections::HashSet<String> = ws
        .iter()
        .filter(|w| !is_camel(w.0))
        .filter_map(|w| key(w.0))
        .collect();
    let mut out: Vec<String> = ws
        .iter()
        .filter(|w| is_camel(w.0))
        .filter_map(|w| key(w.0))
        .filter(|k| !plain.contains(k))
        .collect();
    out.sort_dyn();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn closed(t: &str) -> Vec<(String, bool)> {
        compounds(t)
            .into_iter()
            .map(|c| (c.closed, c.hyphenated))
            .collect()
    }

    #[test]
    fn hyphenated_and_open_pairs_are_candidates() {
        assert_eq!(closed("a hard-coded id"), [("hardcod".to_string(), true)]);
        assert_eq!(closed("It is hard coded."), [("hardcod".to_string(), false)]);
        assert_eq!(closed("Please E-mail"), [("email".to_string(), true)]);
        assert_eq!(closed("the follow up"), [("followup".to_string(), false)]);
    }

    #[test]
    fn identifiers_are_names() {
        assert_eq!(
            camel_stems("the IteratorAge alarm and checkStatus"),
            ["checkstatus", "iteratorag"]
        );
        assert_eq!(
            camel_stems("the IteratorAge and the iteratorage word"),
            Vec::<String>::new()
        );
        assert_eq!(camel_stems("Hardcoded ids, HARDCODED ids"), Vec::<String>::new());
    }

    #[test]
    fn ranges_ids_dates_chains_and_line_breaks_are_not() {
        for t in [
            "pages 12-16",
            "RV-12345",
            "tk-20301221-03",
            "sl-20301222-01",
            "2030-01-02",
            "state-of-the-art",
            "hard\ncoded",
            "hard, coded",
            "a part",
            "the set",
            "don't stop",
            "the Pellow Gamma",
            "the Pellow test",
        ] {
            assert!(compounds(t).is_empty(), "{t}: {:?}", compounds(t));
        }
    }
}
