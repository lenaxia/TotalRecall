"""TKS SDK facade — the one code path under CLI, MCP, and any future API.

All surfaces (tks.ask CLI, tks MCP server, future HTTP) call these methods.
Truth stays in tks.fold; this module only orchestrates.
"""
from __future__ import annotations

import json
import os
from pathlib import Path

from .fold import CONTESTED, DECOMPOSED, resolve_slot, resolve_set_slot
from .ontology import PREDICATES
from .paths import OUT, ROOT
from .seed import seed
from .store import Store


class TKS:
    def __init__(self, db: str | Path, corpus: str | Path):
        self.db_path = Path(db)
        self.corpus_dir = Path(corpus)
        # dependent modules read env at import; keep one consistent view
        os.environ["TKS_CORPUS"] = str(self.corpus_dir)
        os.environ["TKS_DB"] = self.db_path.name
        self.store = seed(Store(str(self.db_path)))

    @classmethod
    def open(cls, db: str | Path | None = None, corpus: str | Path | None = None):
        from .paths import CORPUS, DB
        return cls(db or DB, corpus or CORPUS)

    # -- ingest ------------------------------------------------------------
    def ingest_doc(self, text: str, source: str, date: str, doc_id: str | None = None,
                   doc_type: str = "STT_SUMMARY") -> dict:
        """Queue a document for extraction. No LLM here — render the prompt, caller runs it."""
        from .extract import build_prompt
        doc_id = doc_id or f"doc-{date}-{abs(hash(source)) % 100000}"
        fname = f"{date}-{doc_id}.md"
        (self.corpus_dir / "docs" / fname).parent.mkdir(parents=True, exist_ok=True)
        (self.corpus_dir / "docs" / fname).write_text(text)
        mf = self.corpus_dir / "manifest.json"
        manifest = json.loads(mf.read_text()) if mf.exists() else {}
        manifest[doc_id] = {"file": fname, "type": doc_type, "date": date}
        mf.write_text(json.dumps(manifest, indent=2))
        meta = manifest[doc_id]
        prompt = build_prompt(text, meta, self.store)
        return {"doc_id": doc_id, "prompt": prompt, "meta": meta,
                "pending": self.pending()}

    def apply_response(self, doc_id: str, raw_llm_json: str | dict) -> dict:
        """Validate + ingest one doc's LLM response (soft links, ledger, clarifications)."""
        from .extract import parse_response, validate_fact
        from .store import fact_ids
        meta = json.loads((self.corpus_dir / "manifest.json").read_text())[doc_id]
        text = (self.corpus_dir / "docs" / meta["file"]).read_text()
        obj = parse_response(raw_llm_json) if isinstance(raw_llm_json, str) else raw_llm_json
        cands = obj.get("facts", []) if isinstance(obj, dict) else []
        ingested = 0
        for mention in (obj.get("unresolved_mentions") or []):
            if isinstance(mention, str) and mention not in self.store.ignore_surfaces_list():
                self.store.add_unresolved(doc_id, [mention], meta["date"] + "T00:00:00Z")
                self.store.open_clarification(mention, doc_id)
        for cand in cands:
            fact = validate_fact(cand, text, meta, self.store)
            fact["fact_id"], fact["claim_key"] = fact_ids(
                fact["subject"], fact["predicate"], fact["qualifiers"], fact["object"],
                fact["observed_at"], fact["source_doc"], fact["assertion_mode"], fact["valid_from"])
            if self.store.ingest_fact(fact):
                ingested += 1
            mv = fact.get("matched_via") or {}
            if "fuzzy" in (mv.get("subject"), mv.get("object")):
                self.store.add_soft_link(fact["fact_id"], fact.get("fuzzy_surface", ""),
                                         fact["object_entity_id"] or fact["object"],
                                         mv.get("confidence") or 0.0, fact["ingested_at"])
        return {"doc_id": doc_id, "ingested": ingested, "pending": self.pending()}

    # -- query ---------------------------------------------------------------
    def ask(self, subject: str, predicate: str, as_of: str | None = None,
            via_object: bool = False) -> dict:
        from .ask import answer, answer_set, answer_via_object
        if PREDICATES[predicate].cardinality == "multi":
            return answer_set(self.store, subject, predicate, as_of)
        if via_object:
            return answer_via_object(self.store, subject, predicate, as_of)
        return answer(self.store, subject, predicate, as_of)

    # -- the inbox: everything that needs the user ----------------------------
    def pending(self) -> list[dict]:
        items: list[dict] = []
        for c in self.store.pending_clarifications():
            if c.get("confidence") is not None:
                items.append({
                    "type": "confirm_fuzzy", "id": c["surface"],
                    "question": f"Is {c['surface']!r} really {c.get('entity_id')!r} "
                                f"(matched at {c['confidence']:.0%}, doc {c['first_doc']})?",
                    "options": ["alias:<entity_id>", "noise"]})
            else:
                items.append({
                    "type": "unknown_entity", "id": c["surface"],
                    "question": f"What is {c['surface']!r}? (first seen in {c['first_doc']})",
                    "options": ["alias:<entity_id>", "new:<Type>:<entity_id>", "noise"]})
        for slot in self.contested():
            sides = ", ".join(f"{s['object']} ({s['source']})" for s in slot["sides"])
            items.append({
                "type": "adjudicate", "id": slot["slot_key"],
                "question": f"Conflicting truth for {slot['slot_key']}: {sides}. "
                            f"Which side is right? (correct the other via claim_key)",
                "sides": slot["sides"], "options": ["correct:<claim_key>", "keep-both"]})
        return items

    def contested(self) -> list[dict]:
        out = []
        rows = self.store.query("SELECT DISTINCT slot_key FROM facts")
        for r in rows:
            sk = r["slot_key"]
            subject, predicate = sk.split("|")[:2]
            quals = [q for q in sk.split("|")[2].split(",") if q]
            qd = dict(q.split("=", 1) for q in quals)
            facts = [self._to_fact(x) for x in self.store.load_slot_facts(subject, predicate, qd)]
            if PREDICATES[predicate].cardinality == "multi":
                continue
            res = resolve_slot(facts, close_edges=self.store.close_edges())
            if res.status == CONTESTED:
                rows_by_id = {x["fact_id"]: x for x in self.store.load_slot_facts(subject, predicate, qd)}
                out.append({"slot_key": sk, "predicate": predicate,
                            "sides": [{"object": s.object, "valid_from": s.valid_from,
                                       "source": rows_by_id[s.fact_id]["source_doc"],
                                       "claim_key": rows_by_id[s.fact_id]["claim_key"]}
                                      for s in res.sides]})
        return out

    def _to_fact(self, row: dict):
        from .ask import to_fact
        return to_fact(row)

    # -- corrections & clarifications -----------------------------------------
    def resolve_clarification(self, surface: str, action: str) -> dict:
        """Registry edits are replayable events: resolved here, logged beside the corpus."""
        self.store.resolve_clarification(surface, *_parse_action(action))
        c = self.store.resolved_clarification(surface) or {}
        log = self.corpus_dir / "registry_log.jsonl"
        with open(log, "a") as fh:
            fh.write(json.dumps({"surface": surface, "status": c.get("status"),
                                 "entity_id": c.get("entity_id"), "kind": c.get("kind")}) + "\n")
        return {"resolved": surface,
                "requeue": sorted(set(self.store.docs_mentioning(surface)))}


    def correct(self, claim_key: str, reason: str) -> dict:
        import datetime
        now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
        self.store.add_junk_event(f"junk-{abs(hash(claim_key + reason)) % 10**10}", claim_key,
                                  reason, now)
        return {"dismissed": claim_key}

    def harvest(self) -> list[dict]:
        return self.store.harvest_unresolved()

    def stats(self) -> dict:
        f = len(self.store.all_facts())
        return {"facts": f, "entities": len(self.store.query("SELECT 1 FROM entities")),
                "pending": len(self.pending()),
                "contested": len(self.contested())}


def _parse_action(action: str) -> tuple[str, str | None, str | None]:
    if action.startswith("alias:"):
        return "alias", action.split(":", 1)[1], None
    if action.startswith("new:"):
        _, kind, eid = action.split(":", 2)
        return "new_entity", eid, kind
    if action == "noise":
        return "noise", None, None
    raise ValueError(f"bad action {action!r}")

