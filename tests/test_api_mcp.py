"""SDK facade + MCP server tests: ingest -> pending -> resolve -> ask, in one code path."""
from __future__ import annotations

import json
import os
import tempfile
import unittest
from pathlib import Path

from tks.api import TKS
from tks.mcp_server import handle


def make_corpus(tmp: Path):
    corpus = tmp / "corpus"
    (corpus / "docs").mkdir(parents=True)
    (corpus / "seed.json").write_text(json.dumps({"persons": {
        "tom": {"type": "Person", "name": "Tom Reyes", "aliases": ["Tom Reyes"]}},
        "projects": {}, "services": {
        "svc": {"type": "Service", "name": "Svc", "aliases": ["Svc"]}}, "concepts": {}}))
    (corpus / "manifest.json").write_text("{}")
    return corpus


class TestApi(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.corpus = make_corpus(self.tmp)
        self.kb = TKS(self.tmp / "t.db", self.corpus)

    def test_ingest_pending_resolve_ask_flow(self):
        # 1. queue a doc mentioning an UNKNOWN project
        res = self.kb.ingest_doc("Tom Reyes now owns Project Hydra.", "standup", "2026-10-05",
                                 doc_id="t1")
        self.assertIn("prompt", res)
        # 2. LLM response: facts omitted, surface listed
        res = self.kb.apply_response("t1", {"facts": [], "unresolved_mentions": ["Project Hydra"]})
        kinds = [i["type"] for i in res["pending"]]
        self.assertIn("unknown_entity", kinds)
        # 3. user answers -> registry action + replayable event
        self.kb.resolve_clarification("Project Hydra", "new:Project:project-hydra")
        log = self.tmp / "corpus" / "registry_log.jsonl"
        self.assertTrue(log.exists())
        # 4. re-apply with glossary now covering the surface
        self.kb.apply_response("t1", {"facts": [{
            "subject": "tom", "predicate": "owns", "qualifiers": {}, "object": "project-hydra",
            "object_kind": "entity", "valid_from": "2026-10-05", "time_resolution": "DEFAULTED_TO_OBSERVED",
            "assertion_mode": "FORWARD_DECISION", "supersedes": None,
            "quote": "Tom Reyes now owns Project Hydra."}], "unresolved_mentions": []})
        ans = self.kb.ask("project-hydra", "owns", via_object=True)
        self.assertEqual(ans["status"], "RESOLVED")
        self.assertEqual(ans["answer"], "tom")

    def test_pending_surfaces_contested(self):
        self.kb.ingest_doc("Svc is on track.", "a", "2026-10-01", doc_id="t2")
        self.kb.apply_response("t2", {"facts": [{
            "subject": "svc", "predicate": "status", "qualifiers": {}, "object": "on track",
            "object_kind": "value", "valid_from": "2026-10-01", "time_resolution": "DEFAULTED_TO_OBSERVED",
            "assertion_mode": "OBSERVATION", "supersedes": None, "quote": "Svc is on track."}],
            "unresolved_mentions": []})
        self.kb.ingest_doc("Svc is at risk.", "b", "2026-10-01", doc_id="t3")
        self.kb.apply_response("t3", {"facts": [{
            "subject": "svc", "predicate": "status", "qualifiers": {}, "object": "at risk",
            "object_kind": "value", "valid_from": "2026-10-01", "time_resolution": "DEFAULTED_TO_OBSERVED",
            "assertion_mode": "OBSERVATION", "supersedes": None, "quote": "Svc is at risk."}],
            "unresolved_mentions": []})
        items = self.kb.pending()
        kinds = [i["type"] for i in items]
        self.assertIn("adjudicate", kinds)
        adj = next(i for i in items if i["type"] == "adjudicate")
        self.assertEqual(len(adj["sides"]), 2)
        self.assertIn("claim_key", adj["sides"][0])

    def test_correct_dismisses_claim(self):
        self.kb.ingest_doc("Svc is on track.", "a", "2026-10-01", doc_id="t4")
        self.kb.apply_response("t4", {"facts": [{
            "subject": "svc", "predicate": "status", "qualifiers": {}, "object": "on track",
            "object_kind": "value", "valid_from": "2026-10-01", "time_resolution": "DEFAULTED_TO_OBSERVED",
            "assertion_mode": "OBSERVATION", "supersedes": None, "quote": "Svc is on track."}],
            "unresolved_mentions": []})
        self.assertEqual(self.kb.ask("svc", "status")["answer"], "on track")
        ck = self.kb.contested()  # empty; get claim key from facts
        row = self.kb.store.all_facts()[0]
        self.kb.correct(row["claim_key"], "wrong read")
        self.assertEqual(self.kb.ask("svc", "status")["status"], "NO_EVIDENCE")


class TestMcp(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.kb = TKS(self.tmp / "t.db", make_corpus(self.tmp))

    def test_initialize_and_tools_list(self):
        resp = handle({"jsonrpc": "2.0", "id": 1, "method": "initialize"}, self.kb)
        self.assertEqual(resp["result"]["serverInfo"]["name"], "tks")
        resp = handle({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}, self.kb)
        names = {t["name"] for t in resp["result"]["tools"]}
        self.assertIn("tks_ask", names)
        self.assertIn("tks_pending", names)

    def test_ask_and_pending_roundtrip(self):
        resp = handle({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {
            "name": "tks_ingest", "arguments": {
                "text": "Svc is on track.", "source": "a", "date": "2026-10-01"}}}, self.kb)
        self.assertIn("doc_id", json.loads(resp["result"]["content"][0]["text"]))
        doc_id = json.loads(resp["result"]["content"][0]["text"])["doc_id"]
        handle({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {
            "name": "tks_apply", "arguments": {"doc_id": doc_id, "response": {"facts": [{
                "subject": "svc", "predicate": "status", "qualifiers": {}, "object": "on track",
                "object_kind": "value", "valid_from": "2026-10-01",
                "time_resolution": "DEFAULTED_TO_OBSERVED", "assertion_mode": "OBSERVATION",
                "supersedes": None, "quote": "Svc is on track."}], "unresolved_mentions": []}}}},
            self.kb)
        resp = handle({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {
            "name": "tks_ask", "arguments": {"subject": "svc", "predicate": "status"}}}, self.kb)
        ans = json.loads(resp["result"]["content"][0]["text"])
        self.assertEqual(ans["status"], "RESOLVED")
        self.assertEqual(ans["answer"], "on track")

    def test_unknown_tool_fails_loud(self):
        resp = handle({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {
            "name": "nope", "arguments": {}}}, self.kb)
        self.assertIn("error", resp)


if __name__ == "__main__":
    unittest.main()
