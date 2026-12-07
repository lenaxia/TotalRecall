"""Seed entities + aliases from corpus/seed.json into the store."""
from __future__ import annotations

import json
import os
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def seed(store):
    corpus = Path(__file__).resolve().parent.parent / os.environ.get("TKS_CORPUS", "corpus")
    data = json.loads((corpus / "seed.json").read_text())
    for group in data.values():
        for eid, e in group.items():
            store.add_entity(eid, e["type"], e["name"], e["aliases"])
    # replay registry events (clarify resolutions) so rebuilds keep user background
    log = corpus / "registry_log.jsonl"
    if log.exists():
        for line in log.read_text().splitlines():
            if not line.strip():
                continue
            ev = json.loads(line)
            st, eid, kind = ev.get("status"), ev.get("entity_id"), ev.get("kind")
            if st == "alias" and eid:
                store.add_entity(eid, "Concept", eid, [ev["surface"]]) if not store.resolve_entity(eid) \
                    else store.add_alias(eid, ev["surface"])
            elif st == "new_entity" and eid and kind:
                store.add_entity(eid, kind, ev["surface"], [ev["surface"]])
    return store


if __name__ == "__main__":
    from tks.store import Store
    seed(Store(str(Path(__file__).resolve().parent.parent / "out" / os.environ.get("TKS_DB", "tks.db"))))
    print("seeded")
