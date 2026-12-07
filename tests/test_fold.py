"""Fold tests: unit tests for the documented behaviors + property tests.

Property 1 (order independence): resolve_slot on shuffled inputs yields identical outcomes.
Property 2 (total order): sort_key is antisymmetric + transitive over random samples.
Property 3 (eligibility monotonicity): adding ineligible facts never changes the outcome.
"""
from __future__ import annotations

import random
import unittest

from tks.fold import (CONTESTED, Fact, ONLY_EVIDENCE, RESOLVED, resolve_slot,
                      resolve_slot_as_of, sort_key)
from tks.ontology import FORWARD_DECISION, STT_SUMMARY, DESIGN_DOC, OBSERVATION, \
    BACKGROUND_RESTATEMENT, HEDGED, CONDITIONAL


def f(fid, obj, vf, mode=FORWARD_DECISION, fid_rank=STT_SUMMARY, sup=None) -> Fact:
    return Fact(fact_id=fid, subject="s", predicate="p", qualifiers=(), object=obj,
                valid_from=vf, assertion_mode=mode, source_fidelity=fid_rank, supersedes=sup)


class TestFoldUnit(unittest.TestCase):
    def test_mode_gates_first(self):
        # Restatement is newer but must NEVER win — mode gates before any date compare.
        facts = [f("a", "redis", "2026-06-01", FORWARD_DECISION),
                 f("b", "redis-cluster", "2026-09-15", BACKGROUND_RESTATEMENT)]
        r = resolve_slot(facts)
        self.assertEqual(r.status, RESOLVED)
        self.assertEqual(r.winner.object, "redis")
        self.assertEqual(len(r.evidence), 1)

    def test_only_evidence(self):
        facts = [f("a", "graviton", "2026-09-01", HEDGED),
                 f("b", "graviton", "2026-09-02", CONDITIONAL)]
        r = resolve_slot(facts)
        self.assertEqual(r.status, ONLY_EVIDENCE)
        self.assertEqual(len(r.evidence), 2)

    def test_edge_beats_all(self):
        # Older summary + explicit edge loses to nothing; edge branch: newer wins.
        facts = [f("old", "redis", "2026-06-01", FORWARD_DECISION, DESIGN_DOC),
                 f("new", "redis-cluster", "2026-09-01", FORWARD_DECISION, STT_SUMMARY, sup="SLOT")]
        r = resolve_slot(facts)
        self.assertEqual(r.status, RESOLVED)
        self.assertEqual(r.winner.object, "redis-cluster")

    def test_fidelity_beats_recency_without_edge__contested(self):
        # Older design doc outranks newer summary; winner is NOT the temporal successor
        # and has no edge -> CONTESTED (never silently resolve via fidelity).
        facts = [f("doc", "X", "2026-06-01", OBSERVATION, DESIGN_DOC),
                 f("sum", "Y", "2026-09-01", OBSERVATION, STT_SUMMARY)]
        r = resolve_slot(facts)
        self.assertEqual(r.status, CONTESTED)
        self.assertEqual(len(r.sides), 2)

    def test_recency_resolves_same_fidelity(self):
        facts = [f("a", "X", "2026-06-01", OBSERVATION, STT_SUMMARY),
                 f("b", "Y", "2026-09-01", OBSERVATION, STT_SUMMARY)]
        r = resolve_slot(facts)
        self.assertEqual(r.status, RESOLVED)
        self.assertEqual(r.winner.object, "Y")

    def test_full_tie_differing_values__contested(self):
        # Tied on everything except fact_id; fact_id is display order only.
        facts = [f("zzz", "X", "2026-09-01", FORWARD_DECISION),
                 f("aaa", "Y", "2026-09-01", FORWARD_DECISION)]
        r = resolve_slot(facts)
        self.assertEqual(r.status, CONTESTED)

    def test_unknown_time_never_wins(self):
        facts = [f("a", "known", "2026-09-01", FORWARD_DECISION),
                 f("b", "unknown", "", FORWARD_DECISION)]
        r = resolve_slot(facts)
        self.assertEqual(r.winner.object, "known")

    def test_as_of_fold(self):
        facts = [f("a", "redis", "2026-06-01", FORWARD_DECISION),
                 f("b", "redis-cluster", "2026-09-01", FORWARD_DECISION, sup="SLOT")]
        self.assertEqual(resolve_slot_as_of(facts, "2026-07-01").winner.object, "redis")
        self.assertEqual(resolve_slot_as_of(facts, "2026-09-01").winner.object, "redis-cluster")


class TestFoldProperties(unittest.TestCase):
    MODES = [FORWARD_DECISION, OBSERVATION, BACKGROUND_RESTATEMENT, HEDGED, CONDITIONAL]
    FIDELITIES = ["DESIGN_DOC", "RAW_TRANSCRIPT", "STT_SUMMARY", "DERIVED"]

    def rand_fact(self, rng, i) -> Fact:
        return Fact(
            fact_id=f"f{i:03d}",
            subject="s", predicate="p", qualifiers=(),
            object=rng.choice(["X", "Y", "Z"]),
            valid_from=rng.choice(["2026-01-01", "2026-03-01", "2026-06-01", "2026-09-01", ""]),
            assertion_mode=rng.choice(self.MODES),
            source_fidelity=rng.choice(self.FIDELITIES),
            supersedes=rng.choice([None, None, None, "SLOT"]),
        )

    def test_prop_order_independence(self):
        for seed in range(20):
            rng = random.Random(seed)
            facts = [self.rand_fact(rng, i) for i in range(18)]
            base = resolve_slot(list(facts))
            for _ in range(5):
                shuffled = facts[:]
                rng.shuffle(shuffled)
                self.assertEqual(
                    (base.status, base.winner and base.winner.fact_id),
                    ((r := resolve_slot(shuffled)).status, r.winner and r.winner.fact_id),
                    msg=f"seed={seed}: outcome depends on input order",
                )
                self.assertEqual(
                    sorted(f.fact_id for f in base.shadowed),
                    sorted(f.fact_id for f in r.shadowed),
                )

    def test_prop_total_order(self):
        rng = random.Random(42)
        facts = [self.rand_fact(rng, i) for i in range(30)]
        keys = [sort_key(f) for f in facts]
        for a in range(len(keys)):
            for b in range(len(keys)):
                if a != b and keys[a] == keys[b]:
                    # equal keys only allowed when fact_id equal (fact_id is part of key)
                    self.assertEqual(facts[a].fact_id, facts[b].fact_id)
        # transitivity via sorted() consistency: sorting is total => no assertion error,
        # and max-by-key equals first element of reverse-sorted list
        for seed in range(10):
            r2 = random.Random(seed)
            fs = [self.rand_fact(r2, i) for i in range(12)]
            r2.shuffle(fs)
            s = sorted(fs, key=sort_key, reverse=True)
            self.assertEqual(s[0], max(fs, key=sort_key))

    def test_prop_eligibility_monotonicity(self):
        rng = random.Random(7)
        for _ in range(10):
            eligible = [self.rand_fact(rng, i) for i in range(6)]
            ineligible = [f(f"i{i}", "W", "2026-05-05", BACKGROUND_RESTATEMENT) for i in range(4)]
            base = resolve_slot(eligible)
            mixed = resolve_slot(eligible + ineligible)
            self.assertEqual((base.status, base.winner and base.winner.fact_id),
                             (mixed.status, mixed.winner and mixed.winner.fact_id))


if __name__ == "__main__":
    unittest.main()
