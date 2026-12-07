"""Clarification queue lifecycle: open -> user answer -> registry action -> requeue."""
from __future__ import annotations

import os
import tempfile
import unittest

from tks.store import Store


class TestClarify(unittest.TestCase):
    def setUp(self):
        self.s = Store(os.path.join(tempfile.mkdtemp(), "t.db"))
        self.s.add_entity("sync-engine", "Service", "Sync Engine", ["Sync Engine"])

    def test_open_dedupes_and_resolves_alias(self):
        self.s.open_clarification("Sink Enjin", "d1")
        self.s.open_clarification("Sink Enjin", "d2")  # same surface, one queue entry
        self.assertEqual(len(self.s.pending_clarifications()), 1)
        self.s.add_unresolved("d1", ["Sink Enjin"], "2026-01-01T00:00:00Z")
        self.s.resolve_clarification("Sink Enjin", "alias", entity_id="sync-engine")
        self.assertEqual(self.s.pending_clarifications(), [])
        self.assertEqual(self.s.resolve_entity("Sink Enjin"), "sync-engine")  # feeds glossary
        self.assertEqual(self.s.docs_mentioning("Sink Enjin"), ["d1"])        # requeue knows

    def test_new_entity_and_noise(self):
        self.s.open_clarification("Project Hydra", "d3")
        self.s.resolve_clarification("Project Hydra", "new_entity",
                                     entity_id="project-hydra", kind="Project")
        self.assertEqual(self.s.resolve_entity("Project Hydra"), "project-hydra")
        self.assertEqual(self.s.resolve_entity("project-hydra", want_type=True), "Project")
        self.s.open_clarification("the weather", "d4")
        self.s.resolve_clarification("the weather", "noise")
        self.assertIn("the weather", self.s.ignore_surfaces_list())


if __name__ == "__main__":
    unittest.main()
