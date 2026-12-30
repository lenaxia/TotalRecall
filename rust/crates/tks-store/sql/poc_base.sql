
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
CREATE INDEX IF NOT EXISTS ix_alias_lower ON entity_aliases(lower(alias));   -- resolve_entity's case-insensitive lookup (DIALECT.ci_eq)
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
  supersedes        TEXT,
  date_basis        TEXT,                  -- JSON: how year-less dates were resolved (tks.dates)
  date_confidence   TEXT                   -- high | medium | low (worst of the resolved dates)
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
-- Open-world candidates: facts whose subject and/or entity-object did not resolve. Never read by
-- fold/ask. `extract promote` moves them into `facts` once every endpoint resolves.
CREATE TABLE IF NOT EXISTS staged_facts (
  fact_id           TEXT PRIMARY KEY,
  claim_key         TEXT NOT NULL,
  subject           TEXT NOT NULL,         -- entity id if resolved, else the surface (normalised ws)
  predicate         TEXT NOT NULL,
  qualifiers_json   TEXT NOT NULL,
  slot_key          TEXT NOT NULL,
  object            TEXT NOT NULL,         -- entity id if resolved, else the surface / value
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
  supersedes        TEXT,
  date_basis        TEXT,
  date_confidence   TEXT,
  subject_surface   TEXT,                  -- as written
  object_surface    TEXT,                  -- as written; NULL for value objects
  subject_entity_id TEXT,                  -- NULL while the subject is unresolved
  subject_type_guess TEXT,
  object_type_guess TEXT,
  status            TEXT NOT NULL DEFAULT 'open',   -- open | promoted | rejected
  promoted_fact_id  TEXT,
  reject_reason     TEXT
);
CREATE INDEX IF NOT EXISTS ix_staged_status ON staged_facts(status);
CREATE TABLE IF NOT EXISTS ignore_surfaces (
  surface TEXT PRIMARY KEY,
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS entity_audit (
  audit_id   TEXT PRIMARY KEY,
  entity_id  TEXT NOT NULL,
  action     TEXT NOT NULL,          -- 'retype'
  old_value  TEXT,
  new_value  TEXT,
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS unresolved_mentions (
  doc        TEXT NOT NULL,
  surface    TEXT NOT NULL,
  created_at TEXT NOT NULL,
  UNIQUE(doc, surface)
);
-- Review tooling (tks.triage): one audit row per applied decision (before state + effects), so
-- `clarify undo` can revert it; skip marks make `review --resume` possible.
CREATE TABLE IF NOT EXISTS review_audit (
  audit_id     TEXT PRIMARY KEY,
  seq          INTEGER NOT NULL,
  created_at   TEXT NOT NULL,
  actor        TEXT NOT NULL,
  source       TEXT NOT NULL,         -- review | apply | apply-pack | auto | auto-review
  action       TEXT NOT NULL,         -- alias | new | noise | merge | confirm
  surfaces_json TEXT NOT NULL,
  answer       TEXT NOT NULL,
  before_json  TEXT NOT NULL,
  effects_json TEXT,
  undone_at    TEXT
);
CREATE TABLE IF NOT EXISTS review_skips (
  surface_key TEXT PRIMARY KEY,
  created_at  TEXT NOT NULL
);
-- Automatic promotion (tks.autopromote): decisions made without a human, flagged and reversible.
CREATE TABLE IF NOT EXISTS auto_decisions (
  decision_id  TEXT PRIMARY KEY,
  surface_key  TEXT NOT NULL,
  surface      TEXT NOT NULL,
  action       TEXT,                  -- alias | new_entity | NULL for a bare contradicted flag
  entity_id    TEXT,
  confidence   REAL,
  evidence_json TEXT NOT NULL,
  rule_json    TEXT NOT NULL,
  created_at   TEXT NOT NULL,
  state        TEXT NOT NULL,         -- auto | confirmed | reverted | auto_contradicted | contradicted
  audit_id     TEXT,
  touched_json TEXT,                  -- {"facts": [...], "records": [...], "entity": id|null}
  detail       TEXT
);
CREATE INDEX IF NOT EXISTS ix_auto_key ON auto_decisions(surface_key);
CREATE TABLE IF NOT EXISTS scan_evidence (
  doc TEXT NOT NULL, term_norm TEXT NOT NULL, term_surface TEXT NOT NULL, expansion TEXT,
  definition TEXT, quote TEXT NOT NULL, start_off INTEGER, end_off INTEGER, pattern TEXT NOT NULL,
  strength REAL NOT NULL, kind_guess TEXT, fidelity TEXT, reverse INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS ix_scan_doc ON scan_evidence(doc);
CREATE INDEX IF NOT EXISTS ix_scan_term ON scan_evidence(term_norm);
CREATE TABLE IF NOT EXISTS auto_ledger (
  doc TEXT NOT NULL, source TEXT NOT NULL, digest TEXT NOT NULL, evaluated_at TEXT NOT NULL,
  PRIMARY KEY (doc, source)
);
-- Work items and leases (tks.tasks; spec work_items / leases / work_item_responses, same column names; the POC keeps the
-- per-step content in the passes state files, so these rows only add ownership, expiry, attempts and the audit of answers).
CREATE TABLE IF NOT EXISTS work_items (
  work_item_id TEXT PRIMARY KEY,         -- 'wi_' + 16 hex of sha256(kind, doc, step, state digest): replanning inserts nothing
  kind TEXT NOT NULL,                    -- categorize_document | extract_chunk | review_chunk
  state TEXT NOT NULL,                   -- pending | leased | submitted | needs_attention | cancelled
  template_id TEXT NOT NULL,
  template_version INTEGER NOT NULL,
  response_schema_id TEXT NOT NULL,
  response_schema_version INTEGER NOT NULL,
  inputs TEXT NOT NULL,                  -- JSON: {"stage", "chunk", "step", "scope"}
  priority INTEGER NOT NULL DEFAULT 50,
  attempts INTEGER NOT NULL DEFAULT 0,
  max_attempts INTEGER NOT NULL,
  depends_on TEXT NOT NULL DEFAULT '[]',
  doc_id TEXT,
  state_digest TEXT NOT NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_work_items_pick ON work_items(state, kind, priority);
CREATE INDEX IF NOT EXISTS ix_work_items_doc ON work_items(doc_id);
CREATE TABLE IF NOT EXISTS leases (
  lease_id TEXT PRIMARY KEY,
  work_item_id TEXT NOT NULL REFERENCES work_items(work_item_id),
  worker_id TEXT NOT NULL,
  worker_kind TEXT NOT NULL,
  acquired_at TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  heartbeat_at TEXT,
  extensions INTEGER NOT NULL DEFAULT 0,
  released_at TEXT,
  release_reason TEXT                    -- submitted | expired | cannot_do | too_large | privacy_block | error | cancelled_by_user | attempts_exhausted
);
CREATE UNIQUE INDEX IF NOT EXISTS ux_leases_active ON leases(work_item_id) WHERE released_at IS NULL;
CREATE INDEX IF NOT EXISTS ix_leases_expiry ON leases(expires_at) WHERE released_at IS NULL;
CREATE TABLE IF NOT EXISTS work_item_responses (
  response_id TEXT PRIMARY KEY,
  work_item_id TEXT NOT NULL REFERENCES work_items(work_item_id),
  attempt INTEGER NOT NULL,
  worker_id TEXT NOT NULL,
  accepted INTEGER NOT NULL CHECK (accepted IN (0,1)),
  response TEXT NOT NULL,
  issues TEXT NOT NULL,
  submitted_at TEXT NOT NULL,
  UNIQUE (work_item_id, attempt)
);
-- Replay table of mutating operations (tks.idempotency): same (operation, key) + same request -> the stored result.
CREATE TABLE IF NOT EXISTS idempotency_keys (
  idempotency_key TEXT NOT NULL,
  operation TEXT NOT NULL,
  request_sha256 TEXT NOT NULL,
  result TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (operation, idempotency_key)
);
CREATE INDEX IF NOT EXISTS ix_idem_created ON idempotency_keys(created_at);
