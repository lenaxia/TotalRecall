"""Storage schema definition -> spec/ddl/sqlite.sql and spec/ddl/postgres.sql (logical schema, same tables and invariants).

Types: T text | I integer | R real | J json (TEXT on SQLite, JSONB on Postgres) | Bo boolean stored as 0/1 INTEGER on both.
Timestamps and dates are TEXT on both engines (RFC 3339 'Z' / ISO date), so ordering and equality are identical.
"""
from __future__ import annotations

from pathlib import Path

# table: (comment, [(col, type, constraints)], [table constraints], [(index name, cols, unique?, where?)])
TABLES = [
    ("workspace_meta", "Key/value facts about this workspace: workspace_id, name, spec_version, storage_schema_version, ontology_version, "
     "created_at, policies_json. Exactly one logical row per key. The ONLY configuration store.",
     [("key", "T", "PRIMARY KEY"), ("value", "T", "NOT NULL")], [], []),
    ("schema_migrations", "Forward-only migrations. A binary refuses to write when max(version) is newer than it knows (SCHEMA_TOO_NEW).",
     [("version", "I", "PRIMARY KEY"), ("description", "T", "NOT NULL"), ("checksum", "T", "NOT NULL"), ("applied_at", "T", "NOT NULL")], [], []),
    ("documents", "One row per external_key. doc_id = 'doc_' + first 24 hex of sha256(external_key). revision increments when content changes.",
     [("doc_id", "T", "PRIMARY KEY CHECK (doc_id LIKE 'doc\\_%' ESCAPE '\\')"), ("external_key", "T", "NOT NULL UNIQUE"),
      ("fidelity", "T", "NOT NULL CHECK (fidelity IN ('DESIGN_DOC','RAW_TRANSCRIPT','STT_SUMMARY'))"),
      ("category_type", "T", ""), ("doc_date", "T", "NOT NULL"), ("created_date", "T", ""), ("modified_date", "T", ""),
      ("edit_dates", "J", "NOT NULL"), ("flags", "J", "NOT NULL"),
      ("state", "T", "NOT NULL CHECK (state IN ('active','deleted'))"), ("revision", "I", "NOT NULL CHECK (revision >= 1)"),
      ("content_sha256", "T", "NOT NULL"), ("byte_length", "I", "NOT NULL CHECK (byte_length >= 0)"), ("title", "T", ""),
      ("media_type", "T", "NOT NULL"), ("stage", "T", "NOT NULL CHECK (stage IN ('unplanned','categorized','extracted','reviewed','reconciled'))"),
      ("ingested_at", "T", "NOT NULL"), ("updated_at", "T", "NOT NULL"),
      ("reconcile_stale", "Bo", "NOT NULL")], [],
     [("ix_documents_state_date", ["state", "doc_date"], False, None)]),
    ("document_revisions", "Text of every revision (needed to re-verify quotes of facts from older revisions). text is NULL when policy "
     "privacy.keep_text=false (then quotes are verified at ingest only). content_sha256 = sha256 of the NFC, whitespace-collapsed text (docs/DOCUMENT_REVISIONS.md: "
     "a whitespace-only change is the SAME revision); raw_sha256 = sha256 of the newline-normalised UTF-8 bytes; anchor_date = the date of the put that created the "
     "revision (the fold orders by it); put_at is metadata (workspace clock); supersedes_revision = the previous revision (NULL for revision 1).",
     [("doc_id", "T", "NOT NULL REFERENCES documents(doc_id)"), ("revision", "I", "NOT NULL"), ("content_sha256", "T", "NOT NULL"),
      ("text", "T", ""), ("put_at", "T", "NOT NULL"),
      ("raw_sha256", "T", "NOT NULL"), ("anchor_date", "T", "NOT NULL"), ("supersedes_revision", "I", "")], ["PRIMARY KEY (doc_id, revision)"], []),
    ("chunks", "Deterministic slices of one revision. label (c001..) is what models see; chunk_id is the stable id. own_sha256 / context_sha256 / change / "
     "reused_from_* are the chunk diff against the previous revision (docs/DOCUMENT_REVISIONS.md section 4): an `unchanged` chunk reuses the accepted answers of "
     "`reused_from_label` in `reused_from_revision`.",
     [("chunk_id", "T", "PRIMARY KEY"), ("doc_id", "T", "NOT NULL"), ("revision", "I", "NOT NULL"), ("label", "T", "NOT NULL"),
      ("idx", "I", "NOT NULL"), ("kind", "T", "NOT NULL"), ("start_off", "I", "NOT NULL CHECK (start_off >= 0)"),
      ("end_off", "I", "NOT NULL"), ("own_start", "I", "NOT NULL"), ("context_header", "T", ""), ("continued", "Bo", "NOT NULL"),
      ("rows", "J", ""), ("layout_hints", "J", "NOT NULL"),
      ("own_sha256", "T", ""), ("context_sha256", "T", ""), ("change", "T", "CHECK (change IS NULL OR change IN ('new','changed','unchanged'))"),
      ("reused_from_revision", "I", ""), ("reused_from_label", "T", "")],
     ["FOREIGN KEY (doc_id, revision) REFERENCES document_revisions(doc_id, revision)", "UNIQUE (doc_id, revision, label)",
      "CHECK (end_off > start_off AND own_start >= start_off AND own_start <= end_off)"], [("ix_chunks_doc", ["doc_id", "revision", "idx"], False, None)]),
    ("entities", "The registry. A projection of `decisions` (replayable); entity_id = 'ent_' + slug.",
     [("entity_id", "T", "PRIMARY KEY CHECK (entity_id LIKE 'ent\\_%' ESCAPE '\\')"),
      ("type", "T", "NOT NULL CHECK (type IN ('Person','Team','Service','Project','Concept'))"), ("name", "T", "NOT NULL"),
      ("definition", "T", ""), ("created_decision_id", "T", "NOT NULL"), ("created_at", "T", "NOT NULL"), ("updated_at", "T", "NOT NULL")], [], []),
    ("entity_aliases", "Surface forms. alias_norm (lower-cased, whitespace-collapsed) is UNIQUE across the registry: one surface binds at most one entity.",
     [("entity_id", "T", "NOT NULL REFERENCES entities(entity_id)"), ("alias", "T", "NOT NULL"), ("alias_norm", "T", "NOT NULL UNIQUE"),
      ("decision_id", "T", ""), ("created_at", "T", "NOT NULL")], ["PRIMARY KEY (entity_id, alias_norm)"], []),
    ("entity_external_refs", "Link entity -> outside record, with a drift snapshot (watched attributes).",
     [("entity_id", "T", "NOT NULL REFERENCES entities(entity_id)"), ("source", "T", "NOT NULL"), ("ext_id", "T", "NOT NULL"), ("url", "T", ""),
      ("as_of", "T", ""), ("fetched_at", "T", "NOT NULL"), ("name", "T", ""), ("attributes", "J", "NOT NULL"), ("snapshot", "J", "")],
     ["PRIMARY KEY (entity_id, source, ext_id)"], []),
    ("ignore_surfaces", "User-declared noise (decision action noise). Injected into prompts; validation rejects facts about them.",
     [("surface_norm", "T", "PRIMARY KEY"), ("surface", "T", "NOT NULL"), ("decision_id", "T", "NOT NULL"), ("created_at", "T", "NOT NULL")], [], []),
    ("decisions", "APPEND-ONLY event log of registry decisions (alias, new_entity, noise, merge, retype, confirm, dismiss_claim, restore_claim, revert). "
     "seq orders replay. Only `state` and `reverted_by` may change (state machine: active -> reverted | contradicted).",
     [("decision_id", "T", "PRIMARY KEY"), ("seq", "I", "NOT NULL UNIQUE"), ("action", "T", "NOT NULL"),
      ("state", "T", "NOT NULL CHECK (state IN ('active','reverted','contradicted'))"), ("body", "J", "NOT NULL"),
      ("provenance", "J", "NOT NULL"), ("effects", "J", "NOT NULL"), ("created_at", "T", "NOT NULL"), ("reverted_by", "T", "")], [],
     [("ix_decisions_action", ["action", "state"], False, None)]),
    ("facts", "Confirmed claims. APPEND-ONLY (trigger). fact_id = 'fct_' + 24 hex sha256(claim + source + mode + valid_from); claim_key = 'clm_' + 24 hex sha256(claim). "
     "Truth is computed at query time by the fold; nothing here is 'current'.",
     [("fact_id", "T", "PRIMARY KEY"), ("claim_key", "T", "NOT NULL"), ("slot_key", "T", "NOT NULL"),
      ("subject", "T", "NOT NULL REFERENCES entities(entity_id)"), ("predicate", "T", "NOT NULL"), ("qualifiers", "J", "NOT NULL"),
      ("object_kind", "T", "NOT NULL CHECK (object_kind IN ('entity','value','date'))"), ("object_entity_id", "T", "REFERENCES entities(entity_id)"),
      ("object_text", "T", ""), ("valid_from", "T", ""), ("valid_to", "T", ""), ("observed_at", "T", "NOT NULL"), ("ingested_at", "T", "NOT NULL"),
      ("assertion_mode", "T", "NOT NULL CHECK (assertion_mode IN ('FORWARD_DECISION','OBSERVATION','BACKGROUND_RESTATEMENT','HEDGED','CONDITIONAL','RETRACTION'))"),
      ("time_resolution", "T", "NOT NULL CHECK (time_resolution IN ('EXPLICIT_DATE','RELATIVE_RESOLVED','DEFAULTED_TO_OBSERVED','UNKNOWN'))"),
      ("fidelity", "T", "NOT NULL CHECK (fidelity IN ('DESIGN_DOC','RAW_TRANSCRIPT','STT_SUMMARY','DERIVED'))"),
      ("doc_id", "T", "NOT NULL"), ("revision", "I", "NOT NULL"), ("spans", "J", "NOT NULL"), ("extractor", "T", "NOT NULL"),
      ("ontology_version", "I", "NOT NULL CHECK (ontology_version >= 1)"), ("flags", "J", "NOT NULL"),
      ("supersedes", "T", "NOT NULL DEFAULT 'none'"), ("date_basis", "J", ""), ("date_confidence", "T", ""), ("derived_from", "J", "")],
     ["FOREIGN KEY (doc_id, revision) REFERENCES document_revisions(doc_id, revision)",
      "CHECK ((object_kind = 'entity' AND object_entity_id IS NOT NULL) OR (object_kind <> 'entity' AND object_text IS NOT NULL))",
      "CHECK (time_resolution <> 'UNKNOWN' OR valid_from IS NULL)"],
     [("ix_facts_slot", ["slot_key", "valid_from"], False, None), ("ix_facts_claim", ["claim_key"], False, None),
      ("ix_facts_object", ["predicate", "object_entity_id"], False, "object_entity_id IS NOT NULL"),
      ("ix_facts_subject", ["subject", "predicate"], False, None), ("ix_facts_doc", ["doc_id"], False, None),
      ("ix_facts_observed", ["observed_at"], False, None)]),
    ("fact_loose_links", "Fuzzy binds accepted with a flag (soft links); answers built on a fact carry them.",
     [("fact_id", "T", "NOT NULL REFERENCES facts(fact_id)"), ("surface", "T", "NOT NULL"), ("entity_id", "T", "NOT NULL REFERENCES entities(entity_id)"),
      ("confidence", "R", "NOT NULL CHECK (confidence >= 0 AND confidence <= 1)"), ("created_at", "T", "NOT NULL")],
     ["PRIMARY KEY (fact_id, surface)"], []),
    ("staged_facts", "Unconfirmed claims (unresolved endpoint or type conflict). Never read by the fold. status: open -> promoted | rejected.",
     [("staged_fact_id", "T", "PRIMARY KEY"), ("claim_key", "T", "NOT NULL"), ("slot_key", "T", "NOT NULL"), ("predicate", "T", "NOT NULL"),
      ("qualifiers", "J", "NOT NULL"), ("subject_surface", "T", "NOT NULL"), ("subject_entity_id", "T", "REFERENCES entities(entity_id)"),
      ("subject_type_guess", "T", "NOT NULL"), ("object_kind", "T", "NOT NULL CHECK (object_kind IN ('entity','value','date'))"),
      ("object_surface", "T", ""), ("object_entity_id", "T", "REFERENCES entities(entity_id)"), ("object_type_guess", "T", ""),
      ("object_text", "T", ""), ("object_raw", "T", ""), ("valid_from", "T", ""), ("observed_at", "T", "NOT NULL"), ("ingested_at", "T", "NOT NULL"),
      ("assertion_mode", "T", "NOT NULL"), ("time_resolution", "T", "NOT NULL"), ("fidelity", "T", "NOT NULL"), ("doc_id", "T", "NOT NULL"),
      ("revision", "I", "NOT NULL"), ("quote", "T", "NOT NULL"), ("extractor", "T", "NOT NULL"), ("supersedes", "T", "NOT NULL DEFAULT 'none'"),
      ("date_basis", "J", ""), ("date_confidence", "T", ""),
      ("status", "T", "NOT NULL CHECK (status IN ('open','promoted','rejected'))"),
      ("reason", "T", "NOT NULL CHECK (reason IN ('unresolved_endpoint','type_conflict','date_unresolved','held'))"),
      ("reason_detail", "T", ""), ("flags", "J", "NOT NULL"),
      ("queue_only", "Bo", "NOT NULL"), ("promoted_fact_id", "T", "REFERENCES facts(fact_id)")],
     ["FOREIGN KEY (doc_id, revision) REFERENCES document_revisions(doc_id, revision)"],
     [("ix_staged_status", ["status"], False, None), ("ix_staged_claim", ["claim_key"], False, None),
      ("ix_staged_subject", ["subject_surface"], False, None)]),
    ("claim_dismissals", "Projection of dismiss_claim/restore_claim decisions: a claim is dismissed while a row with restored_by IS NULL exists. "
     "Claim-keyed, so a re-extraction of the same claim inherits the dismissal.",
     [("claim_key", "T", "NOT NULL"), ("decision_id", "T", "NOT NULL REFERENCES decisions(decision_id)"), ("reason", "T", "NOT NULL"),
      ("restored_by", "T", "")], ["PRIMARY KEY (claim_key, decision_id)"], [("ix_dismissals_claim", ["claim_key"], False, None)]),
    ("commitments", "Action/decision/blocker/milestone/event/risk records. Owner and subject may be unresolved surfaces (open world).",
     [("commitment_id", "T", "PRIMARY KEY"), ("kind", "T", "NOT NULL"), ("text", "T", "NOT NULL"), ("owner_surface", "T", ""),
      ("owner_entity_id", "T", "REFERENCES entities(entity_id)"), ("owner_type_guess", "T", ""), ("subject_surface", "T", ""),
      ("subject_entity_id", "T", "REFERENCES entities(entity_id)"), ("subject_type_guess", "T", ""), ("due", "T", ""), ("due_end", "T", ""),
      ("due_raw", "T", ""), ("due_confidence", "T", ""), ("date_basis", "J", ""), ("status", "T", "NOT NULL"), ("doc_id", "T", "NOT NULL"),
      ("revision", "I", "NOT NULL"), ("observed_at", "T", "NOT NULL"), ("quote", "T", "NOT NULL"), ("extractor", "T", "NOT NULL"),
      ("flags", "J", "NOT NULL"), ("owner_fixed_by", "T", "CHECK (owner_fixed_by IS NULL OR owner_fixed_by IN ('layout'))"),
      ("owner_provenance", "J", ""), ("stated_by", "T", ""), ("stated_at", "T", ""),
      ("project_entity_id", "T", "REFERENCES entities(entity_id)"), ("project_basis", "T", "")],
     ["FOREIGN KEY (doc_id, revision) REFERENCES document_revisions(doc_id, revision)"],
     [("ix_commitments_owner", ["owner_entity_id"], False, None), ("ix_commitments_doc", ["doc_id"], False, None),
      ("ix_commitments_due", ["due"], False, None), ("ix_commitments_project", ["project_entity_id"], False, None)]),
    ("row_withdrawals", "Rows (facts are APPEND-ONLY, so the mark lives here) whose quote the CURRENT revision of their document no longer holds: withdrawn_in_revision = the first "
     "revision of the trailing run without the quote (docs/DOCUMENT_REVISIONS.md section 5). Hidden from retrieval by default (include_history shows them); the fold still reads "
     "them. Recomputed when a revision is put and after every apply; a row whose quote is back loses its mark.",
     [("row_kind", "T", "NOT NULL CHECK (row_kind IN ('fact','staged','commitment'))"), ("row_id", "T", "NOT NULL"), ("doc_id", "T", "NOT NULL REFERENCES documents(doc_id)"),
      ("withdrawn_in_revision", "I", "NOT NULL CHECK (withdrawn_in_revision >= 2)")], ["PRIMARY KEY (row_kind, row_id)"],
     [("ix_row_withdrawals_doc", ["doc_id"], False, None)]),
    ("term_evidence", "Terms documents define or use; evidence for review and auto-promotion. Never promotes by itself.",
     [("term_id", "T", "PRIMARY KEY"), ("term_norm", "T", "NOT NULL"), ("surface", "T", "NOT NULL"), ("kind_guess", "T", "NOT NULL"), ("definition", "T", ""),
      ("definition_form", "T", "NOT NULL CHECK (definition_form IN ('explicit','inferred'))"), ("expansion", "T", ""), ("quote", "T", ""),
      ("doc_id", "T", "NOT NULL REFERENCES documents(doc_id)"), ("chunk_id", "T", "REFERENCES chunks(chunk_id)")], [],
     [("ix_terms_norm", ["term_norm"], False, None)]),
    ("surface_mentions", "Ledger of unresolved surfaces per document (staged endpoints, unresolved_mentions, unresolved owners). "
     "Source of clarification groups; groups themselves are computed at read time, never stored.",
     [("doc_id", "T", "NOT NULL REFERENCES documents(doc_id)"), ("surface_norm", "T", "NOT NULL"), ("surface", "T", "NOT NULL"),
      ("type_guess", "T", "NOT NULL"), ("origin", "T", "NOT NULL CHECK (origin IN ('staged_fact','commitment','mention'))"),
      ("created_at", "T", "NOT NULL")], ["PRIMARY KEY (doc_id, surface_norm, origin)"], [("ix_mentions_surface", ["surface_norm"], False, None)]),
    ("work_items", "Units of model work. work_item_id = 'wi_' + 16 hex sha256(kind, subject ids, template@version, state_digest): "
     "deterministic, so replanning an unchanged document inserts nothing.",
     [("work_item_id", "T", "PRIMARY KEY"),
      ("kind", "T", "NOT NULL CHECK (kind IN ('categorize_document','extract_chunk','review_chunk','extract_relations','extract_links','lookup','clarify_group','derive'))"),
      ("state", "T", "NOT NULL CHECK (state IN ('pending','blocked','leased','submitted','needs_attention','cancelled','superseded'))"),
      ("template_id", "T", "NOT NULL"), ("template_version", "I", "NOT NULL"), ("response_schema_id", "T", "NOT NULL"),
      ("response_schema_version", "I", "NOT NULL"), ("inputs", "J", "NOT NULL"), ("priority", "I", "NOT NULL DEFAULT 50"),
      ("attempts", "I", "NOT NULL DEFAULT 0"), ("max_attempts", "I", "NOT NULL"), ("depends_on", "J", "NOT NULL DEFAULT '[]'"), ("doc_id", "T", "REFERENCES documents(doc_id)"),
      ("state_digest", "T", "NOT NULL"), ("created_at", "T", "NOT NULL"), ("updated_at", "T", "NOT NULL")], [],
     [("ix_work_items_pick", ["state", "kind", "priority"], False, None), ("ix_work_items_doc", ["doc_id"], False, None)]),
    ("leases", "At most ONE active lease per work item (partial unique index). A lease lapses when expires_at passes without heartbeat.",
     [("lease_id", "T", "PRIMARY KEY"), ("work_item_id", "T", "NOT NULL REFERENCES work_items(work_item_id)"), ("worker_id", "T", "NOT NULL"),
      ("worker_kind", "T", "NOT NULL"), ("acquired_at", "T", "NOT NULL"), ("expires_at", "T", "NOT NULL"), ("heartbeat_at", "T", ""),
      ("extensions", "I", "NOT NULL DEFAULT 0"), ("released_at", "T", ""),
      ("release_reason", "T", "CHECK (release_reason IS NULL OR release_reason IN ('submitted','expired','cannot_do','too_large','privacy_block','error','cancelled_by_user','attempts_exhausted'))")], [],
     [("ux_leases_active", ["work_item_id"], True, "released_at IS NULL"), ("ix_leases_expiry", ["expires_at"], False, "released_at IS NULL")]),
    ("work_item_responses", "Every submission (accepted or not) with its issues, for audit and learning loops. Pruned by retention.keep_responses_days. "
     "guide_version/guide_held/submitted_at give the per-step answered_at and guide; tasks.redo sets reopened_at (the answer stays as history, "
     "later answers stay, documents.reconcile_stale is set). step_token is computed (hash of doc, step, content digest, number of accepted steps), not stored.",
     [("response_id", "T", "PRIMARY KEY"), ("work_item_id", "T", "NOT NULL REFERENCES work_items(work_item_id)"), ("attempt", "I", "NOT NULL"),
      ("worker_id", "T", "NOT NULL"), ("accepted", "Bo", "NOT NULL"), ("response", "J", "NOT NULL"), ("issues", "J", "NOT NULL"), ("submitted_at", "T", "NOT NULL"),
      ("guide_version", "T", ""), ("guide_held", "Bo", "NOT NULL"), ("reopened_at", "T", ""), ("reopen_reason", "T", "")],
     ["UNIQUE (work_item_id, attempt)"], [("ix_responses_item", ["work_item_id", "submitted_at"], False, None)]),
    ("lookup_requests", "Outside-source queue: request_id = 'lkq_' + 16 hex sha256(source, canonical request); asking twice is idempotent.",
     [("request_id", "T", "PRIMARY KEY"), ("source", "T", "NOT NULL"), ("op", "T", "NOT NULL"), ("request", "J", "NOT NULL"),
      ("work_item_id", "T", "REFERENCES work_items(work_item_id)"), ("created_at", "T", "NOT NULL")], [], [("ix_lookup_source", ["source"], False, None)]),
    ("lookup_responses", "Answers; the latest per request wins; stale past the source ttl (the request is re-queued).",
     [("request_id", "T", "NOT NULL REFERENCES lookup_requests(request_id)"), ("response", "J", "NOT NULL"), ("answered_at", "T", "NOT NULL")],
     ["PRIMARY KEY (request_id, answered_at)"], []),
    ("idempotency_keys", "Replay table for mutating operations. A key seen with a different request_sha256 fails IDEMPOTENCY_MISMATCH.",
     [("idempotency_key", "T", "NOT NULL"), ("operation", "T", "NOT NULL"), ("request_sha256", "T", "NOT NULL"), ("result", "J", "NOT NULL"),
      ("created_at", "T", "NOT NULL")], ["PRIMARY KEY (operation, idempotency_key)"], [("ix_idem_created", ["created_at"], False, None)]),
    ("audit_log", "APPEND-ONLY (trigger). seq is gapless and monotone. Never holds document text or lookup bodies.",
     [("seq", "I", "PRIMARY KEY"), ("audit_id", "T", "NOT NULL UNIQUE"), ("at", "T", "NOT NULL"), ("type", "T", "NOT NULL"), ("actor", "J", ""),
      ("operation", "T", ""), ("idempotency_key", "T", ""), ("summary", "T", "NOT NULL"), ("detail", "J", "NOT NULL")], [],
     [("ix_audit_type", ["type", "seq"], False, None)]),
]

HEADER = """-- TKS logical storage schema, {engine}. GENERATED by spec/tools/gen_ddl.py (edit the definitions, not this file).
--
-- Portability contract: the same tables, columns and invariants exist on SQLite and Postgres. JSON is {json} here.
-- Timestamps/dates are TEXT (RFC 3339 'Z' / ISO date) on both engines. Ids are application-generated; there are no
-- sequences/serials/defaults that read a clock. Booleans are INTEGER 0/1. Engine-specific syntax appears only in this file:
-- {specific}.
--
-- Migration policy: forward-only, transactional, numbered. Each migration is recorded in schema_migrations(version,
-- description, checksum, applied_at) in the same transaction as the change. `workspace.migrate` takes a backup first
-- ({backup}). Additive changes (new nullable column, new table, new index) are minor; dropping or retyping a column needs a
-- new storage_schema_version and a data-rewriting migration. A binary never writes to a workspace with a newer version.
--
-- Numbered migrations: 1 = baseline (the guarded columns of the early proof of concept); 2 = EAGER SCHEMA: commitments (including
-- flags, due_end, due_confidence), term_evidence, entity_external_refs and their indexes exist in every database from its creation
-- (they used to appear on first use, so the schema depended on the data). 3 = commitments.stated_by, commitments.stated_at (nullable text:
-- the author surface and the date of the correspondence block a record's quote lies in; NULL = not set). 6 = commitments.project_entity_id,
-- commitments.project_basis (nullable: the Project a record is about, named by where it stands in its document, tks.record_project; a derived
-- value every apply recomputes). A migration creates what is missing and never touches
-- rows: the logical state (`statedump`) is identical before and after. Nothing is created lazily.
--
-- Invariants (enforced by the application and, where possible, here):
--  I1 facts, audit_log are append-only (triggers). decisions change only `state`/`reverted_by`.
--  I2 every fact/staged fact/commitment references the exact document revision it came from.
--  I3 entity_aliases.alias_norm is unique: one surface binds at most one entity.
--  I4 at most one active lease per work item.
--  I5 a fact with time_resolution UNKNOWN has no valid_from (it can never win a slot).
--  I6 registry tables (entities, entity_aliases, ignore_surfaces, claim_dismissals) are projections of `decisions`;
--     replaying decisions in seq order into empty tables reproduces them exactly (workspace.verify event_replay).
--  I7 no table stores 'current truth'; the fold runs at query time over facts minus dismissed claims minus deleted documents.
--
-- Idempotent inserts: the portable form is  INSERT ... ON CONFLICT (<key columns>) DO NOTHING  (SQLite >= 3.24, Postgres).
-- INSERT OR IGNORE / INSERT OR REPLACE are NOT used: OR IGNORE also swallows CHECK, NOT NULL and foreign-key violations and
-- would hide bad data. A constraint violation other than the named conflict must surface as an error to the caller.
"""


def col_sql(engine, name, typ, cons):
    t = {"T": "TEXT", "I": "BIGINT" if engine == "postgres" else "INTEGER", "R": "DOUBLE PRECISION" if engine == "postgres" else "REAL",
         "J": "JSONB" if engine == "postgres" else "TEXT", "Bo": "INTEGER"}[typ]
    extra = " CHECK (%s IN (0,1))" % name if typ == "Bo" else ""
    if typ == "J" and engine == "sqlite":
        extra += " CHECK (%s IS NULL OR json_valid(%s))" % (name, name)
    return f"  {name} {t}{(' ' + cons) if cons else ''}{extra}"


def render(engine):
    out = [HEADER.format(
        engine=engine, json="TEXT (validated with json_valid)" if engine == "sqlite" else "JSONB",
        specific=("json_valid(), PRAGMA" if engine == "sqlite" else "JSONB, plpgsql trigger functions"),
        backup=("copy of the database file" if engine == "sqlite" else "a pg_dump reference or snapshot id"))]
    if engine == "sqlite":
        out.append("PRAGMA foreign_keys = ON;\nPRAGMA journal_mode = WAL;\n")
    for name, comment, cols, cons, idx in TABLES:
        out.append("-- " + comment.replace("\n", "\n-- "))
        body = [col_sql(engine, c, t, k) for c, t, k in cols] + [f"  {c}" for c in cons]
        out.append(f"CREATE TABLE IF NOT EXISTS {name} (\n" + ",\n".join(body) + "\n);")
        for iname, icols, uniq, where in idx:
            out.append(f"CREATE {'UNIQUE ' if uniq else ''}INDEX IF NOT EXISTS {iname} ON {name}({', '.join(icols)})"
                       + (f" WHERE {where}" if where else "") + ";")
        out.append("")
    for tbl in ("facts", "audit_log"):
        if engine == "sqlite":
            for ev in ("UPDATE", "DELETE"):
                out.append(f"CREATE TRIGGER IF NOT EXISTS trg_{tbl}_no_{ev.lower()} BEFORE {ev} ON {tbl}\n"
                           f"BEGIN SELECT RAISE(ABORT, '{tbl} is append-only'); END;")
        else:
            out.append(f"CREATE OR REPLACE FUNCTION tks_{tbl}_immutable() RETURNS trigger AS $$\n"
                       f"BEGIN RAISE EXCEPTION '{tbl} is append-only'; END; $$ LANGUAGE plpgsql;\n"
                       f"DROP TRIGGER IF EXISTS trg_{tbl}_immutable ON {tbl};\n"
                       f"CREATE TRIGGER trg_{tbl}_immutable BEFORE UPDATE OR DELETE ON {tbl}\n"
                       f"FOR EACH ROW EXECUTE FUNCTION tks_{tbl}_immutable();")
    out.append("\nINSERT INTO schema_migrations(version, description, checksum, applied_at)\n"
               "VALUES (1, 'initial schema', 'sha256:initial', '1970-01-01T00:00:00Z')\n"
               "ON CONFLICT (version) DO NOTHING;")
    out.append("\n-- Derived, rebuildable data (NOT part of the contract; never exported): auto-promotion scan evidence and document ledgers\n"
               "-- live in tables prefixed derived_ and may be dropped at any time; `auto.run --full` recomputes them.\n")
    return "\n".join(out)


def run(spec: Path):
    (spec / "ddl").mkdir(exist_ok=True)
    (spec / "ddl" / "sqlite.sql").write_text(render("sqlite"))
    (spec / "ddl" / "postgres.sql").write_text(render("postgres"))
    print(f"ddl tables={len(TABLES)}")
