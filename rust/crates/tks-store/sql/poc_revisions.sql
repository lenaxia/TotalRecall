
CREATE TABLE IF NOT EXISTS documents (
  doc_id TEXT PRIMARY KEY, external_key TEXT NOT NULL UNIQUE, current_revision INTEGER NOT NULL, file TEXT,
  created_at TEXT NOT NULL, updated_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS document_revisions (
  doc_id TEXT NOT NULL, revision INTEGER NOT NULL, text TEXT NOT NULL, text_sha256 TEXT NOT NULL, raw_sha256 TEXT NOT NULL,
  anchor_date TEXT NOT NULL, ingested_at TEXT NOT NULL, supersedes_revision INTEGER,
  PRIMARY KEY (doc_id, revision));
CREATE TABLE IF NOT EXISTS revision_chunks (
  doc_id TEXT NOT NULL, revision INTEGER NOT NULL, chunk_id TEXT NOT NULL, idx INTEGER NOT NULL, own_sha256 TEXT NOT NULL,
  context_sha256 TEXT NOT NULL, change TEXT NOT NULL, reused_from_revision INTEGER, reused_from_chunk TEXT,
  PRIMARY KEY (doc_id, revision, chunk_id));
CREATE TABLE IF NOT EXISTS row_revisions (
  row_kind TEXT NOT NULL, row_id TEXT NOT NULL, doc_id TEXT NOT NULL, revision INTEGER NOT NULL, withdrawn_in_revision INTEGER,
  PRIMARY KEY (row_kind, row_id));
CREATE INDEX IF NOT EXISTS ix_row_revisions_doc ON row_revisions(doc_id);
