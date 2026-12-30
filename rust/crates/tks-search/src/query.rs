//! The query grammar and the registry expansion (`tks/search.py` module docstring 2 and 3).

use crate::tokens::{stem, stems, tokenize};
use std::collections::{BTreeSet, HashMap, HashSet};
use tks_candidates::make_form;
use tks_textnorm::is_py_space;

/// One alternative of a unit: a tuple of stems. A phrase needs its stems consecutive in one field; an `all_of` alternative (a
/// merged run of bare words that names an entity) needs every stem somewhere in the row.
///
/// Equality of two alternatives is the equality of their stems (the reference's `AllOf` is a `tuple` subclass).
#[derive(Debug, Clone)]
pub struct Alt {
    pub stems: Vec<String>,
    pub all_of: bool,
}

impl Alt {
    #[must_use]
    pub fn phrase(stems: Vec<String>) -> Self {
        Self { stems, all_of: false }
    }
}

impl PartialEq for Alt {
    fn eq(&self, other: &Self) -> bool {
        self.stems == other.stems
    }
}

/// One query unit: a word or a phrase. `alts[0]` is the literal, the others come from the registry. `plain` marks a bare
/// (unquoted) word, the only kind that may merge with its neighbours.
#[derive(Debug, Clone)]
pub struct Unit {
    pub raw: String,
    pub alts: Vec<Alt>,
    pub plain: bool,
}

impl Unit {
    fn new(raw: String, literal: Vec<String>, plain: bool) -> Self {
        Self {
            raw,
            alts: vec![Alt::phrase(literal)],
            plain,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Parsed {
    pub units: Vec<Unit>,
    pub excluded: Vec<Vec<String>>,
}

/// `[(negated, is_phrase, text)]`: quotes group words, `-` at the start of a chunk negates it.
fn split_query(text: &str) -> Vec<(bool, bool, String)> {
    let cs: Vec<char> = text.chars().collect();
    let n = cs.len();
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        let mut c = cs[i];
        if is_py_space(c) {
            i += 1;
            continue;
        }
        let mut neg = false;
        if c == '-' && i + 1 < n && !is_py_space(cs[i + 1]) {
            neg = true;
            i += 1;
            c = cs[i];
        }
        if c == '"' {
            let j = (i + 1..n).find(|&k| cs[k] == '"').unwrap_or(n);
            out.push((neg, true, cs[(i + 1).min(n)..j].iter().collect()));
            i = j + 1;
            continue;
        }
        let mut j = i;
        while j < n && !is_py_space(cs[j]) {
            j += 1;
        }
        out.push((neg, false, cs[i..j].iter().collect()));
        i = j;
    }
    out
}

/// [`parse_query`] with the compound fold of TF-1: a compound the query writes open or hyphenated whose closed form is a term of the
/// corpus (`live`) is one unit, whose literal is its closed form and whose second alternative is its words as a phrase (`rolled
/// back` still meets `roll back`; a phrase of fewer than two stems, `follow up` without its stop word, is not added). An exclusion
/// of the compound excludes its closed form. A compound inside a `"quoted phrase"` is not folded.
#[must_use]
pub fn parse_query_folded(text: &str, live: &dyn Fn(&str) -> bool) -> Parsed {
    let spans = crate::compound::live_spans(text, live);
    if spans.is_empty() {
        return parse_query(text);
    }
    let mut folded = String::with_capacity(text.len());
    let mut at = 0usize;
    for (_, start, end, word) in &spans {
        folded.push_str(&text[at..*start]);
        folded.push_str(word);
        at = *end;
    }
    folded.push_str(&text[at..]);
    let mut parsed = parse_query(&folded);
    for u in &mut parsed.units {
        if u.alts.len() != 1 || u.alts[0].stems.len() != 1 {
            continue;
        }
        if let Some((_, start, end, _)) = spans.iter().find(|(c, ..)| *c == u.alts[0].stems[0]) {
            let ps = stems(&text[*start..*end]);
            if ps.len() >= 2 {
                u.alts.push(Alt::phrase(ps));
            }
        }
    }
    parsed
}

/// The query grammar: words, `"phrases"`, `-exclusions`; a hyphen inside a word splits it into bare words.
#[must_use]
pub fn parse_query(text: &str) -> Parsed {
    let mut units: Vec<Unit> = Vec::new();
    let mut excluded: Vec<Vec<String>> = Vec::new();
    let mut seen: HashSet<Vec<String>> = HashSet::new();
    for (neg, is_phrase, chunk) in split_query(text) {
        let raw_toks = tokenize(&chunk);
        let toks: Vec<String> = raw_toks.iter().map(|t| stem(t)).collect();
        if toks.is_empty() {
            continue;
        }
        if neg {
            if !excluded.contains(&toks) {
                excluded.push(toks);
            }
            continue;
        }
        let parts: Vec<(Vec<String>, String)> = if !is_phrase && toks.len() > 1 {
            raw_toks.iter().map(|t| (vec![stem(t)], t.clone())).collect()
        } else {
            vec![(toks, chunk)]
        };
        for (p, raw) in parts {
            if !seen.insert(p.clone()) {
                continue;
            }
            units.push(Unit::new(raw, p, !is_phrase));
        }
    }
    Parsed { units, excluded }
}

/// The longest run of bare words that may merge into one entity name.
pub const MAX_RUN: usize = 6;

/// What query expansion needs from a registry.
pub trait Registry {
    /// Ids of the entities that have a form equal to `text` (after normalisation, by key or by compact key).
    fn exact_entities(&self, text: &str) -> BTreeSet<String>;
    /// Every raw form (id, name, aliases) of an entity, in registry order; empty for an unknown id.
    fn forms(&self, entity_id: &str) -> Vec<String>;
}

/// A registry given as plain records (the conformance adapter and the tests).
#[derive(Debug, Clone, Default)]
pub struct RegistryView {
    forms: HashMap<String, Vec<String>>,
    by_key: HashMap<String, BTreeSet<String>>,
    by_compact: HashMap<String, BTreeSet<String>>,
}

impl RegistryView {
    /// `entities`: `(entity_id, name, aliases)`.
    #[must_use]
    pub fn new(entities: &[(String, String, Vec<String>)]) -> Self {
        let mut v = Self::default();
        for (eid, name, aliases) in entities {
            let mut forms = vec![eid.clone(), name.clone()];
            forms.extend(aliases.iter().cloned());
            for raw in &forms {
                let f = make_form(raw);
                if !f.key.is_empty() {
                    v.by_key.entry(f.key).or_default().insert(eid.clone());
                }
                if !f.compact.is_empty() {
                    v.by_compact.entry(f.compact).or_default().insert(eid.clone());
                }
            }
            v.forms.insert(eid.clone(), forms);
        }
        v
    }
}

impl Registry for RegistryView {
    fn exact_entities(&self, text: &str) -> BTreeSet<String> {
        let f = make_form(text);
        let mut out = BTreeSet::new();
        for (table, k) in [(&self.by_key, &f.key), (&self.by_compact, &f.compact)] {
            if let Some(s) = table.get(k) {
                out.extend(s.iter().cloned());
            }
        }
        out
    }

    fn forms(&self, entity_id: &str) -> Vec<String> {
        self.forms.get(entity_id).cloned().unwrap_or_default()
    }
}

/// Registry alternatives of every unit (the literal stays first). Consecutive bare words whose joined text names an entity
/// (longest run first, leftmost first, 2..=[`MAX_RUN`] words) become ONE unit whose literal is "all these words, any order".
pub fn expand_units(parsed: &mut Parsed, reg: &dyn Registry) {
    let src = std::mem::take(&mut parsed.units);
    let mut units: Vec<Unit> = Vec::with_capacity(src.len());
    let mut i = 0;
    while i < src.len() {
        let mut merged = false;
        if src[i].plain {
            let mut j = i;
            while j < src.len() && src[j].plain && j - i < MAX_RUN {
                j += 1;
            }
            for n in (2..=j - i).rev() {
                let raw = src[i..i + n]
                    .iter()
                    .map(|u| u.raw.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                if !reg.exact_entities(&raw).is_empty() {
                    let lit: Vec<String> = src[i..i + n]
                        .iter()
                        .flat_map(|u| u.alts[0].stems.iter().cloned())
                        .collect();
                    units.push(Unit {
                        raw,
                        alts: vec![Alt {
                            stems: lit,
                            all_of: true,
                        }],
                        plain: false,
                    });
                    i += n;
                    merged = true;
                    break;
                }
            }
        }
        if !merged {
            units.push(src[i].clone());
            i += 1;
        }
    }
    parsed.units = units;
    for u in &mut parsed.units {
        let mut raw_forms: BTreeSet<String> = BTreeSet::new();
        for eid in reg.exact_entities(&u.raw) {
            raw_forms.extend(reg.forms(&eid));
        }
        for raw in raw_forms {
            let alt = Alt::phrase(stems(&raw));
            if !alt.stems.is_empty() && !u.alts.contains(&alt) {
                u.alts.push(alt);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(p: &Parsed) -> Vec<(&str, Vec<Vec<&str>>)> {
        p.units
            .iter()
            .map(|u| {
                (
                    u.raw.as_str(),
                    u.alts
                        .iter()
                        .map(|a| a.stems.iter().map(String::as_str).collect())
                        .collect(),
                )
            })
            .collect()
    }

    #[test]
    fn words_phrases_and_exclusions() {
        let p = parse_query("sync-engine \"kick off\" -draft -\"old plan\" the");
        assert_eq!(
            texts(&p),
            [
                ("sync", vec![vec!["sync"]]),
                ("engine", vec![vec!["engin"]]),
                ("kick off", vec![vec!["kick", "off"]])
            ]
        );
        assert_eq!(p.excluded, [vec!["draft"], vec!["old", "plan"]]);
        assert!(p.units[0].plain && !p.units[2].plain);
    }

    #[test]
    fn unterminated_quote_runs_to_the_end_and_duplicates_collapse() {
        let p = parse_query("\"kick off sync sync");
        assert_eq!(p.units.len(), 1);
        assert_eq!(p.units[0].alts[0].stems, ["kick", "off", "sync", "sync"]);
        let p = parse_query("sync Sync SYNC");
        assert_eq!(p.units.len(), 1);
    }

    fn registry() -> RegistryView {
        RegistryView::new(&[(
            "ent_sync".to_string(),
            "Sync Engine".to_string(),
            vec!["SyncEng".to_string(), "Sink Enjin".to_string()],
        )])
    }

    #[test]
    fn bare_words_that_name_an_entity_merge_and_expand() {
        let mut p = parse_query("sync engine");
        expand_units(&mut p, &registry());
        assert_eq!(p.units.len(), 1);
        assert!(p.units[0].alts[0].all_of);
        assert_eq!(
            p.units[0].alts.len(),
            4,
            "the phrase form `sync engin` differs from the AllOf literal only by kind, so it is NOT added"
        );
    }

    #[test]
    fn a_quoted_phrase_does_not_merge_but_expands() {
        let mut p = parse_query("\"sync engine\"");
        expand_units(&mut p, &registry());
        let alts: Vec<Vec<&str>> = p.units[0]
            .alts
            .iter()
            .map(|a| a.stems.iter().map(String::as_str).collect())
            .collect();
        assert_eq!(
            alts,
            [
                vec!["sync", "engin"],
                vec!["sink", "enjin"],
                vec!["synceng"],
                vec!["ent", "sync"]
            ]
        );
    }
}
