
CREATE TABLE IF NOT EXISTS commitments (
  rec_id TEXT PRIMARY KEY, kind TEXT NOT NULL, text TEXT NOT NULL,
  owner_surface TEXT, owner_entity_id TEXT, subject_surface TEXT, subject_entity_id TEXT,
  due TEXT, due_raw TEXT, status TEXT NOT NULL, source_doc TEXT NOT NULL,
  observed_at TEXT NOT NULL, quote TEXT NOT NULL, extractor_ver TEXT NOT NULL,
  due_basis TEXT, due_confidence TEXT, due_end TEXT, flags TEXT);
CREATE INDEX IF NOT EXISTS ix_c_owner ON commitments(owner_entity_id);
CREATE TABLE IF NOT EXISTS staged_entities (
  surface TEXT NOT NULL, doc TEXT NOT NULL, type_guess TEXT, quote TEXT,
  UNIQUE(surface, doc));
