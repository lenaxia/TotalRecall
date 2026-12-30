
CREATE TABLE IF NOT EXISTS term_evidence (
  term_norm TEXT NOT NULL, term_surface TEXT NOT NULL, kind_guess TEXT, definition TEXT, quote TEXT,
  doc TEXT NOT NULL, chunk TEXT NOT NULL, definition_form TEXT, expansion TEXT,
  UNIQUE(term_norm, doc, chunk, quote, definition));
CREATE INDEX IF NOT EXISTS ix_term_evidence_norm ON term_evidence(term_norm);
