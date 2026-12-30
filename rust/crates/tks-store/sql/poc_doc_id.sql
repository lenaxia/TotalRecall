
CREATE INDEX IF NOT EXISTS ix_facts_doc ON facts(doc_id);
CREATE INDEX IF NOT EXISTS ix_staged_doc ON staged_facts(doc_id);
