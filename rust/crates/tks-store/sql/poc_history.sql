
CREATE INDEX IF NOT EXISTS ix_facts_subj_pred ON facts(subject, predicate);
CREATE INDEX IF NOT EXISTS ix_facts_pred_obj ON facts(predicate, object_entity_id);
CREATE INDEX IF NOT EXISTS ix_staged_pred ON staged_facts(predicate, status);
CREATE INDEX IF NOT EXISTS ix_c_kind ON commitments(kind);
CREATE INDEX IF NOT EXISTS ix_c_source ON commitments(source_doc);
