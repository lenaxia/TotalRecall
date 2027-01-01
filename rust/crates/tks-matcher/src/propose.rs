//! `score_entity`, `propose`, `best_suggestion` and `cluster_surfaces` of `tks/candidates.py` (the registry half of the matcher).
//! Matching never binds anything: it proposes, a human decides.

use crate::registry::{Index, Registry};
use std::collections::{BTreeMap, BTreeSet};
use tks_candidates::{
    FLOOR, Form, POSSIBLE, Weights, band, is_generic_token, is_stop, make_form, q, score_forms, token_weights,
};
use tks_core::CollectBTree;
use tks_core::SortDyn;

/// A scored candidate entity.
#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    pub entity_id: String,
    pub score: f64,
    pub band: &'static str,
    pub reasons: Vec<String>,
}

/// `type_guess` as the matcher reads it: `None` for absent, empty or `unknown`.
fn effective_guess(type_guess: Option<&str>) -> Option<&str> {
    type_guess.filter(|t| !t.is_empty() && t.to_lowercase() != "unknown")
}

/// Score one surface form against ONE known entity (the best of its name, id and aliases). `None` below the floor.
/// Returns `None` too when the entity is not in the index; use [`Index::position`] first to tell the two apart.
#[must_use]
pub fn score_entity(sf: &Form, eid: &str, idx: &Index, type_guess: Option<&str>) -> Option<Proposal> {
    let pos = idx.position(eid)?;
    let tg = effective_guess(type_guess);
    let s_person = tg.is_some_and(|t| t.to_lowercase() == "person");
    let etype = idx.entities[pos].type_id.as_str();
    let is_person = etype == "Person";
    let mut best: (f64, Vec<String>, Option<&str>) = (0.0, Vec::new(), None);
    for fm in &idx.forms[pos] {
        let (sc, rs) = score_forms(sf, fm, &idx.weights, s_person || is_person, is_person);
        if sc > best.0 {
            best = (sc, rs, Some(fm.raw.as_str()));
        }
    }
    let (mut sc, rs, via) = best;
    if sc < FLOOR {
        return None;
    }
    let mut rs: Vec<String> = rs
        .into_iter()
        .enumerate()
        .map(|(i, r)| match via {
            Some(v) if i == 0 && !v.is_empty() => format!("{r} [{v}]"),
            _ => r,
        })
        .collect();
    if let Some(tg) = tg {
        if etype.to_lowercase() == tg.to_lowercase() {
            rs.push(format!("type matches ({etype})"));
        } else {
            sc = q(sc * 0.85);
            rs.push(format!("type mismatch (guess {tg}, entity is {etype})"));
        }
    }
    Some(Proposal {
        entity_id: eid.to_string(),
        score: sc,
        band: band(sc),
        reasons: rs,
    })
}

/// All candidate entities for `surface` above the floor, best first (`[:top]` is applied by [`propose`]).
fn ranked(surface: &str, idx: &Index, type_guess: Option<&str>) -> Vec<Proposal> {
    let sf = make_form(surface);
    if sf.toks.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<Proposal> = idx
        .entities
        .iter()
        .filter_map(|e| score_entity(&sf, &e.entity_id, idx, type_guess))
        .collect();
    // several persons sharing a first name: the first-name signal is ambiguous
    let n_first = out
        .iter()
        .filter(|o| o.reasons.iter().any(|r| r.starts_with("first name of")))
        .count();
    if n_first > 1 {
        let penalty = 0.05 * f64::from(u32::try_from(n_first - 1).unwrap_or(u32::MAX));
        for o in out
            .iter_mut()
            .filter(|o| o.reasons.iter().any(|r| r.starts_with("first name of")))
        {
            o.score = POSSIBLE.max(q(o.score - penalty));
            o.band = band(o.score);
            o.reasons
                .push(format!("ambiguous: {n_first} people share this first name"));
        }
    }
    out.sort_by_dyn(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.entity_id.cmp(&b.entity_id))
    });
    out
}

/// Top `top` candidate entities for `surface`, best first (`candidates.propose` without a sources client).
#[must_use]
pub fn propose(surface: &str, reg: &Registry, type_guess: Option<&str>, top: usize) -> Vec<Proposal> {
    propose_in(surface, &Index::new(reg), type_guess, top)
}

/// [`propose`] against a prebuilt index.
#[must_use]
pub fn propose_in(surface: &str, idx: &Index, type_guess: Option<&str>, top: usize) -> Vec<Proposal> {
    let mut out = ranked(surface, idx, type_guess);
    out.truncate(top);
    out
}

/// The best proposal, if any.
#[must_use]
pub fn best_suggestion(surface: &str, idx: &Index, type_guess: Option<&str>) -> Option<Proposal> {
    propose_in(surface, idx, type_guess, 1).into_iter().next()
}

// ---------------------------------------------------------------------------------------------
// clustering unresolved surfaces against each other
// ---------------------------------------------------------------------------------------------

/// How a surface was seen: documents (a set of ids, or just a count) and a type guess.
#[derive(Debug, Clone, Default)]
pub struct Item {
    pub docs: Docs,
    pub type_guess: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Docs {
    Set(BTreeSet<String>),
    Count(i64),
}

impl Default for Docs {
    fn default() -> Self {
        Self::Count(0)
    }
}

impl Item {
    fn n_docs(&self) -> i64 {
        match &self.docs {
            Docs::Set(s) => i64::try_from(s.len()).unwrap_or(i64::MAX),
            Docs::Count(n) => *n,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub surface: String,
    pub docs: i64,
    pub score: f64,
}

#[derive(Debug, Clone)]
pub struct Cluster {
    pub head: String,
    pub members: Vec<Member>,
    pub doc_count: i64,
    pub docs: Vec<String>,
    pub type_guess: String,
    pub suggestion: Option<Proposal>,
}

fn initials(toks: &[String], skip_stop: bool) -> String {
    toks.iter()
        .filter(|t| !(skip_stop && is_stop(t)))
        .filter_map(|t| t.chars().next().filter(|c| tks_candidates::pychars::is_alpha(*c)))
        .collect()
}

/// Blocking keys: two surfaces can only cluster when they share one.
fn blocks(f: &Form) -> BTreeSet<String> {
    let mut keys: BTreeSet<String> = f
        .stoks
        .iter()
        .filter(|t| !is_stop(t) && !is_generic_token(t))
        .cloned()
        .collect();
    let take3 = |s: &str| s.chars().take(3).collect::<String>();
    if !f.compact.is_empty() {
        keys.insert(format!("c:{}", take3(&f.compact)));
    }
    if !f.phon.is_empty() {
        keys.insert(format!("p:{}", take3(&f.phon)));
    }
    keys.insert(format!("i:{}", initials(&f.toks, true)));
    keys.insert(format!("i:{}", initials(&f.toks, false)));
    if f.toks.len() == 1 {
        keys.insert(format!("i:{}", f.compact));
    }
    keys
}

/// A cluster under construction.
struct Acc {
    head: String,
    members: Vec<Member>,
    docs: BTreeSet<String>,
    /// sum of the document counts of members that carry a count instead of a set
    count: Option<i64>,
}

/// Group unresolved surfaces that are variants of the same NEW concept: a surface joins a cluster only when it reaches `threshold`
/// against the cluster head AND against every member already in it (complete linkage), so a chain A~B, B~C never merges A with C.
/// With a `registry`, the weights also account for its forms and each cluster carries the best known entity as `suggestion`.
#[must_use]
#[allow(clippy::too_many_lines)] // one pass, ported from the reference function of the same name
pub fn cluster_surfaces(
    items: &BTreeMap<String, Item>,
    registry: Option<&Registry>,
    threshold: f64,
) -> Vec<Cluster> {
    let idx = registry.map(Index::new);
    let forms: BTreeMap<&str, Form> = items.keys().map(|s| (s.as_str(), make_form(s))).collect_btree();
    let all: Vec<Form> = forms.values().cloned().collect();
    let mut common: Weights = token_weights(&all);
    if let Some(idx) = &idx {
        for (t, wt) in &idx.weights {
            let cur = common.get(t).copied().unwrap_or(1.0);
            common.insert(t.clone(), wt.min(cur));
        }
    }
    let mut order: Vec<&str> = items.keys().map(String::as_str).collect();
    order.sort_by_dyn(|a, b| {
        items[*b]
            .n_docs()
            .cmp(&items[*a].n_docs())
            .then_with(|| a.chars().count().cmp(&b.chars().count()))
            .then_with(|| a.cmp(b))
    });
    let guess = |s: &str| items[s].type_guess.clone().unwrap_or_default().to_lowercase();
    let pair = |x: &str, y: &str| -> f64 {
        let person = guess(x) == "person" && guess(y) == "person";
        score_forms(&forms[x], &forms[y], &common, person, person).0
    };
    let mut heads: Vec<Acc> = Vec::new();
    let mut by_block: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for s in order {
        let f = &forms[s];
        if f.toks.is_empty() {
            continue;
        }
        let keys = blocks(f);
        let cand_heads: BTreeSet<&String> = keys.iter().filter_map(|k| by_block.get(k)).flatten().collect();
        let mut best: Option<usize> = None;
        let mut best_sc = 0.0;
        for h in cand_heads {
            let sc = pair(s, h);
            if sc < threshold || sc <= best_sc {
                continue;
            }
            let Some(hi) = heads.iter().position(|x| x.head == *h) else {
                continue;
            };
            if heads[hi]
                .members
                .iter()
                .filter(|m| m.surface != *h)
                .all(|m| pair(s, &m.surface) >= threshold)
            {
                best = Some(hi);
                best_sc = sc;
            }
        }
        let hi = if let Some(hi) = best {
            hi
        } else {
            heads.push(Acc {
                head: s.to_string(),
                members: Vec::new(),
                docs: BTreeSet::new(),
                count: None,
            });
            for k in keys {
                by_block.entry(k).or_default().push(s.to_string());
            }
            best_sc = 1.0;
            heads.len() - 1
        };
        let item = &items[s];
        heads[hi].members.push(Member {
            surface: s.to_string(),
            docs: item.n_docs(),
            score: best_sc,
        });
        match &item.docs {
            Docs::Set(d) => heads[hi].docs.extend(d.iter().cloned()),
            Docs::Count(_) => *heads[hi].count.get_or_insert(0) += item.n_docs(),
        }
    }
    let mut out: Vec<Cluster> = heads
        .into_iter()
        .map(
            |Acc {
                 head,
                 members,
                 docs,
                 count,
             }| {
                let doc_count = if docs.is_empty() {
                    count.unwrap_or_else(|| members.iter().map(|m| m.docs).sum())
                } else {
                    i64::try_from(docs.len()).unwrap_or(i64::MAX)
                };
                let guesses: Vec<&String> = members
                    .iter()
                    .filter_map(|m| items[&m.surface].type_guess.as_ref())
                    .filter(|g| !g.is_empty() && g.as_str() != "unknown")
                    .collect();
                let type_guess =
                    tks_candidates::most_frequent(&guesses).unwrap_or_else(|| "unknown".to_string());
                let suggestion = idx
                    .as_ref()
                    .and_then(|i| best_suggestion(&head, i, Some(&type_guess)));
                Cluster {
                    head,
                    members,
                    doc_count,
                    docs: docs.into_iter().collect(),
                    type_guess,
                    suggestion,
                }
            },
        )
        .collect();
    out.sort_by_dyn(|a, b| b.doc_count.cmp(&a.doc_count).then_with(|| a.head.cmp(&b.head)));
    out
}
