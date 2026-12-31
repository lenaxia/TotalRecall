"""Object schemas, part 1: workspace, document, chunk, entity, provenance, error plumbing."""
from lib import *
from defs_common import *

common("DocStage", E("unplanned", "categorized", "extracted", "reviewed", "reconciled"), "extracted", [("not_in_enum", "half")])
AUDIT_TYPES = ["workspace_created", "workspace_migrated", "document_put", "document_deleted", "document_flagged",
               "work_item_planned", "work_item_leased", "work_item_submitted", "work_item_rejected",
               "work_item_released", "work_item_reopened", "lease_expired", "reconcile_run", "decision_applied", "decision_reverted",
               "claim_dismissed", "claim_restored", "entity_created", "entity_retyped", "auto_run", "source_lookup",
               "source_answer", "export", "import"]
common("AuditType", E(*AUDIT_TYPES, ext=True), "document_put", [("not_in_enum", "something_happened")])
common("OperationId", S(3, 60, r"^[a-z_]+\.[a-z_]+$"), "documents.put", [("bad_shape", "documentsPut")])
common("ErrorCode", S(3, 48, r"^[A-Z][A-Z0-9_]{2,47}$", None, "member of spec/errors.json"), "INVALID_REQUEST",
       [("lower_case", "invalid_request")])

# ---- ActorRef / Receipt ---------------------------------------------------------------------------------
schema("ActorRef", O({"kind?": C("ClientKind"), "id": S(1, 128), "on_behalf_of?": nul(S(1, 128))},
                     "who performs a call (audit only; not authentication); kind and on_behalf_of are optional, and a request may "
                     "send the id alone as a string (D25)"),
       ACTOR, [("bad_kind", {**ACTOR, "kind": "robot"})])
schema("Receipt", O({"idempotency_key": C("IdempotencyKey"), "replayed": B, "audit_id": C("AuditId"), "at": C("Timestamp"),
                     "actor?": {"$ref": "ActorRef.json", "description": "who the effect was recorded for (the first call's actor, also "
                                                                       "on a replay); present when that call named one (D25)"}},
                    "returned by every mutating operation"),
       {"idempotency_key": IDEM, "replayed": False, "audit_id": AUD, "at": T0})

# ---- Provenance -----------------------------------------------------------------------------------------
schema("Evidence", O({"kind": E("quote", "source_record", "rule_match", "decision"), "doc_id": nul(C("DocId")),
                      "chunk_id": nul(C("ChunkId")), "quote": nul(C("Quote")), "span": nul(A(I(0), 2, 2)),
                      "source": nul(C("Slug")), "ext_id": nul(S(1, 200)), "url": nul(S(1, 2000, None, "uri")),
                      "pattern": nul(S(1, 100))}, "one piece of evidence behind a decision or derived item"),
       {"kind": "quote", "doc_id": DOC, "chunk_id": CHK, "quote": "Priya now owns the sync engine.", "span": [120, 152],
        "source": None, "ext_id": None, "url": None, "pattern": None},
       [("bad_kind", {"kind": "rumour", "doc_id": None, "chunk_id": None, "quote": None, "span": None, "source": None,
                      "ext_id": None, "url": None, "pattern": None})])
PROV_HUMAN = {"actor_kind": "human", "actor_id": "jvalden", "basis": "human_stated", "rule": None, "confidence": None,
              "evidence": [], "decided_at": T0, "reversible": True, "reverted_by": None}
PROV_AUTO = {"actor_kind": "auto", "actor_id": None, "basis": "rule_match", "rule": "explicit_definition_two_docs",
             "confidence": 0.93, "evidence": [SCHEMAS["Evidence"]["valid"]], "decided_at": T0, "reversible": True,
             "reverted_by": None}
schema("Provenance", O({"actor_kind": C("ProvenanceActorKind"), "actor_id": nul(S(1, 128)), "basis": C("DecisionBasis"),
                        "rule": nul(S(1, 100)), "confidence": nul(C("Confidence")), "evidence": A(R("Evidence"), 20),
                        "decided_at": C("Timestamp"), "reversible": B, "reverted_by": nul(C("DecisionId"))},
                       "who or what decided, on what basis, and whether it can be undone"),
       PROV_HUMAN, [("confidence_out_of_range", {**PROV_AUTO, "confidence": 1.4}),
                    ("human_with_rule_basis", {**PROV_HUMAN, "actor_kind": "human", "basis": "bogus"})])

# ---- Workspace ----------------------------------------------------------------------------------------------
schema("WorkspaceLocation", U(O({"backend": K("sqlite"), "path": S(1, 1024)}),
                              O({"backend": K("postgres"), "url_ref": C("Slug")},
                                desc="url_ref names a secret the host resolves; never a literal URL with a password")),
       {"backend": "sqlite", "path": "/home/user/tks/personal.db"},
       [("postgres_with_literal_url", {"backend": "postgres", "url": "postgres://u:p@host/db"}),
        ("unknown_backend", {"backend": "mysql", "path": "x"})])
SRC = {"name": "people", "kind": "people_directory", "transport": "queue", "ops": ["resolve", "scope"],
       "trust": "authoritative", "ttl_seconds": 86400, "enabled": True,
       "privacy": {"send_context": "surface_only", "allow_flags_exclude": ["possible_hr"], "max_context_chars": 500}}
schema("SourceConfig", O({"name": C("Slug"), "kind": C("SourceKind"), "transport": C("SourceTransport"),
                          "ops": A(C("LookupOp"), 4, 1, True), "trust": C("Trust"), "ttl_seconds": I(0, 31536000),
                          "enabled": B,
                          "privacy": O({"send_context": C("SendContext"), "allow_flags_exclude": A(C("DocFlag"), 8, 0, True),
                                        "max_context_chars": I(0, 5000)})},
                         "one configured outside source; never contains credentials"),
       SRC, [("inline_secret", {**SRC, "api_key": "sk-123"}), ("no_ops", {**SRC, "ops": []})])
POL = {"privacy": {"blocked_flags": ["possible_hr"], "max_context_chars": 500, "keep_text": True},
       "auto_promotion": {"enabled": True, "min_confidence_alias": 0.85, "min_confidence_entity": 0.9,
                          "min_agreeing_documents": 2, "consult_sources": True, "max_source_groups": None},
       "derive": True,
       "agent_answers": "queue_for_human",
       "lease": {"default_seconds": 1800, "max_attempts": 3, "independent_review": True},
       "retention": {"keep_responses_days": 90, "idempotency_days": 7}, "sources": [SRC]}
schema("WorkspacePolicies", O({"privacy": O({"blocked_flags": A(C("DocFlag"), 8, 0, True), "max_context_chars": I(0, 5000),
                                             "keep_text": B}),
                               "auto_promotion": O({"enabled": B, "min_confidence_alias": C("Confidence"),
                                                    "min_confidence_entity": C("Confidence"),
                                                    "min_agreeing_documents": I(1, 10), "consult_sources": B,
                                                    "max_source_groups": nul(I(1, 100000))}),
                               "derive": B,
                               "agent_answers": E("queue_for_human", "allow", "deny"),
                               "lease": O({"default_seconds": I(30, 3600), "max_attempts": I(1, 10),
                                           "independent_review": B}),
                               "retention": O({"keep_responses_days": I(0, 3650), "idempotency_days": I(1, 365)}),
                               "sources": A(R("SourceConfig"), 50)},
                              "every policy the core consults; there is no other configuration. Defaults: lease 1800 s / 3 attempts / independent review, responses kept 90 days, idempotency keys replay for 7 days. derive: rule-based derivation inside tasks.reconcile; auto_promotion.consult_sources: auto.run may use cached source answers"),
       POL, [("auto_threshold_above_one", {**POL, "auto_promotion": {**POL["auto_promotion"], "min_confidence_alias": 2}}),
             ("unknown_agent_policy", {**POL, "agent_answers": "whatever"})])
WS_OBJ = {"workspace_id": WS, "name": "personal", "location": {"backend": "sqlite", "path": "/home/user/tks/personal.db"},
          "policies": POL, "spec_version": "1.0.0-draft.1", "storage_schema_version": 1, "ontology_version": 3,
          "created_at": T0, "read_only": False}
schema("Workspace", O({"workspace_id": C("WorkspaceId"), "name": S(1, 100), "location": R("WorkspaceLocation"),
                       "policies": R("WorkspacePolicies"), "spec_version": S(1, 40, r"^\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?$"),
                       "storage_schema_version": I(1), "ontology_version": I(1), "created_at": C("Timestamp"),
                       "read_only": B}, "the explicit handle that replaces all ambient configuration"),
       WS_OBJ, [("bad_spec_version", {**WS_OBJ, "spec_version": "one"})])

# ---- Documents -------------------------------------------------------------------------------------------------
MANIFEST = {"doc_id": DOC, "external_key": "notes/2026-12-01-planning.md", "fidelity": "STT_SUMMARY",
            "category_type": "meeting_notes", "date": "2026-12-01", "created": "2026-12-01", "modified": "2026-12-02",
            "edit_dates": ["2026-12-01", "2026-12-02"], "age": "recent", "flags": [], "state": "active", "revision": 1,
            "content_sha256": SHA, "byte_length": 2048}
MANIFEST_PROPS = {"doc_id": C("DocId"), "external_key": S(1, 512), "fidelity": C("Fidelity"),
                  "category_type": nul(C("CategoryType")), "date": C("IsoDate"), "created": nul(C("IsoDate")),
                  "modified": nul(C("IsoDate")), "edit_dates": A(C("IsoDate"), 366), "age": C("DocAge"),
                  "flags": A(C("DocFlag"), 8, 0, True), "state": C("DocState"), "revision": I(1),
                  "content_sha256": C("Sha256"), "byte_length": I(0, 1048576)}
MANIFEST_EXTRA = {"title?": nul(S(1, 300)), "source_type?": nul(S(1, 60)), "possible_hr?": B, "date_basis?": nul(S(1, 60)),
                  "commitments_stated_by?": C("Count"),
                  "counts?": O({"facts": C("Count"), "staged": C("Count"), "commitments": C("Count")})}
schema("ManifestEntry", O({**MANIFEST_PROPS, **MANIFEST_EXTRA},
                          "list-sized projection of a Document; title, source_type, possible_hr and counts (facts / staged facts / "
                          "commitments extracted from it) are what a caller needs to find a document without knowing its id"), MANIFEST,
       [("bad_age", {**MANIFEST, "age": "ancient"}), ("duplicate_flags", {**MANIFEST, "flags": ["draft", "draft"]}),
        ("counts_negative", {**MANIFEST, "counts": {"facts": -1, "staged": 0, "commitments": 0}}),
        ("stated_by_count_negative", {**MANIFEST, "commitments_stated_by": -1})],
       extra_valid=[("addressing", {**MANIFEST, "title": "Planning sync", "source_type": "meeting-summary", "possible_hr": False,
                                    "date_basis": "date", "counts": {"facts": 2, "staged": 1, "commitments": 4}}),
                    ("with_stated_by", {**MANIFEST, "counts": {"facts": 2, "staged": 1, "commitments": 4}, "commitments_stated_by": 3})])
# ---- document revisions (docs/DOCUMENT_REVISIONS.md) ----------------------------------------------------------------------
CHUNK_DIFF = {"new": 0, "changed": 1, "unchanged": 4, "removed": 0, "total": 5}
schema("RevisionDiff", O({"revision": I(1), "previous_revision": nul(I(1)), "unchanged": B, "text_sha256": C("Sha256"),
                          "chunks?": O({"new": C("Count"), "changed": C("Count"), "unchanged": C("Count"), "removed": C("Count"), "total": C("Count")}),
                          "state_seeded?": B, "answers_reused?": C("Count"), "warnings": A(E("anchor_date_before_previous_revision"), 5, 0, True)},
                         "what documents.put did with a document that has (or just got) a revision >= 2: `unchanged` true = the put was a no-op (same normalised text); "
                         "`chunks` = the chunk diff against the previous revision (unchanged chunks reuse their answers); present only for such documents"),
       {"revision": 2, "previous_revision": 1, "unchanged": False, "text_sha256": SHA, "chunks": CHUNK_DIFF, "state_seeded": True, "answers_reused": 12,
        "warnings": []},
       [("chunks_negative", {"revision": 2, "previous_revision": 1, "unchanged": False, "text_sha256": SHA, "chunks": {**CHUNK_DIFF, "new": -1}, "warnings": []}),
        ("warning_unknown", {"revision": 2, "previous_revision": 1, "unchanged": False, "text_sha256": SHA, "warnings": ["spicy"]})],
       extra_valid=[("noop", {"revision": 2, "previous_revision": 1, "unchanged": True, "text_sha256": SHA, "warnings": []})])
REVISION_1 = {"revision": 1, "text_sha256": SHA, "raw_sha256": SHA, "anchor_date": "2026-12-01", "ingested_at": T0, "supersedes_revision": None, "chars": 31,
              "current": False}
REVISION_2 = {"revision": 2, "text_sha256": "b" * 64, "raw_sha256": "b" * 64, "anchor_date": "2026-12-09", "ingested_at": T0, "supersedes_revision": 1, "chars": 44,
              "current": True, "chunks": {"new": 0, "changed": 1, "unchanged": 1, "total": 2}}
schema("DocumentRevision", O({"revision": I(1), "text_sha256": C("Sha256"), "raw_sha256": C("Sha256"), "anchor_date": C("IsoDate"),
                              "ingested_at": C("Timestamp"), "supersedes_revision": nul(I(1)), "chars": C("Count"), "current": B,
                              "chunks?": O({"new": C("Count"), "changed": C("Count"), "unchanged": C("Count"), "total": C("Count")}),
                              "text?": nul(S(0, 1048576))},
                             "one revision of a document. text_sha256 = sha256 of the NFC, whitespace-collapsed text (two texts that differ only in whitespace are one "
                             "revision); raw_sha256 = sha256 of the newline-normalised UTF-8 bytes; anchor_date = the `date` of the put that created it (relative dates "
                             "of that revision resolve against it); ingested_at is metadata (the workspace clock), never part of an id"),
       REVISION_1, [("revision_zero", {**REVISION_1, "revision": 0}), ("bad_hash", {**REVISION_1, "text_sha256": "xyz"})],
       extra_valid=[("second_revision", REVISION_2)])
DOCUMENT = {**MANIFEST, "title": "Planning sync", "media_type": "text/markdown", "chunk_count": 2, "stage": "extracted",
            "ingested_at": T0, "updated_at": T0}
schema("Document", O({**MANIFEST_PROPS, "title": nul(S(1, 300)), "media_type": C("MediaType"), "chunk_count": C("Count"),
                      "stage": C("DocStage"), "ingested_at": C("Timestamp"), "updated_at": C("Timestamp")},
                     "a source text; text itself is returned only on request (documents.get include_text)"),
       DOCUMENT, [("revision_zero", {**DOCUMENT, "revision": 0})])
LAYOUT_HINT = {"kind": "trailing_metadata", "confidence": 0.9,
               "evidence": ["Action Items | Owner | Due", "Draft the plan - Priya | Fri"],
               "instruction": "The owner and due date at the end of a line belong to the NEXT item line.", "span": [120, 380]}
schema("LayoutHint", O({"kind": C("LayoutKind"), "confidence": C("Confidence"), "evidence": A(S(1, 300), 20),
                        "instruction": S(1, 1000), "span": nul(A(C("Count"), 2, 2))},
                       "advisory text about how a chunk lays out items and owners (tks.layouts); appended to prompts, never rewrites the text"),
       LAYOUT_HINT, [("confidence_over_one", {**LAYOUT_HINT, "confidence": 1.5}), ("unknown_kind_type", {**LAYOUT_HINT, "kind": 7})])
CHUNK = {"chunk_id": CHK, "doc_id": DOC, "revision": 1, "index": 0, "kind": "prose", "start": 0, "end": 812,
         "own_start": 0, "context_header": "Planning sync > Decisions", "continued": False, "rows": None, "layout_hints": [LAYOUT_HINT]}
schema("Chunk", O({"chunk_id": C("ChunkId"), "doc_id": C("DocId"), "revision": I(1), "index": C("Count"),
                   "kind": C("ChunkKind"), "start": C("Count"), "end": C("Count"), "own_start": C("Count"),
                   "context_header": nul(S(1, 500)), "continued": B,
                   "rows": nul(A(O({"n": I(1), "start": C("Count"), "end": C("Count")}), 2000)),
                   "layout_hints": A(R("LayoutHint"), 10)},
                  "contiguous slice [start,end) of a document revision; own_start marks where new material begins"),
       CHUNK, [("negative_offset", {**CHUNK, "start": -1}), ("rows_not_list", {**CHUNK, "rows": "none"}), ("hint_confidence_bad", {**CHUNK, "layout_hints": [{**LAYOUT_HINT, "confidence": 2}]})])

# ---- Entities -------------------------------------------------------------------------------------------------
schema("ExternalRef", O({"entity_id": C("EntityId"), "source": C("Slug"), "ext_id": S(1, 200),
                         "url": nul(S(1, 2000, None, "uri")), "as_of": nul(C("Timestamp")), "fetched_at": C("Timestamp"),
                         "name": nul(S(1, 300)),
                         "attributes": {"type": "object", "maxProperties": 50, "x-reason":
                                        "source-defined attributes; scalar or list-of-scalar values only",
                                        "additionalProperties": {"anyOf": [S(0, 500), N(), B, A(S(0, 200), 50)]}}},
                        "link from an entity to a record in an outside source, with a drift snapshot"),
       {"entity_id": ENT_PRIYA, "source": "people", "ext_id": "pnair", "url": "https://directory.example/pnair",
        "as_of": T0, "fetched_at": T0, "name": "Priya Nair", "attributes": {"team": "platform", "level": 5}},
       [("nested_attribute", {"entity_id": ENT_PRIYA, "source": "people", "ext_id": "pnair", "url": None, "as_of": None,
                              "fetched_at": T0, "name": None, "attributes": {"team": {"x": 1}}})])
ENTITY = {"entity_id": ENT_PRIYA, "type": "Person", "name": "Priya Nair", "aliases": ["Priya", "pnair"],
          "definition": None, "external_refs": [SCHEMAS["ExternalRef"]["valid"]], "created_by": PROV_HUMAN,
          "created_at": T0, "updated_at": T0}
schema("Entity", O({"entity_id": C("EntityId"), "type": C("EntityType"), "name": S(1, 200),
                    "aliases": A(C("Surface"), 100, 0, True), "definition": nul(S(1, 1000)),
                    "external_refs": A(R("ExternalRef"), 20), "created_by": R("Provenance"),
                    "created_at": C("Timestamp"), "updated_at": C("Timestamp")},
                   "a Person, Team, Service, Project or Concept in the user's registry"),
       ENTITY, [("type_not_allowed", {**ENTITY, "type": "Place"}), ("bad_id", {**ENTITY, "entity_id": "priya"})])
schema("EntitySummary", O({"entity_id": C("EntityId"), "type": C("EntityType"), "name": S(1, 200),
                           "definition": nul(S(1, 1000))}, "entity reference with enough text to show a person"),
       {"entity_id": ENT_PRIYA, "type": "Person", "name": "Priya Nair", "definition": None},
       [("missing_name", {"entity_id": ENT_PRIYA, "type": "Person", "definition": None})])
schema("Alias", O({"entity_id": C("EntityId"), "alias": C("Surface"), "decision_id": nul(C("DecisionId")),
                   "created_at": C("Timestamp")}, "extra surface form of one entity"),
       {"entity_id": ENT_PRIYA, "alias": "Priya", "decision_id": DEC, "created_at": T0},
       [("empty_alias", {"entity_id": ENT_PRIYA, "alias": "", "decision_id": None, "created_at": T0})])

# ---- Validation plumbing -----------------------------------------------------------------------------------------
FIX = {"action": "choose", "allowed_values": ["uses", "owns", "reports_to", "member_of", "status", "target_date", "replaces", "part_of", "depends_on", "related_to"],
       "suggested_value": "owns", "instruction": "Use one of the allowed predicates; ownership changes use `owns`."}
schema("FixHint", O({"action": E("replace", "remove", "add", "choose", "requote", "retry_later", "none"),
                     "allowed_values": nul(A(S(0, 200), 100)), "suggested_value": nul(S(0, 500)),
                     "instruction": S(1, 400)}, "machine-readable repair instruction for an LLM caller"),
       FIX, [("unknown_action", {**FIX, "action": "pray"})])
ISSUE = {"path": "/facts/0/predicate", "code": "UNKNOWN_PREDICATE", "severity": "error",
         "message": "predicate 'likes' is not in the ontology", "fix": FIX}
schema("ValidationIssue", O({"path": C("JsonPointer"), "code": C("ErrorCode"), "severity": E("error", "warning"),
                             "message": S(1, 500), "fix": R("FixHint")},
                            "one problem in a submitted payload; path points into the payload"),
       ISSUE, [("lower_case_code", {**ISSUE, "code": "unknown_predicate"}), ("missing_fix", {k: v for k, v in ISSUE.items() if k != "fix"})])
DETAILS = {"work_item_id": None, "lease_id": None, "state": None, "expired_at": None, "held": None, "path": None, "current_step": None}
schema("ErrorDetails", O({"work_item_id": nul(C("WorkItemId")), "lease_id": nul(C("LeaseId")), "state": nul(C("WorkItemState")),
                          "expired_at": nul(C("Timestamp")), "held": nul(C("Count")), "path": nul(C("JsonPointer")),
                          "current_step": nul(C("StepKey"))},
                         "typed context of an error (never document text); a field is null when it does not apply"),
       DETAILS, [("free_text_detail", {**DETAILS, "message": "free text"}), ("state_unknown", {**DETAILS, "state": "dead"})],
       extra_valid=[("lease_expired", {**DETAILS, "work_item_id": WI, "lease_id": LSE, "state": "pending", "expired_at": T1}),
                    ("worker_limit", {**DETAILS, "held": 10})])
ERROR = {"code": "INVALID_REQUEST", "message": "the request does not satisfy the request schema", "retryable": False,
         "retry_after_seconds": None, "issues": [ISSUE], "docs": None, "details": None}
schema("Error", O({"code": C("ErrorCode"), "message": S(1, 500), "retryable": B, "retry_after_seconds": nul(I(0, 86400)),
                   "issues": A(R("ValidationIssue"), 200), "docs": nul(S(1, 2000, None, "uri")), "details": nul(R("ErrorDetails"))},
                  "the one error envelope used by SDK, HTTP and MCP"),
       ERROR, [("retry_after_negative", {**ERROR, "retry_after_seconds": -5}), ("details_free_form", {**ERROR, "details": {"anything": 1}})],
       extra_valid=[("lease_expired", {"code": "LEASE_EXPIRED", "message": "the lease lapsed at 2026-12-08T19:44:11Z; the item is back in the pool",
                                       "retryable": False, "retry_after_seconds": None, "issues": [], "docs": None,
                                       "details": {**DETAILS, "work_item_id": WI, "lease_id": LSE, "state": "pending", "expired_at": T1}}),
                    ("worker_limit", {"code": "WORKER_LIMIT", "message": "worker 'agent-a' already holds 10 leases", "retryable": True,
                                      "retry_after_seconds": 30, "issues": [], "docs": None, "details": {**DETAILS, "held": 10}})])
AUD_DETAIL = {"decision_id": None, "work_item_id": WI, "doc_id": DOC, "entity_id": None, "fact_id": None,
              "request_hash": None, "result_count": None, "cache_hit": None, "error_code": None}
AUDIT = {"audit_id": AUD, "seq": 42, "at": T0, "type": "work_item_submitted", "actor": ACTOR,
         "operation": "tasks.submit", "idempotency_key": IDEM, "summary": "extract_chunk accepted: 3 facts, 2 records",
         "detail": AUD_DETAIL}
schema("AuditEvent", O({"audit_id": C("AuditId"), "seq": I(1), "at": C("Timestamp"), "type": C("AuditType"),
                        "actor": nul(R("ActorRef")), "operation": nul(C("OperationId")),
                        "idempotency_key": nul(C("IdempotencyKey")), "summary": S(1, 300),
                        "detail": O({"decision_id": nul(C("DecisionId")), "work_item_id": nul(C("WorkItemId")),
                                     "doc_id": nul(C("DocId")), "entity_id": nul(C("EntityId")),
                                     "fact_id": nul(C("FactId")), "request_hash": nul(C("Sha256")),
                                     "result_count": nul(C("Count")), "cache_hit": nul(B),
                                     "error_code": nul(C("ErrorCode"))})},
                       "append-only record of any state change; never contains document text or lookup bodies"),
       AUDIT, [("seq_zero", {**AUDIT, "seq": 0}), ("body_leak", {**AUDIT, "detail": {**AUD_DETAIL, "body": "text"}})])
