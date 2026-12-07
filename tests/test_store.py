"""Store contract tests — this suite is the portability contract.

It must pass unchanged against Postgres when prod migrates; today: SQLite.
"""
from __future__ import annotations

import os
import tempfile
import unittest

from tks.store import Store


class TestStore(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.store = Store(os.path.join(self.tmp, "tks.db"))
        self.store.add_entity("alice", "Person", "Alice Nguyen", ["Alice", "anguyen"])
        self.store.add_entity("checkout-api", "Service", "Checkout API", ["Checkout API"])
        self.store.add_entity("redis", "Concept", "Redis", ["Redis"])

    def tearDown(self):
        self.store.close()

    def fact(self, **over):
        f = dict(subject="alice", predicate="owns", qualifiers={}, object="checkout-api",
                 object_entity_id="checkout-api", valid_from="2026-01-01", valid_to=None,
                 observed_at="2026-01-01T00:00:00Z", ingested_at="2026-01-02T00:00:00Z",
                 assertion_mode="FORWARD_DECISION", time_resolution="EXPLICIT_DATE",
                 source_fidelity="STT_SUMMARY", source_doc="d1.md", source_spans=[],
                 extractor_ver="v0", supersedes=None)
        f.update(over)
        return f

    def test_idempotent_ingest(self):
        self.assertTrue(self.store.ingest_fact(self.fact()))
        self.assertFalse(self.store.ingest_fact(self.fact()))  # same content+source -> skipped
        self.assertEqual(len(self.store.all_facts()), 1)

    def test_distinct_sources_are_distinct_facts(self):
        self.store.ingest_fact(self.fact())
        self.store.ingest_fact(self.fact(source_doc="d2.md"))  # corroboration: new fact row
        self.assertEqual(len(self.store.all_facts()), 2)

    def test_slot_key_includes_qualifiers(self):
        self.store.ingest_fact(self.fact())
        self.store.ingest_fact(self.fact(valid_from="2026-02-01",
                                         qualifiers={"region": "eu"}, source_doc="d3.md"))
        rows = self.store.load_slot_facts("alice", "owns")
        self.assertEqual(len(rows), 1)
        rows = self.store.load_slot_facts("alice", "owns", {"region": "eu"})
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["valid_from"], "2026-02-01")

    def test_entity_resolution(self):
        self.assertEqual(self.store.resolve_entity("anguyen"), "alice")
        self.assertEqual(self.store.resolve_entity("Alice"), "alice")
        self.assertEqual(self.store.resolve_entity("nope"), None)
        self.assertEqual(self.store.resolve_entity("alice", want_type=True), "Person")

    def test_live_between(self):
        from tks.dialect import facts_live_between
        self.store.ingest_fact(self.fact(valid_from="2026-01-01"))
        self.store.ingest_fact(self.fact(source_doc="d2.md", valid_from="2026-06-01",
                                         valid_to="2026-09-01"))
        live = facts_live_between(self.store, "2026-05-01", "2026-07-01")
        self.assertEqual(len(live), 2)  # open-ended one + bounded overlap
        self.assertEqual({r["source_doc"] for r in live}, {"d1.md", "d2.md"})


if __name__ == "__main__":
    unittest.main()
