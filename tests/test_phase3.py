"""Phase-3 correctness gates: soft-contested degradation, soft links, omissions ledger."""
from __future__ import annotations

import os
import tempfile
import unittest

from tks.fold import Fact, RESOLVED, resolve_slot
from tks.extract import ValidationError, validate_fact
from tks.store import Store


def f(fid, object_v, vf, mode="OBSERVATION"):
    return Fact(fact_id=fid, subject="tom", predicate="status", qualifiers=(),
                object=object_v, valid_from=vf, assertion_mode=mode,
                source_fidelity="STT_SUMMARY")


class TestSoftContested(unittest.TestCase):
    def test_ineligible_conflict_degrades_answer(self):
        winner = f("1", "beta", "2026-11-12", "FORWARD_DECISION")
        restatement = f("2", "in development", "2026-11-03", "BACKGROUND_RESTATEMENT")
        res = resolve_slot([winner, restatement])
        self.assertEqual(res.status, RESOLVED)
        self.assertEqual(res.winner.object, "beta")
        self.assertEqual(len(res.conflicts), 1)
        self.assertEqual(res.conflicts[0].object, "in development")

    def test_no_conflict_when_evidence_agrees(self):
        winner = f("1", "beta", "2026-11-12", "FORWARD_DECISION")
        corrob = f("2", "beta", "2026-11-10", "BACKGROUND_RESTATEMENT")
        res = resolve_slot([winner, corrob])
        self.assertEqual(res.conflicts, [])

    def test_retractions_never_count_as_conflicts(self):
        winner = f("1", "beta", "2026-11-12", "FORWARD_DECISION")
        ret = f("2", "gamma", "2026-11-13", "RETRACTION")
        res = resolve_slot([winner, ret])
        self.assertEqual(res.conflicts, [])


class TestSoftLinksAndLedger(unittest.TestCase):
    def setUp(self):
        self.store = Store(os.path.join(tempfile.mkdtemp(), "t.db"))
        self.store.add_entity("sync-engine", "Service", "Sync Engine", ["Sync Engine"])

    def _mkfact(self):
        return {"subject": "priya", "predicate": "owns", "qualifiers": {}, "object": "sync-engine",
                "object_entity_id": "sync-engine", "valid_from": "2026-09-28", "valid_to": None,
                "observed_at": "2026-09-28", "ingested_at": "2026-09-28T00:00:00Z",
                "assertion_mode": "FORWARD_DECISION", "time_resolution": "DEFAULTED_TO_OBSERVED",
                "source_fidelity": "STT_SUMMARY", "source_doc": "c5", "source_spans": [],
                "extractor_ver": "poc-3", "supersedes": None}

    def test_soft_link_roundtrip(self):
        fact = self._mkfact()
        self.store.ingest_fact(fact)
        from tks.store import fact_ids
        fid = fact_ids(fact["subject"], fact["predicate"], {}, fact["object"],
                       fact["observed_at"], fact["source_doc"],
                       fact["assertion_mode"], fact["valid_from"])[0]
        self.store.add_soft_link(fid, "Sink Enjin", "sync-engine", 0.7, "2026-09-28T00:00:00Z")
        links = self.store.soft_links_for(fid)
        self.assertEqual(len(links), 1)
        self.assertEqual(links[0]["surface"], "Sink Enjin")
        self.assertEqual(self.store.soft_links_for("nope"), [])

    def test_unresolved_ledger_dedupes_and_ranks(self):
        self.store.add_unresolved("d1", ["wood", "titanium"], "2026-06-01T00:00:00Z")
        self.store.add_unresolved("d2", ["wood"], "2026-06-02T00:00:00Z")
        rows = self.store.harvest_unresolved()
        self.assertEqual(rows[0]["surface"], "wood")
        self.assertEqual(rows[0]["n"], 2)


class TestFuzzyGate(unittest.TestCase):
    def setUp(self):
        self.store = Store(os.path.join(tempfile.mkdtemp(), "t.db"))
        self.store.add_entity("sync-engine", "Service", "Sync Engine", ["Sync Engine"])
        self.store.add_entity("priya", "Person", "Priya Sharma", ["Priya Sharma"])
        self.doc = "Decision today: Priya Sharma takes over the Sink Enjin migration."

    def _cand(self, **over):
        c = {"subject": "priya", "predicate": "owns", "qualifiers": {}, "object": "sync-engine",
             "object_kind": "entity", "valid_from": "2026-09-28", "time_resolution": "DEFAULTED_TO_OBSERVED",
             "assertion_mode": "FORWARD_DECISION", "supersedes": None,
             "quote": "Priya Sharma takes over the Sink Enjin migration"}
        c.update(over)
        return c

    def test_glossary_match_default_ok(self):
        fact = validate_fact(self._cand(), self.doc,
                             {"date": "2026-09-28", "type": "STT_SUMMARY", "file": "c5"}, self.store)
        self.assertIsNone(fact["matched_via"]["confidence"])

    def test_fuzzy_without_confidence_rejected(self):
        c = self._cand(object_via="fuzzy")
        with self.assertRaises(ValidationError):
            validate_fact(c, self.doc, {"date": "2026-09-28", "type": "STT_SUMMARY", "file": "c5"}, self.store)

    def test_fuzzy_below_threshold_rejected(self):
        c = self._cand(object_via="fuzzy", match_confidence=0.5, fuzzy_surface="Sink Enjin")
        with self.assertRaises(ValidationError):
            validate_fact(c, self.doc, {"date": "2026-09-28", "type": "STT_SUMMARY", "file": "c5"}, self.store)

    def test_fuzzy_declared_ok(self):
        c = self._cand(object_via="fuzzy", match_confidence=0.8, fuzzy_surface="Sink Enjin")
        fact = validate_fact(c, self.doc, {"date": "2026-09-28", "type": "STT_SUMMARY", "file": "c5"}, self.store)
        self.assertEqual(fact["matched_via"]["object"], "fuzzy")
        self.assertEqual(fact["fuzzy_surface"], "Sink Enjin")


if __name__ == "__main__":
    unittest.main()
