"""The one supersession function (§6, amended per review).

STAGE 0 — eligibility: only ELIGIBLE_MODES may win; restatements/hedges/conditionals
          corroborate only. UNKNOWN time_resolution never wins (no silent winner).
STAGE 1 — lexicographic order, descending:
            (has_edge, edge_recency, fidelity, recency, fact_id)
          has_edge dominates; with an edge, newer wins; without, fidelity, then recency.
          fact_id is DISPLAY ORDER ONLY (it never decides between differing values).
STAGE 2 — never silently pick between differing values unless the winner *earned* it:
            RESOLVED  iff  winner has an explicit edge
                      or   winner is the temporal successor (winner.valid_from > runner.valid_from)
            CONTESTED otherwise (older-higher-fidelity beating newer-lower-fidelity, or full tie).

All inputs are plain stored fields — pure, deterministic, order-independent.
"""
from __future__ import annotations

from dataclasses import dataclass, field
from typing import Optional

from .ontology import ELIGIBLE_MODES, FIDELITY_RANK, RETRACTION

RESOLVED = "RESOLVED"
CONTESTED = "CONTESTED"
ONLY_EVIDENCE = "ONLY_EVIDENCE"
DECOMPOSED = "DECOMPOSED"
NO_EVIDENCE = "NO_EVIDENCE"


@dataclass(frozen=True)
class Fact:
    """Resolution-relevant projection of a stored fact."""
    fact_id: str
    subject: str
    predicate: str
    qualifiers: tuple[str, ...]          # canonical k=v list
    object: str                          # entity id or literal value
    valid_from: str                      # ISO date or "" (unknown)
    assertion_mode: str
    source_fidelity: str
    supersedes: Optional[str] = None     # "SLOT" (same slot) or "SLOT:<target_slot_key>" (cross-slot)
    slot_key: str = ""                   # this fact's own slot (empty = single-slot use)
    dismissed: bool = False              # claim_key in JUNK events — excluded from truth

    @property
    def recency(self) -> str:
        return self.valid_from or ""


@dataclass
class Resolution:
    status: str                          # RESOLVED | CONTESTED | ONLY_EVIDENCE | DECOMPOSED
    winner: Optional[Fact] = None
    shadowed: list[Fact] = field(default_factory=list)   # eligible, ranked below winner
    sides: list[Fact] = field(default_factory=list)      # CONTESTED: both/all sides
    evidence: list[Fact] = field(default_factory=list)   # ineligible (corroborating-only) facts
    dismissed: list[Fact] = field(default_factory=list)  # JUNK-dismissed claims (history only)
    decomposed_into: list[str] = field(default_factory=list)  # slot pointers (DECOMPOSED)
    conflicts: list[Fact] = field(default_factory=list)  # ineligible evidence DIFFERING from winner
                                         # -> answer is RESOLVED* (soft-contested), never clean


def sort_key(f: Fact) -> tuple:
    """Descending lexicographic order. Property-tested to be a strict total order."""
    edge = 1 if f.supersedes else 0
    edge_recency = f.recency if edge else ""        # "" sorts lowest -> non-edges never compare here
    return (edge, edge_recency, FIDELITY_RANK[f.source_fidelity], f.recency, f.fact_id)


def _eligible(f: Fact) -> bool:
    # UNKNOWN time never wins ("never a silent winner"): valid_from == "" means unknown.
    return f.assertion_mode in ELIGIBLE_MODES and f.valid_from != ""


def resolve_slot(facts: list[Fact], close_edges: list[tuple[str, str]] | None = None) -> Resolution:
    """close_edges: [(target_slot_key, valid_from)] — cross-slot supersession edges.
    Facts in a closed slot stay as history; truth moves to the decomposing slots."""
    dismissed_rows = [f for f in facts if f.dismissed]
    facts = [f for f in facts if not f.dismissed]
    closed_at: dict[str, str] = {}
    for target, vf in (close_edges or []):
        if target not in closed_at or vf < closed_at[target]:
            closed_at[target] = vf

    def closed(f: Fact) -> bool:
        c = closed_at.get(f.slot_key)
        return c is not None and f.valid_from < c

    live = [f for f in facts if not closed(f)]
    dead = [f for f in facts if closed(f)]
    eligible = [f for f in live if _eligible(f)]
    evidence = [f for f in live if not _eligible(f)] + dead

    if not live:
        if closed_at and dead:
            return Resolution(status=DECOMPOSED,
                              decomposed_into=sorted({t for t, _ in (close_edges or [])
                                                      if closed_at.get(t) is not None}),
                              dismissed=dismissed_rows)
        if dismissed_rows and not facts:
            # every claim in the slot was JUNK-dismissed: rejected claims are not evidence
            return Resolution(status=NO_EVIDENCE, dismissed=dismissed_rows)
        return Resolution(status=ONLY_EVIDENCE, evidence=evidence,
                          dismissed=dismissed_rows)
    if not eligible:
        if dismissed_rows and not facts:
            # every claim in the slot was JUNK-dismissed: rejected claims are not evidence
            return Resolution(status=NO_EVIDENCE, dismissed=dismissed_rows)
        return Resolution(status=ONLY_EVIDENCE, evidence=evidence,
                          dismissed=dismissed_rows)

    ranked = sorted(eligible, key=sort_key, reverse=True)
    top = ranked[0]
    runner = ranked[1] if len(ranked) > 1 else None

    if runner is not None and top.object != runner.object:
        tied_except_id = sort_key(top)[:-1] == sort_key(runner)[:-1]
        temporal_successor = top.recency > runner.recency
        earned = bool(top.supersedes) or temporal_successor
        if tied_except_id or not earned:
            return Resolution(status=CONTESTED, sides=ranked, evidence=evidence)

    # Invariant 7 (second half): ineligible evidence that DIFFERS from the winner
    # degrades the answer — visible conflict flag, never a clean serve of possibly-stale truth.
    conflicts = [e for e in evidence
                 if e.object != top.object and e.assertion_mode != RETRACTION]
    return Resolution(status=RESOLVED, winner=top, shadowed=ranked[1:], evidence=evidence,
                      dismissed=dismissed_rows, conflicts=conflicts)


def resolve_set_slot(facts: list[Fact]) -> Resolution:
    """Multi-cardinality fold: live set = eligible adds - effective retractions.
    Retractions are RETRACTION-mode facts; hedged/conditional retractions remove nothing."""
    dismissed_rows = [f for f in facts if f.dismissed]
    facts = [f for f in facts if not f.dismissed]
    # effective events: eligible adds + winnable retractions (hedged/conditional removals gate out)
    events = [f for f in facts if f.valid_from and
              (f.assertion_mode in ELIGIBLE_MODES or f.assertion_mode == RETRACTION)]
    latest: dict[str, Fact] = {}
    for f in sorted(events, key=lambda x: (x.valid_from, x.fact_id)):
        latest[f.subject] = f                      # the MEMBER is the subject
    live_objs = [latest[s] for s in sorted(latest) if latest[s].assertion_mode != RETRACTION]
    live_objs.sort(key=lambda x: (x.valid_from, x.fact_id))
    return Resolution(status=RESOLVED, winner=live_objs[-1] if live_objs else None,
                      shadowed=live_objs[:-1],
                      evidence=[f for f in facts if f not in events],
                      dismissed=dismissed_rows)


def resolve_slot_as_of(facts: list[Fact], as_of: str, close_edges=None) -> Resolution:
    """Historical fold: what was believed as of `as_of` (valid_from axis, inclusive).
    Decomposition edges close slots only if the edge itself predates as_of."""
    ce = [(t, vf) for t, vf in (close_edges or []) if vf <= as_of]
    return resolve_slot([f for f in facts if f.valid_from and f.valid_from <= as_of],
                        close_edges=ce)
