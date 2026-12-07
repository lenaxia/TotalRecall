"""Tests for phase-2 semantics: set fold, cross-slot decomposition, JUNK dismissal."""
from __future__ import annotations

import os
import tempfile
import unittest

from tks.fold import (CONTESTED, DECOMPOSED, Fact, RESOLVED, resolve_set_slot, resolve_slot)
from tks.store import Store, fact_ids


def f(fid, subject, object_v, vf, mode="OBSERVATION", supersedes=None, slot="", dismissed=False):
    return Fact(fact_id=fid, subject=subject, predicate="owns", qualifiers=(),
                object=object_v, valid_from=vf, assertion_mode=mode,
                source_fidelity="STT_SUMMARY", supersedes=supersedes,
                slot_key=slot, dismissed=dismissed)


class TestSetFold(unittest.TestCase):
    def test_add_minus_retraction(self):
        adds = [f("1", "alex", "courier", "2026-07-01"), f("2", "mei", "courier", "2026-07-01")]
        retraction = [f("3", "mei", "courier", "2026-07-15", mode="RETRACTION")]
        res = resolve_set_slot(adds + retraction)
        members = {x.subject for x in res.shadowed + ([res.winner] if res.winner else [])}
        self.assertEqual(members, {"alex"})

    def test_hedged_retraction_removes_nothing(self):
        adds = [f("1", "alex", "courier", "2026-07-01"), f("2", "mei", "courier", "2026-07-01")]
        hedged = [f("3", "alex", "courier", "2026-07-15", mode="HEDGED")]
        res = resolve_set_slot(adds + hedged)
        members = {x.subject for x in res.shadowed + ([res.winner] if res.winner else [])}
        self.assertEqual(members, {"alex", "mei"})  # HEDGED is not RETRACTION; even if it were, mode-gated

    def test_rejoin_after_retraction(self):
        adds = [f("1", "mei", "courier", "2026-07-01"), f("3", "mei", "courier", "2026-08-01")]
        retraction = [f("2", "mei", "courier", "2026-07-15", mode="RETRACTION")]
        res = resolve_set_slot(adds + retraction)
        members = {x.subject for x in res.shadowed + ([res.winner] if res.winner else [])}
        self.assertEqual(members, {"mei"})  # re-add supersedes the removal


class TestDecomposition(unittest.TestCase):
    def test_cross_slot_edge_closes_unqualified_slot(self):
        unqualified = [f("1", "tom", "billing-svc", "2026-07-01", slot="tom|owns|")]
        close = [("tom|owns|", "2026-08-01")]
        res = resolve_slot(unqualified, close_edges=close)
        self.assertEqual(res.status, DECOMPOSED)
        self.assertEqual(res.decomposed_into, ["tom|owns|"])

    def test_asof_before_close_still_resolves(self):
        unqualified = [f("1", "tom", "billing-svc", "2026-07-01", slot="tom|owns|")]
        close = [("tom|owns|", "2026-08-01")]
        from tks.fold import resolve_slot_as_of
        res = resolve_slot_as_of(unqualified, "2026-07-20", close_edges=close)
        self.assertEqual(res.status, RESOLVED)
        self.assertEqual(res.winner.subject, "tom")

    def test_post_close_update_in_decomposed_slot_stays_live(self):
        # a NEW fact in the old slot after decomposition is not closed
        old = f("1", "tom", "billing-svc", "2026-07-01", slot="tom|owns|")
        new = f("2", "tom", "billing-svc", "2026-09-01", slot="tom|owns|")
        res = resolve_slot([old, new], close_edges=[("tom|owns|", "2026-08-01")])
        self.assertEqual(res.status, RESOLVED)
        self.assertEqual(res.winner.fact_id, "2")
        self.assertIn(old, res.evidence)


class TestDismissal(unittest.TestCase):
    def test_dismissed_claim_excluded_and_shown(self):
        keep = f("1", "tom", "billing-svc", "2026-07-01")
        junk = f("2", "bob", "billing-svc", "2026-07-02", dismissed=True)
        res = resolve_slot([keep, junk])
        self.assertEqual(res.status, RESOLVED)
        self.assertEqual(res.winner.subject, "tom")
        self.assertEqual(res.dismissed, [junk])


class TestStoreEvents(unittest.TestCase):
    def test_junk_event_flags_claims(self):
        s = Store(os.path.join(tempfile.mkdtemp(), "t.db"))
        s.add_entity("tom", "Person", "Tom", ["Tom"])
        s.add_entity("svc", "Service", "Svc", [])
        fact = {"subject": "tom", "predicate": "owns", "qualifiers": {}, "object": "svc",
                "object_entity_id": None, "valid_from": "2026-07-01", "valid_to": None,
                "observed_at": "2026-07-01", "ingested_at": "2026-07-01T00:00:00Z",
                "assertion_mode": "OBSERVATION", "time_resolution": "DEFAULTED_TO_OBSERVED",
                "source_fidelity": "STT_SUMMARY", "source_doc": "d1", "source_spans": [],
                "extractor_ver": "poc-2", "supersedes": None}
        self.assertTrue(s.ingest_fact(fact))
        self.assertFalse(s.ingest_fact(fact))  # idempotent
        ck = fact_ids(fact["subject"], fact["predicate"], {}, fact["object"],
                      fact["observed_at"], fact["source_doc"], fact["assertion_mode"],
                      fact["valid_from"])[1]
        s.add_junk_event("e1", ck, "wrong extraction", "2026-07-02")
        rows = s.load_slot_facts("tom", "owns")
        self.assertTrue(rows[0]["dismissed"])
        self.assertIn(ck, s.dismissed_claims())


if __name__ == "__main__":
    unittest.main()
