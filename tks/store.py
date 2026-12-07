"""SQLite store — portable-subset schema (see dialect notes in README).

Portable-subset decisions:
  - timestamps: TEXT ISO-8601 UTC, app-supplied (no now() defaults)
  - ids: app-generated (fact_id = content hash; entity ids = slugs)
  - no jsonb columns; qualifiers/spans stored as canonical JSON text, validated in app
  - no booleans, no autoincrement, no engine-specific types
"""
from __future__ import annotations

import hashlib
import json
import sqlite3
from pathlib import Path

from .ontology import canonical_qualifiers, slot_key

DDL = """
CREATE TABLE IF NOT EXISTS entities (
  entity_id  TEXT PRIMARY KEY,
  type_id    TEXT NOT NULL,
  name       TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS entity_aliases (
  entity_id TEXT NOT NULL REFERENCES entities(entity_id),
  alias     TEXT NOT NULL,
  UNIQUE(entity_id, alias)
);
CREATE INDEX IF NOT EXISTS ix_alias ON entity_aliases(alias);
CREATE TABLE IF NOT EXISTS facts (
  fact_id           TEXT PRIMARY KEY,      -- sha256(normalized fact + source) => idempotency
  claim_key         TEXT NOT NULL,         -- sha256(subject|predicate|quals|object) sans source
  subject           TEXT NOT NULL,
  predicate         TEXT NOT NULL,
  qualifiers_json   TEXT NOT NULL,
  slot_key          TEXT NOT NULL,
  object            TEXT NOT NULL,
  object_entity_id  TEXT,
  valid_from        TEXT,
  valid_to          TEXT,
  observed_at       TEXT NOT NULL,
  ingested_at       TEXT NOT NULL,
  assertion_mode    TEXT NOT NULL,
  time_resolution   TEXT NOT NULL,
  source_fidelity   TEXT NOT NULL,
  source_doc        TEXT NOT NULL,
  source_spans_json TEXT,
  extractor_ver     TEXT NOT NULL,
  supersedes        TEXT
);
CREATE INDEX IF NOT EXISTS ix_slot ON facts(slot_key, valid_from);
CREATE INDEX IF NOT EXISTS ix_observed ON facts(observed_at);
CREATE INDEX IF NOT EXISTS ix_claim ON facts(claim_key);
CREATE TABLE IF NOT EXISTS events (
  event_id   TEXT PRIMARY KEY,
  kind       TEXT NOT NULL,          -- 'JUNK'
  claim_key  TEXT NOT NULL,
  reason     TEXT NOT NULL,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_event_claim ON events(claim_key);
CREATE TABLE IF NOT EXISTS soft_links (
  fact_id    TEXT NOT NULL,
  surface    TEXT NOT NULL,
  entity_id  TEXT NOT NULL,
  confidence REAL,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_soft_fact ON soft_links(fact_id);
CREATE TABLE IF NOT EXISTS clarifications (
  id         TEXT PRIMARY KEY,        -- hash(surface); one queue entry per distinct surface
  surface    TEXT NOT NULL UNIQUE,
  first_doc  TEXT NOT NULL,
  status     TEXT NOT NULL DEFAULT 'open',   -- open | alias | new_entity | noise | confirm_fuzzy
  entity_id  TEXT,
  kind       TEXT,
  confidence REAL,
  resolved_at TEXT
);
CREATE TABLE IF NOT EXISTS ignore_surfaces (
  surface TEXT PRIMARY KEY,
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS unresolved_mentions (
  doc        TEXT NOT NULL,
  surface    TEXT NOT NULL,
  created_at TEXT NOT NULL,
  UNIQUE(doc, surface)
);
"""


def fact_ids(subject, predicate, qualifiers, object_value, observed_at, source_doc,
             assertion_mode, valid_from) -> tuple[str, str]:
    quals = canonical_qualifiers(qualifiers)
    fact_payload = "|".join([subject, predicate, ",".join(quals), object_value,
                             observed_at, source_doc, assertion_mode, valid_from or ""])
    claim_payload = "|".join([subject, predicate, ",".join(quals), object_value])
    return (hashlib.sha256(fact_payload.encode()).hexdigest()[:24],
            hashlib.sha256(claim_payload.encode()).hexdigest()[:24])


class Store:
    def __init__(self, path: str):
        self.path = path
        self.conn = sqlite3.connect(path)
        self.conn.row_factory = sqlite3.Row
        self.conn.execute("PRAGMA journal_mode=WAL")
        self.conn.execute("PRAGMA foreign_keys=ON")
        self.conn.executescript(DDL)

    def close(self):
        self.conn.close()

    def query(self, sql, params=()):
        return [dict(r) for r in self.conn.execute(sql, params).fetchall()]

    # -- entities ---------------------------------------------------------
    def add_entity(self, entity_id: str, type_id: str, name: str, aliases: list[str]):
        self.conn.execute("INSERT OR IGNORE INTO entities VALUES (?,?,?)",
                          (entity_id, type_id, name))
        for a in aliases:
            self.conn.execute("INSERT OR IGNORE INTO entity_aliases VALUES (?,?)", (entity_id, a))
        self.conn.commit()

    def resolve_entity(self, surface: str, want_type: bool = False):
        """Glossary resolution: exact entity_id, name, or alias (case-insensitive)."""
        s = surface.strip()
        if want_type:
            row = self.conn.execute("SELECT type_id FROM entities WHERE entity_id=?",
                                    (s,)).fetchone()
            return row["type_id"] if row else None
        row = self.conn.execute("SELECT entity_id FROM entities WHERE entity_id=?", (s,)).fetchone()
        if row:
            return row["entity_id"]
        row = self.conn.execute(
            "SELECT a.entity_id FROM entity_aliases a WHERE a.alias=? COLLATE NOCASE", (s,)).fetchone()
        return row["entity_id"] if row else None

    # -- facts ------------------------------------------------------------
    def ingest_fact(self, f: dict) -> bool:
        """Append-only insert. Returns False if content-hash idempotency skipped it."""
        quals = canonical_qualifiers(f.get("qualifiers"))
        fact_id, claim_key = fact_ids(
            f["subject"], f["predicate"], f["qualifiers"], f["object"],
            f["observed_at"], f["source_doc"], f["assertion_mode"], f.get("valid_from"))
        sk = slot_key(f["subject"], f["predicate"], f["qualifiers"])
        cur = self.conn.execute(
            "INSERT OR IGNORE INTO facts VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            (fact_id, claim_key, f["subject"], f["predicate"], json.dumps(quals), sk,
             f["object"], f.get("object_entity_id"), f.get("valid_from"), f.get("valid_to"),
             f["observed_at"], f["ingested_at"], f["assertion_mode"], f["time_resolution"],
             f["source_fidelity"], f["source_doc"], json.dumps(f.get("source_spans") or []),
             f["extractor_ver"], f.get("supersedes")))
        self.conn.commit()
        return cur.rowcount > 0

    def load_slot_facts(self, subject: str, predicate: str, qualifiers=None) -> list[dict]:
        sk = slot_key(subject, predicate, qualifiers)
        return self._with_dismissed(
            self.query("SELECT * FROM facts WHERE slot_key=? ORDER BY valid_from, fact_id", (sk,)))

    def load_facts_by_object(self, predicate: str, entity_id: str) -> list[dict]:
        """Object-directed lookup: 'who owns X' when the asker doesn't know the subject."""
        return self._with_dismissed(self.query(
            "SELECT * FROM facts WHERE predicate=? AND object_entity_id=? ORDER BY valid_from, fact_id",
            (predicate, entity_id)))

    def all_facts(self) -> list[dict]:
        return self.query("SELECT * FROM facts ORDER BY observed_at, fact_id")

    def claim_seen(self, claim_key: str) -> bool:
        return bool(self.query("SELECT 1 FROM facts WHERE claim_key=? LIMIT 1", (claim_key,)))

    def add_junk_event(self, event_id: str, claim_key: str, reason: str, created_at: str) -> bool:
        cur = self.conn.execute("INSERT OR IGNORE INTO events VALUES (?,?,?,?,?)",
                                (event_id, "JUNK", claim_key, reason, created_at))
        self.conn.commit()
        return cur.rowcount > 0

    def dismissed_claims(self) -> set[str]:
        return {r["claim_key"] for r in self.query("SELECT claim_key FROM events WHERE kind='JUNK'")}

    def _with_dismissed(self, rows: list[dict]) -> list[dict]:
        dis = self.dismissed_claims()
        for r in rows:
            r["dismissed"] = r["claim_key"] in dis
        return rows

    # -- soft links (fuzzy entity binds; reversible, never silent) ------------
    def add_soft_link(self, fact_id: str, surface: str, entity_id: str,
                      confidence: float, created_at: str):
        self.conn.execute("INSERT OR IGNORE INTO soft_links VALUES (?,?,?,?,?)",
                          (fact_id, surface, entity_id, confidence, created_at))
        self.conn.commit()

    def soft_links_for(self, fact_id: str) -> list[dict]:
        return self.query("SELECT * FROM soft_links WHERE fact_id=?", (fact_id,))

    # -- omissions ledger (unresolvable surfaces; vocabulary-bootstrap feed) --
    def add_unresolved(self, doc: str, surfaces: list[str], created_at: str):
        self.conn.execute("DELETE FROM unresolved_mentions WHERE doc=?", (doc,))
        for s in set(surfaces):
            if s:
                self.conn.execute("INSERT OR IGNORE INTO unresolved_mentions VALUES (?,?,?)",
                                  (doc, s.strip(), created_at))
        self.conn.commit()

    def harvest_unresolved(self) -> list[dict]:
        return self.query(
            "SELECT surface, COUNT(*) AS n, GROUP_CONCAT(DISTINCT doc) AS docs "
            "FROM unresolved_mentions GROUP BY surface ORDER BY n DESC, surface")

    # -- clarification queue --------------------------------------------------
    def open_clarification(self, surface: str, doc: str, status: str = "open",
                           confidence: float | None = None, entity_id: str | None = None):
        import hashlib
        cid = hashlib.sha256(surface.lower().encode()).hexdigest()[:16]
        self.conn.execute(
            "INSERT OR IGNORE INTO clarifications VALUES (?,?,?,?,?,?,?,NULL)",
            (cid, surface, doc, status, entity_id, None, confidence))
        self.conn.commit()

    def pending_clarifications(self) -> list[dict]:
        return self.query("SELECT * FROM clarifications WHERE status='open' ORDER BY surface")

    def resolved_clarification(self, surface: str) -> dict | None:
        r = self.conn.execute("SELECT * FROM clarifications WHERE surface=? COLLATE NOCASE",
                              (surface,)).fetchone()
        return dict(r) if r else None

    def resolve_clarification(self, surface: str, status: str, entity_id: str | None = None,
                              kind: str | None = None):
        import hashlib, datetime
        cid = hashlib.sha256(surface.lower().encode()).hexdigest()[:16]
        now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
        cur = self.conn.execute(
            "UPDATE clarifications SET status=?, entity_id=?, kind=?, resolved_at=? WHERE id=?",
            (status, entity_id, kind, now, cid))
        if cur.rowcount == 0:  # resolution without a prior open row (e.g. after rebuild)
            first_doc = (self.docs_mentioning(surface) or [""])[0]
            self.conn.execute(
                "INSERT OR REPLACE INTO clarifications VALUES (?,?,?,?,?,?,?,?)",
                (cid, surface, first_doc, status, entity_id, kind, None, now))
        self.conn.commit()
        # resolution action -> registry, the one place user answers feed forward
        if status == "alias" and entity_id:
            self.conn.execute("INSERT OR IGNORE INTO entity_aliases VALUES (?,?)", (entity_id, surface))
        elif status == "new_entity" and entity_id and kind:
            self.add_entity(entity_id, kind, surface, [surface])
        elif status == "noise":
            self.conn.execute("INSERT OR IGNORE INTO ignore_surfaces VALUES (?,?)", (surface, now))
        self.conn.commit()

    def docs_mentioning(self, surface: str) -> list[str]:
        return [r["doc"] for r in self.query(
            "SELECT DISTINCT doc FROM unresolved_mentions WHERE surface=? COLLATE NOCASE", (surface,))]

    def ignore_surfaces_list(self) -> list[str]:
        return [r["surface"] for r in self.query("SELECT surface FROM ignore_surfaces")]

    def close_edges(self) -> list[tuple[str, str]]:
        """Cross-slot supersession edges: (target_slot_key, valid_from of the edge fact)."""
        out = []
        for r in self.query("SELECT supersedes, valid_from FROM facts "
                            "WHERE supersedes LIKE 'SLOT:%' ORDER BY valid_from"):
            out.append((r["supersedes"][len("SLOT:"):], r["valid_from"]))
        return out
