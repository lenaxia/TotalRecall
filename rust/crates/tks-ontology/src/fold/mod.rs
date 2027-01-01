//! `tks-fold`: the one supersession function (port of `tks/fold.py`, design sections 6 and 7).
//!
//! * **Stage 0, eligibility.** Only `FORWARD_DECISION`, `OBSERVATION` and `RETRACTION` facts may win; restatements, hedges and
//!   conditionals corroborate. A fact without a `valid_from` (unknown time) never wins: no silent winner.
//! * **Stage 1, order**, descending: `(has_edge, edge_recency, fidelity, recency, fact_id)`. An explicit supersession edge dominates
//!   (on `status` only up to its own date: a later fact with another value leads, ES-1); `fact_id` only makes the order total, it never decides between differing values.
//! * **Stage 2, no silent pick.** `RESOLVED` only when the winner has an explicit edge or is the temporal successor of the runner-up;
//!   otherwise `CONTESTED` with every side.
//!
//! Pure, deterministic and order independent: all inputs are stored fields. Strings compare by code point (the reference compares
//! Python `str`), which equals the byte order of UTF-8.

use crate::{DERIVED, RETRACTION, fidelity_rank, is_eligible_mode, is_recency_first};
use std::collections::BTreeMap;
use tks_core::Fault;
use tks_core::SortDyn;

pub const RESOLVED: &str = "RESOLVED";
pub const CONTESTED: &str = "CONTESTED";
pub const ONLY_EVIDENCE: &str = "ONLY_EVIDENCE";
pub const DECOMPOSED: &str = "DECOMPOSED";
pub const NO_EVIDENCE: &str = "NO_EVIDENCE";

/// The resolution-relevant projection of a stored fact.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Fact {
    pub fact_id: String,
    pub subject: String,
    pub predicate: String,
    /// canonical `k=v` list
    pub qualifiers: Vec<String>,
    /// entity id or literal value
    pub object: String,
    /// ISO date, or empty for unknown
    pub valid_from: String,
    pub assertion_mode: String,
    pub source_fidelity: String,
    /// `SLOT` (same slot) or `SLOT:<target slot key>` (cross-slot); `None` or empty is no edge
    pub supersedes: Option<String>,
    /// the fact's own slot (empty = single-slot use)
    pub slot_key: String,
    /// claim key in a JUNK event: excluded from truth
    pub dismissed: bool,
    /// when the statement was made (the document / revision date); empty = not given (`resolve_slot_as_of`)
    pub observed_at: String,
}

/// `known_as_of(f, as_of)`: valid on `as_of` (`valid_from` axis, inclusive) and KNOWN on it: stated by a document dated on or before it
/// (`observed_at`; a fact without `observed_at` is judged on `valid_from` alone).
#[must_use]
pub fn known_as_of(f: &Fact, as_of: &str) -> bool {
    !f.valid_from.is_empty()
        && f.valid_from.as_str() <= as_of
        && (f.observed_at.is_empty() || f.observed_at.chars().take(10).collect::<String>().as_str() <= as_of)
}

impl Fact {
    fn recency(&self) -> &str {
        &self.valid_from
    }

    fn has_edge(&self) -> bool {
        self.supersedes.as_deref().is_some_and(|s| !s.is_empty())
    }
}

/// The answer of a fold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub status: &'static str,
    pub winner: Option<Fact>,
    /// eligible facts ranked below the winner
    pub shadowed: Vec<Fact>,
    /// `CONTESTED`: every side
    pub sides: Vec<Fact>,
    /// ineligible (corroborating only) facts
    pub evidence: Vec<Fact>,
    /// JUNK-dismissed claims (history only)
    pub dismissed: Vec<Fact>,
    /// `DECOMPOSED`: slot pointers
    pub decomposed_into: Vec<String>,
    /// ineligible evidence that differs from the winner: the answer is soft-contested, never clean
    pub conflicts: Vec<Fact>,
    /// set folds: members whose latest effective event is a retraction
    pub removed: Vec<Fact>,
}

impl Resolution {
    fn of(status: &'static str) -> Self {
        Self {
            status,
            winner: None,
            shadowed: Vec::new(),
            sides: Vec::new(),
            evidence: Vec::new(),
            dismissed: Vec::new(),
            decomposed_into: Vec::new(),
            conflicts: Vec::new(),
            removed: Vec::new(),
        }
    }
}

/// `(edge, edge_recency, recency, fidelity rank, fact_id)` for a recency-first predicate (ontology 4: `status`, `target_date`), else
/// `(edge, edge_recency, fidelity rank, recency, fact_id)`, compared lexicographically, larger is better. The tuple is flattened to
/// `(edge, edge_recency, recency_a, rank_a, rank_b, recency_b, fact_id)`: the unused pair of a predicate is `("", 0)` / `(0, "")`.
type SortKey<'a> = (u8, &'a str, &'a str, u8, u8, &'a str, &'a str);

/// An unknown source fidelity is a `missing_key` fault (the reference raises `KeyError`).
fn sort_key(f: &Fact) -> Result<SortKey<'_>, Fault> {
    let edge = u8::from(f.has_edge());
    let edge_recency = if edge == 1 { f.recency() } else { "" };
    let rank = fidelity_rank(&f.source_fidelity)
        .ok_or_else(|| Fault::missing_key(format!("source_fidelity {:?}", f.source_fidelity)))?;
    if is_recency_first(&f.predicate) {
        Ok((edge, edge_recency, f.recency(), rank, 0, "", &f.fact_id))
    } else {
        Ok((edge, edge_recency, "", 0, rank, f.recency(), &f.fact_id))
    }
}

/// Unknown time never wins: `valid_from == ""` means unknown.
fn eligible(f: &Fact) -> bool {
    is_eligible_mode(&f.assertion_mode) && !f.valid_from.is_empty()
}

/// Fold one slot. `close_edges` are `(target slot key, valid_from)` cross-slot supersession edges: facts of a closed slot stay as
/// history and truth moves to the decomposing slots.
pub fn resolve_slot(facts: &[Fact], close_edges: &[(String, String)]) -> Result<Resolution, Fault> {
    let dismissed_rows: Vec<Fact> = facts.iter().filter(|f| f.dismissed).cloned().collect();
    let facts: Vec<&Fact> = facts.iter().filter(|f| !f.dismissed).collect();
    let mut closed_at: BTreeMap<&str, &str> = BTreeMap::new();
    for (target, vf) in close_edges {
        match closed_at.get(target.as_str()) {
            Some(cur) if *cur <= vf.as_str() => {}
            _ => {
                closed_at.insert(target, vf);
            }
        }
    }
    let is_closed = |f: &Fact| {
        closed_at
            .get(f.slot_key.as_str())
            .is_some_and(|c| f.valid_from.as_str() < *c)
    };

    let live: Vec<&Fact> = facts.iter().copied().filter(|f| !is_closed(f)).collect();
    let dead: Vec<&Fact> = facts.iter().copied().filter(|f| is_closed(f)).collect();
    // A DERIVED fact (projected from a commitment record, never extracted) must not supersede or contest an extracted one: while
    // any non-derived fact is eligible in the slot, derived facts are corroboration only.
    let primary = live.iter().any(|f| eligible(f) && f.source_fidelity != DERIVED);
    let elig: Vec<&Fact> = live
        .iter()
        .copied()
        .filter(|f| eligible(f) && !(primary && f.source_fidelity == DERIVED))
        .collect();
    // membership by value, as the reference's `f not in eligible` (dataclass equality)
    let evidence: Vec<Fact> = live
        .iter()
        .copied()
        .filter(|f| !elig.contains(f))
        .chain(dead.iter().copied())
        .cloned()
        .collect();

    if live.is_empty() {
        if !closed_at.is_empty() && !dead.is_empty() {
            let mut targets: Vec<String> = close_edges.iter().map(|(t, _)| t.clone()).collect();
            targets.sort_dyn();
            targets.dedup();
            let mut r = Resolution::of(DECOMPOSED);
            r.decomposed_into = targets;
            r.dismissed = dismissed_rows;
            return Ok(r);
        }
        return Ok(only_evidence(&facts, dismissed_rows, evidence));
    }
    if elig.is_empty() {
        return Ok(only_evidence(&facts, dismissed_rows, evidence));
    }

    // sorted(eligible, key=sort_key, reverse=True): stable, so equal keys keep their input order
    let mut keyed: Vec<(SortKey<'_>, &Fact)> = Vec::with_capacity(elig.len());
    for f in &elig {
        keyed.push((sort_key(f)?, f));
    }
    keyed.sort_by_dyn(|a, b| b.0.cmp(&a.0));
    // ES-1: on `status`, the one predicate that states what a thing is now, an edge supersedes what was said up to its own date,
    // not what is observed after it. When a strictly later eligible fact states a different value, the later facts (none has an
    // edge, or it would rank first) take the lead in their own order; the edge fact stays as history. A later fact that only
    // repeats the edge's value leaves the edge current. A plan value (`target_date`) keeps its edge over a later plain mention.
    let e = keyed[0].1;
    if e.has_edge() && e.predicate == "status" {
        let later = |f: &Fact| f.recency() > e.recency();
        if keyed.iter().any(|(_, f)| later(f) && f.object != e.object) {
            let (mut first, rest): (Vec<_>, Vec<_>) = keyed.into_iter().partition(|(_, f)| later(f));
            first.extend(rest);
            keyed = first;
        }
    }
    let ranked: Vec<&Fact> = keyed.iter().map(|(_, f)| *f).collect();
    let top = ranked[0];

    if let Some(runner) = ranked.get(1)
        && top.object != runner.object
    {
        let (kt, kr) = (&keyed[0].0, &keyed[1].0);
        let tied_except_id =
            kt.0 == kr.0 && kt.1 == kr.1 && kt.2 == kr.2 && kt.3 == kr.3 && kt.4 == kr.4 && kt.5 == kr.5;
        let temporal_successor = top.recency() > runner.recency();
        let earned = top.has_edge() || temporal_successor;
        if tied_except_id || !earned {
            let mut r = Resolution::of(CONTESTED);
            r.sides = ranked.into_iter().cloned().collect();
            r.evidence = evidence;
            return Ok(r);
        }
    }

    // Invariant 7 (second half): ineligible evidence that DIFFERS from the winner degrades the answer.
    let conflicts: Vec<Fact> = evidence
        .iter()
        .filter(|e| {
            e.object != top.object
                && e.assertion_mode != RETRACTION
                && !(primary && e.source_fidelity == DERIVED)
        })
        .cloned()
        .collect();
    let mut r = Resolution::of(RESOLVED);
    r.winner = Some(top.clone());
    r.shadowed = ranked[1..].iter().map(|f| (*f).clone()).collect();
    r.evidence = evidence;
    r.dismissed = dismissed_rows;
    r.conflicts = conflicts;
    Ok(r)
}

fn only_evidence(facts: &[&Fact], dismissed: Vec<Fact>, evidence: Vec<Fact>) -> Resolution {
    if !dismissed.is_empty() && facts.is_empty() {
        // every claim in the slot was JUNK-dismissed: rejected claims are not evidence
        let mut r = Resolution::of(NO_EVIDENCE);
        r.dismissed = dismissed;
        return r;
    }
    let mut r = Resolution::of(ONLY_EVIDENCE);
    r.evidence = evidence;
    r.dismissed = dismissed;
    r
}

/// The identity of one member of a set slot: `(subject, qualifiers, object)`.
type PairKey<'a> = (&'a str, &'a [String], &'a str);

fn pair_key(f: &Fact) -> PairKey<'_> {
    (&f.subject, &f.qualifiers, &f.object)
}

/// Set-cardinality fold (ontology `multi`: `member_of`, `uses`, `owns`), decided PER MEMBER (`pair_key`). Every member's latest
/// effective event, ordered by `(valid_from, fact_id)`, decides: an add puts the member in the set, a `RETRACTION` takes it out, a
/// later add brings it back. Hedged / conditional / restatement facts and facts with an unknown time are evidence only. A
/// DERIVED add decides a member only while no extracted event exists for it; a derived retraction removes like any other.
/// `supersedes` is not read. `winner` = the newest live member's fact, `shadowed` = the other live members (oldest first),
/// `removed` = the retractions that took a member out (same order), `evidence` = every fact that is not an effective event.
#[must_use]
pub fn resolve_set_slot(facts: &[Fact]) -> Resolution {
    let dismissed_rows: Vec<Fact> = facts.iter().filter(|f| f.dismissed).cloned().collect();
    let facts: Vec<&Fact> = facts.iter().filter(|f| !f.dismissed).collect();
    let is_event = |f: &Fact| {
        !f.valid_from.is_empty() && (is_eligible_mode(&f.assertion_mode) || f.assertion_mode == RETRACTION)
    };
    let mut events: Vec<&Fact> = facts.iter().copied().filter(|f| is_event(f)).collect();
    let primary: std::collections::BTreeSet<PairKey<'_>> = events
        .iter()
        .filter(|f| f.source_fidelity != DERIVED)
        .map(|f| pair_key(f))
        .collect();
    events.retain(|f| {
        !(f.source_fidelity == DERIVED && f.assertion_mode != RETRACTION && primary.contains(&pair_key(f)))
    });
    let mut sorted_events = events.clone();
    sorted_events.sort_by_dyn(|a, b| (&a.valid_from, &a.fact_id).cmp(&(&b.valid_from, &b.fact_id)));
    let mut latest: BTreeMap<PairKey<'_>, &Fact> = BTreeMap::new();
    for f in &sorted_events {
        latest.insert(pair_key(f), f);
    }
    let mut ordered: Vec<&Fact> = latest.values().copied().collect();
    ordered.sort_by_dyn(|a, b| (&a.valid_from, &a.fact_id).cmp(&(&b.valid_from, &b.fact_id)));
    let live: Vec<&Fact> = ordered
        .iter()
        .copied()
        .filter(|f| f.assertion_mode != RETRACTION)
        .collect();
    let removed: Vec<&Fact> = ordered
        .iter()
        .copied()
        .filter(|f| f.assertion_mode == RETRACTION)
        .collect();
    let ev_ids: std::collections::BTreeSet<&str> = events.iter().map(|f| f.fact_id.as_str()).collect();
    let mut r = Resolution::of(RESOLVED);
    r.winner = live.last().map(|f| (*f).clone());
    r.shadowed = live
        .iter()
        .take(live.len().saturating_sub(1))
        .map(|f| (*f).clone())
        .collect();
    r.evidence = facts
        .iter()
        .copied()
        .filter(|f| !ev_ids.contains(f.fact_id.as_str()))
        .cloned()
        .collect();
    r.dismissed = dismissed_rows;
    r.removed = removed.into_iter().cloned().collect();
    r
}

/// Historical fold: what was believed as of `as_of` on the `valid_from` axis (inclusive). A decomposition edge closes a slot only if
/// the edge itself is not later than `as_of`.
pub fn resolve_slot_as_of(
    facts: &[Fact],
    as_of: &str,
    close_edges: &[(String, String)],
) -> Result<Resolution, Fault> {
    let edges: Vec<(String, String)> = close_edges
        .iter()
        .filter(|(_, vf)| vf.as_str() <= as_of)
        .cloned()
        .collect();
    let kept: Vec<Fact> = facts.iter().filter(|f| known_as_of(f, as_of)).cloned().collect();
    resolve_slot(&kept, &edges)
}

#[cfg(test)]
mod tests;
