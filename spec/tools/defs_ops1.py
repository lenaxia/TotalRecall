"""Operations, part 1: workspace, documents, tasks, facts, commitments."""
from lib import *
from defs_common import *
from defs_objects1 import *
from defs_objects2 import *
from defs_objects3 import *
from defs_objects4 import *
from defs_opslib import *

W_ERR = ["READ_ONLY", "IDEMPOTENCY_MISMATCH"]

# ---- workspace ------------------------------------------------------------------------------------------------
op("workspace.capabilities", "Capability negotiation: spec/storage/ontology versions, operations, work-item kinds, limits. Call first.",
   ro=True, req={}, req_ex={}, res_name="Capabilities")
op("workspace.create", "Create a new workspace (storage + policies). Fails if the location already holds one.",
   req={"name": S(1, 100), "location": R("WorkspaceLocation"), "policies?": R("WorkspacePolicies")},
   req_ex={"name": "personal", "location": WS_OBJ["location"], "policies": POL},
   res={"workspace": R("Workspace")}, res_ex={"workspace": WS_OBJ}, errors=["WORKSPACE_EXISTS", "INVALID_POLICY", "UNSUPPORTED_BACKEND", "VALIDATION_FAILED"])
op("workspace.open", "Open an existing workspace and return its descriptor and capabilities. The only place configuration enters.",
   ro=True, req={"location": R("WorkspaceLocation"), "read_only?": B}, req_ex={"location": WS_OBJ["location"], "read_only": False},
   res={"workspace": R("Workspace"), "capabilities": R("Capabilities")},
   res_ex={"workspace": WS_OBJ, "capabilities": CAP}, errors=["NOT_FOUND", "SCHEMA_TOO_NEW", "MIGRATION_REQUIRED", "UNSUPPORTED_BACKEND"])
op("workspace.migrate", "Apply forward-only storage migrations (transactional; backup reference taken first). dry_run lists the steps.",
   req={"dry_run": B, "target_schema_version?": I(1)}, req_ex={"dry_run": True},
   res={"from_version": I(1), "to_version": I(1), "applied": B, "backup_ref": nul(S(1, 500)),
        "steps": A(O({"version": I(1), "description": S(1, 300), "applied": B}), 100)},
   res_ex={"from_version": 1, "to_version": 2, "applied": False, "backup_ref": None,
           "steps": [{"version": 2, "description": "add term_evidence.expansion", "applied": False}]},
   errors=["SCHEMA_TOO_NEW", "MIGRATION_FAILED"])
common("VerifyCheck", E("ids_rehash", "event_replay", "foreign_keys", "orphan_rows", "invariants", "storage_version"), "ids_rehash",
       [("not_in_enum", "vibes")])
op("workspace.verify", "Integrity checks: ids re-derive from content, registry events replay to the same state, no orphans, invariants hold.",
   ro=True, req={"checks?": A(C("VerifyCheck"), 6, 1, True)}, req_ex={"checks": ["ids_rehash", "event_replay"]},
   res={"ok": B, "checks": A(O({"name": C("VerifyCheck"), "status": E("pass", "fail", "warn"), "count": C("Count"),
                                "detail": nul(S(1, 500))}), 6)},
   res_ex={"ok": True, "checks": [{"name": "ids_rehash", "status": "pass", "count": 0, "detail": None}]})
op("workspace.export", "Page through an export (JSON Lines records in dependency order). Read-only; the file is the client's.",
   ro=True, req={"scope": E("all", "registry", "facts", "documents"), "include_text?": B, "limit?": I(1, 1000), "cursor?": C("Cursor")},
   req_ex={"scope": "registry", "limit": 500},
   res={"export_id": C("ExportId"), "format_version": I(1), "records": A(R("ExportRecord"), 1000), "next_cursor": nul(C("Cursor")),
        "manifest": nul(O({"records": C("Count"), "sha256": C("Sha256")}))},
   res_ex={"export_id": EXP, "format_version": 1, "records": [EXPORT_EX["entity"]], "next_cursor": None,
           "manifest": {"records": 1, "sha256": SHA}}, max_result_chars=200000)
op("workspace.import", "Replay export records into a workspace (merge, or replace an empty one). dry_run validates only.",
   req={"records": A(R("ExportRecord"), 500, 1), "mode": E("merge", "replace_empty"), "dry_run": B},
   req_ex={"records": [EXPORT_EX["entity"]], "mode": "merge", "dry_run": True},
   res={"accepted": C("Count"), "skipped_duplicates": C("Count"),
        "rejected": A(O({"seq": I(1), "issues": A(R("ValidationIssue"), 20)}), 500)},
   res_ex={"accepted": 1, "skipped_duplicates": 0, "rejected": []}, errors=["IMPORT_REJECTED", "NOT_EMPTY"], destructive=True,
   max_input_chars=2000000, stability="provisional")
op("workspace.stats", "Counts by object and state.", ro=True, req={}, req_ex={}, res_name="Stats")

# ---- documents ------------------------------------------------------------------------------------------------
DOC_PUT = {"external_key": "notes/2026-12-01-planning.md", "text": "Priya now owns the sync engine.", "fidelity": "STT_SUMMARY",
           "date": "2026-12-01"}
op("documents.put", "Add a document or a new revision of it (same external_key, changed text). Chunks it deterministically.",
   req={"external_key": S(1, 512), "text": S(1, 1048576), "fidelity": C("Fidelity"), "date": C("IsoDate"), "title?": S(1, 300),
        "media_type?": C("MediaType"), "created?": C("IsoDate"), "modified?": C("IsoDate"),
        "edit_dates?": A(C("IsoDate"), 366), "flags?": A(C("DocFlag"), 8, 0, True),
        "revision?": I(1, None, "the revision the caller believes it creates (optimistic check): the next one, or an existing one with the SAME text; anything else is DOCUMENT_TEXT_CONFLICT"),
        "doc_id?": C("DocId")},
   req_ex=DOC_PUT,
   res={"document": R("Document"), "created": B, "revision_changed": B, "chunks": C("Count"), "revision_diff?": R("RevisionDiff")},
   res_ex={"document": DOCUMENT, "created": True, "revision_changed": True, "chunks": 2}, errors=["TOO_LARGE", "BAD_DATE", "VALIDATION_FAILED", "DOCUMENT_TEXT_CONFLICT", "DOCUMENT_KEY_CONFLICT"],
   max_input_chars=1100000)
op("documents.get", "One document; text and chunks only when requested. `revision` selects the text and chunks of an older revision (default: the current one); `document.revision` is always the current revision.", ro=True,
   req={"doc_id": C("DocId"), "include_text?": B, "include_chunks?": B, "revision?": I(1)}, req_ex={"doc_id": DOC, "include_text": True, "include_chunks": True},
   res={"document": R("Document"), "text": nul(S(0, 1048576)), "chunks": nul(A(R("Chunk"), 5000)), "revision?": I(1)},
   res_ex={"document": DOCUMENT, "text": "Priya now owns the sync engine.", "chunks": [CHUNK]}, errors=["NOT_FOUND"],
   max_result_chars=1200000)
op("documents.revisions", "Every revision of a document, oldest first: text and raw hashes, anchor date, ingest time (metadata), the revision it supersedes and, for a revision >= 2, how many chunks were new / changed / unchanged against its predecessor. A document with one revision lists one.", ro=True,
   req={"doc_id": C("DocId"), "include_text?": B}, req_ex={"doc_id": DOC},
   res={"doc_id": C("DocId"), "external_key": S(1, 512), "current_revision": I(1), "revisions": A(R("DocumentRevision"), 1000)},
   res_ex={"doc_id": DOC, "external_key": "notes/2026-12-01-planning.md", "current_revision": 2, "revisions": [REVISION_1, REVISION_2]},
   errors=["NOT_FOUND"], max_result_chars=1200000)
DIFF_LINE = O({"old": S(0, 2000), "new": S(0, 2000)}, "a replaced line: the old and the new text (a long line is cut to the part that differs)")
DIFF_SECTION = O({"status": E("changed", "added", "removed"), "heading": S(1, 300), "old_heading?": S(1, 300), "changed?": A(DIFF_LINE, 20),
                  "added?": A(S(0, 2000), 20), "removed?": A(S(0, 2000), 20), "lines_truncated?": C("Count")},
                 "one section of the diff: paired by heading (then by content similarity); unchanged sections are only counted")
DIFF_ROW = O({"kind": E("fact", "staged", "record"), "id": S(1, 64), "subject?": nul(S(1, 300)), "predicate?": S(1, 64), "object?": nul(S(1, 300)),
              "record_kind?": nul(S(1, 32)), "text?": nul(S(1, 1000)), "status?": nul(S(1, 32)), "due?": nul(C("IsoDate")), "owner?": nul(S(1, 300)),
              "quote": S(0, 400), "revision": I(1)}, "a fact, staged fact or commitment record stated by a revision")
op("documents.diff", "What changed between two revisions of a document: a section-aware text diff (sections paired by heading, lines diffed) and "
                     "the facts and records the newer revision added, withdrew or changed (same slot / same record topic). Defaults: to_rev = "
                     "the current revision, from_rev = to_rev - 1.", ro=True,
   req={"doc_id": S(1, 200, None, None, "the document id (the spec DocId, or a legacy / caller-supplied id)"), "from_rev?": I(1), "to_rev?": I(1),
        "include_rows?": B, "max_sections?": I(1, 200), "offset?": C("Count")},
   req_ex={"doc_id": DOC, "from_rev": 1, "to_rev": 2},
   res={"doc_id": S(1, 200), "external_key": S(1, 512), "current_revision": I(1),
        "older": O({"revision": I(1), "date": nul(C("IsoDate"))}), "newer": O({"revision": I(1), "date": nul(C("IsoDate"))}),
        "text": O({"sections": A(DIFF_SECTION, 200), "counts": O({"changed": C("Count"), "added": C("Count"), "removed": C("Count"), "unchanged": C("Count")}),
                   "total": C("Count"), "offset": C("Count"), "truncated": B}),
        "rows?": O({"changed": A(O({"old": DIFF_ROW, "new": DIFF_ROW}), 50), "added": A(DIFF_ROW, 50), "withdrawn": A(DIFF_ROW, 50),
                    "counts": O({"changed": C("Count"), "added": C("Count"), "withdrawn": C("Count")}), "truncated": B})},
   res_ex={"doc_id": DOC, "external_key": "notes/2026-12-01-planning.md", "current_revision": 2, "older": {"revision": 1, "date": "2026-12-01"},
           "newer": {"revision": 2, "date": "2026-12-08"},
           "text": {"sections": [{"status": "changed", "heading": "Plan", "changed": [{"old": "Target: 2027-01-15.", "new": "Target: 2027-02-01."}],
                                  "added": [], "removed": []}],
                    "counts": {"changed": 1, "added": 0, "removed": 0, "unchanged": 3}, "total": 1, "offset": 0, "truncated": False}},
   errors=["NOT_FOUND"], max_result_chars=200000)
op("documents.list", "Manifest listing with filters (state, fidelity, flags, age, dates).", ro=True,
   req={"state?": C("DocState"), "fidelity?": C("Fidelity"), "flags_any?": A(C("DocFlag"), 8, 1, True), "age?": C("DocAge"),
        "category_type?": C("CategoryType"), "date_from?": C("IsoDate"), "date_to?": C("IsoDate"), "limit?": C("Limit"),
        "cursor?": C("Cursor"),
        "title?": S(1, 200, None, None, "words of the title: every word must match a title word (casefolded, accents folded, same stem, "
                                        "or a prefix of >= 3 letters; two adjacent title words also match joined)"),
        "kind?": ONE_OR_MANY(S(1, 64)), "source_type?": ONE_OR_MANY(S(1, 60)),
        "possible_hr?": B, "with_rows?": B, "offset?": C("Count")},
   req_ex={"state": "active", "limit": 50, "title": "weekly sync", "date_from": "2026-11-01"},
   res={"items": A(R("ManifestEntry"), 200), "next_cursor": nul(C("Cursor")), "total": C("Count"), "limit_applied?": C("Limit"),
        "offset?": C("Count"), "truncated?": B},
   res_ex={"items": [MANIFEST], "next_cursor": None, "total": 1, "limit_applied": 50, "offset": 0, "truncated": False})
op("documents.delete", "Soft-delete: the document and its derived rows leave retrieval and the fold; history stays and it can be re-put.",
   req={"doc_id": C("DocId"), "reason": S(1, 500)}, req_ex={"doc_id": DOC, "reason": "wrong file"},
   res={"document": R("Document"), "facts_hidden": C("Count"), "work_items_cancelled": C("Count")},
   res_ex={"document": {**DOCUMENT, "state": "deleted"}, "facts_hidden": 3, "work_items_cancelled": 0}, errors=["NOT_FOUND"], destructive=True)
op("documents.flag", "Add or remove document flags (e.g. possible_hr blocks the document from every outside lookup).",
   req={"doc_id": C("DocId"), "add?": A(C("DocFlag"), 8, 0, True), "remove?": A(C("DocFlag"), 8, 0, True)},
   req_ex={"doc_id": DOC, "add": ["possible_hr"]}, res={"document": R("Document")},
   res_ex={"document": {**DOCUMENT, "flags": ["possible_hr"]}}, errors=["NOT_FOUND"])

# ---- tasks (work items) --------------------------------------------------------------------------------------------
KINDS_COUNT = O({k: C("Count") for k in ["categorize_document", "extract_chunk", "review_chunk", "extract_relations", "extract_links", "lookup",
                                         "clarify_group", "derive"]})
op("tasks.plan", "Create work items for documents from their state. Deterministic ids: replanning an unchanged document creates nothing.",
   req={"doc_ids?": A(C("DocId"), 200, 1, True), "kinds?": A(C("WorkItemKind"), 8, 1, True), "priority?": I(0, 100)},
   req_ex={"doc_ids": [DOC]},
   res={"created": C("Count"), "existing": C("Count"), "by_kind": KINDS_COUNT, "work_item_ids": A(C("WorkItemId"), 1000)},
   res_ex={"created": 3, "existing": 0, "by_kind": {"categorize_document": 1, "extract_chunk": 2, "review_chunk": 0, "extract_relations": 0, "extract_links": 0, "lookup": 0,
                                                    "clarify_group": 0, "derive": 0}, "work_item_ids": [WI, WI2]},
   errors=["NOT_FOUND"])
op("tasks.get", "One work item, optionally with its rendered prompt.", ro=True,
   req={"work_item_id": C("WorkItemId"), "include_prompt?": B}, req_ex={"work_item_id": WI, "include_prompt": True},
   res={"work_item": R("WorkItem")}, res_ex={"work_item": WORK_ITEM}, errors=["NOT_FOUND"])
op("tasks.next", "Lease the next available work item(s) for a worker (lapsed leases are settled first: attempts + 1). A worker holds at most 10 leases; lease_seconds is clamped to 30..3600. Idempotent per key: a replay returns the same leases. "
   "doc_ids: serve only these documents, in this order (not with doc_id); exclude_doc_ids: never these. With either, `waiting` names up to 50 documents skipped because their step is leased elsewhere or must be reviewed by another worker. "
   "reclaim_own: the live leases this worker id already holds (on the selected documents) are returned first, same lease id, fresh expiry: a worker restarted after a crash resumes its own items (only for a caller that knows no other process uses the id).",
   req={"worker": R("WorkerRef"), "kinds?": A(C("WorkItemKind"), 8, 1, True), "doc_id?": C("DocId"),
        "doc_ids?": A(C("DocId"), 10000, 0, True), "exclude_doc_ids?": A(C("DocId"), 10000, 0, True), "reclaim_own?": B,
        "max_items?": I(1, 10), "lease_seconds?": I(30, 3600), "guide_version?": C("GuideVersion")},
   req_ex={"worker": {"id": "agent-a", "kind": "agent", "model": None}, "kinds": ["extract_chunk"], "max_items": 1},
   res={"items": A(R("WorkItem"), 10),
        "empty_reason": nul(E("nothing_pending", "blocked_by_dependencies", "all_leased")),
        "waiting?": A(O({"doc_id": C("DocId"), "reason": E("blocked_by_dependencies", "all_leased")}), 50)},
   res_ex={"items": [WORK_ITEM], "empty_reason": None}, errors=["WORKER_LIMIT"], max_result_chars=400000)
op("tasks.heartbeat", "Extend a lease (never shortens it). A lease that lapsed is gone: the item returned to the pool with attempts + 1 (or needs_attention at max_attempts).",
   req={"work_item_id": C("WorkItemId"), "lease_id": C("LeaseId"), "extend_seconds?": I(30, 3600)},
   req_ex={"work_item_id": WI, "lease_id": LSE, "extend_seconds": 300}, res={"lease": R("Lease")}, res_ex={"lease": LEASE},
   errors=["NOT_FOUND", "LEASE_EXPIRED", "LEASE_MISMATCH"])
SUBMIT_PAYLOADS = ["CategorizeDocumentResponse", "ExtractChunkResponse", "ReviewChunkResponse", "ExtractRelationsResponse", "ExtractLinksResponse",
                   "LookupResponse", "ClarifyGroupResponse",
                   "DeriveResponse"]
schema("ModelAnswer", {"type": "object", "maxProperties": 20,
                       "x-reason": "a model's answer is validated by the core against the schema the work item names (response_schema); "
                                   "a bad answer must come back as in-band issues[] with fix hints, not as a rejected request"},
       EXTRACT_RESP, [("not_an_object", "I extracted three facts."), ("array", [])], kind="request",
       desc="the answer to a work item or lookup; open object by design (see x-reason)")
op("tasks.submit", "Submit the answer for a leased work item. Rejection returns issues with fix hints, counts as an attempt and keeps the lease; at max_attempts the item becomes needs_attention and the lease is released.",
   req={"work_item_id": C("WorkItemId"), "lease_id": C("LeaseId"), "response": R("ModelAnswer"), "step_token?": C("StepToken"),
        "guide_version?": C("GuideVersion")},
   req_ex={"work_item_id": WI, "lease_id": LSE, "response": EXTRACT_RESP, "step_token": "3fa91c07", "guide_version": "2.ab12cd"},
   res_name="SubmitResult", answers=SUBMIT_PAYLOADS,
   errors=["NOT_FOUND", "LEASE_EXPIRED", "LEASE_MISMATCH", "WORK_ITEM_STATE", "STEP_MISMATCH", "STEP_TOKEN_MISMATCH", "REVIEWER_NOT_INDEPENDENT"],
   max_input_chars=400000)
op("tasks.release", "Give a leased item back. error: back to pending, attempts + 1 (needs_attention at the cap); cannot_do / too_large / privacy_block: needs_attention, attempts unchanged; cancelled_by_user: cancelled.",
   req={"work_item_id": C("WorkItemId"), "lease_id": C("LeaseId"),
        "reason": E("cannot_do", "too_large", "privacy_block", "error", "cancelled_by_user"), "note?": S(1, 500)},
   req_ex={"work_item_id": WI, "lease_id": LSE, "reason": "too_large"},
   res={"work_item_id": C("WorkItemId"), "state": C("WorkItemState"), "attempts": C("Count")},
   res_ex={"work_item_id": WI, "state": "pending", "attempts": 0}, errors=["NOT_FOUND", "LEASE_MISMATCH"])
common("ResponseId", S(20, 20, r"^rsp_[0-9a-f]{16}$", None, "`rsp_` + 16 hex: one stored submission"), "rsp_00112233aabbccdd", [("wrong_format", "rsp_1")])
op("tasks.redo", "Reopen exactly ONE accepted step: its answer moves to history, every other answer stays, the document's reconcile output is "
   "marked stale. The item returns to pending (attempts reset) and gets a new step_token.",
   req={"work_item_id": C("WorkItemId"), "reason": S(1, 500)}, req_ex={"work_item_id": WI, "reason": "the first answer missed the table rows"},
   res={"work_item_id": C("WorkItemId"), "state": C("WorkItemState"), "moved_response_id": C("ResponseId"),
        "dependents": A(C("WorkItemId"), 1000), "reconcile_stale": B, "step_token": C("StepToken")},
   res_ex={"work_item_id": WI, "state": "pending", "moved_response_id": "rsp_00112233aabbccdd", "dependents": [WI2],
           "reconcile_stale": True, "step_token": "9c01ab52"},
   errors=["NOT_FOUND", "WORK_ITEM_STATE"], stability="provisional")
op("tasks.stale_guide", "Documents with steps answered under a guide older than min_version (default: the current guide) or under an unrecorded one.",
   ro=True, req={"min_version?": C("GuideVersion")}, req_ex={"min_version": "2.ab12cd"},
   res={"current_version": C("GuideVersion"),
        "documents": A(O({"doc_id": C("DocId"), "versions": A(O({"guide_version": C("GuideVersion"), "steps": C("Count")}), 50),
                          "older": A(O({"guide_version": C("GuideVersion"), "steps": C("Count")}), 50), "unrecorded": C("Count")}), 1000)},
   res_ex={"current_version": "2.ab12cd",
           "documents": [{"doc_id": DOC, "versions": [{"guide_version": "1.0f3a2b", "steps": 3}, {"guide_version": "2.ab12cd", "steps": 2}],
                          "older": [{"guide_version": "1.0f3a2b", "steps": 3}], "unrecorded": 0}]}, stability="provisional")
op("tasks.requeue", "A person returns a needs_attention (dead) or cancelled item to the pool with attempts reset to 0.",
   req={"work_item_id": C("WorkItemId")}, req_ex={"work_item_id": WI},
   res={"work_item_id": C("WorkItemId"), "state": C("WorkItemState"), "attempts": C("Count")},
   res_ex={"work_item_id": WI, "state": "pending", "attempts": 0}, errors=["NOT_FOUND", "WORK_ITEM_STATE"], stability="provisional")
op("tasks.status", "Progress per document and the items that need a person. relations_total / relations_done count the relations steps (kind extract_relations) of a document that has them (0 / absent otherwise); "
   "stage is `reviewed` only when every step of the document is answered, relations steps included.", ro=True,
   req={"doc_id?": C("DocId"), "doc_ids?": A(C("DocId"), 10000, 0, True)}, req_ex={"doc_id": DOC},
   res={"documents": A(O({"doc_id": C("DocId"), "stage": C("DocStage"), "chunks_total": C("Count"), "extract_done": C("Count"),
                          "review_done": C("Count"), "relations_total?": C("Count"), "relations_done?": C("Count"), "pending": C("Count"),
                          "leased": C("Count"), "needs_attention": C("Count"), "reconcile_stale": B, "reopened": C("Count")}), 10000),
        "attention": A(O({"work_item_id": C("WorkItemId"), "kind": C("WorkItemKind"), "reason": S(1, 300)}), 200)},
   res_ex={"documents": [{"doc_id": DOC, "stage": "extracted", "chunks_total": 2, "extract_done": 2, "review_done": 0, "relations_total": 2, "relations_done": 0,
                          "pending": 2, "leased": 0, "needs_attention": 0, "reconcile_stale": False, "reopened": 0}], "attention": []})
op("tasks.reconcile", "Deterministic pass 4: merge duplicates, ingest facts/records, stage open-world items, open clarifications, derive, auto-promote.",
   req={"doc_ids?": A(C("DocId"), 200, 1, True), "derive?": B, "auto_promote?": B, "dry_run?": B}, req_ex={"doc_ids": [DOC], "dry_run": False},
   res={"documents_reconciled": C("Count"), "facts_stored": C("Count"), "facts_staged": C("Count"), "records_stored": C("Count"),
        "records_merged": C("Count"), "derived_facts": C("Count"), "clarifications_opened": C("Count"),
        "owners_unverified": C("Count"), "owners_fixed_by_layout": C("Count"),
        "auto_decisions": A(C("DecisionId"), 500), "issues": A(R("ValidationIssue"), 200)},
   res_ex={"documents_reconciled": 1, "facts_stored": 3, "facts_staged": 1, "records_stored": 2, "records_merged": 0, "derived_facts": 1,
           "clarifications_opened": 1, "owners_unverified": 0, "owners_fixed_by_layout": 0, "auto_decisions": [], "issues": []},
   errors=["NOT_FOUND", "WORK_ITEM_STATE"])

# ---- facts ----------------------------------------------------------------------------------------------------------
op("facts.query", "Everything known about an entity, surface or text: confirmed and (by default) unconfirmed facts and commitments.", ro=True,
   req_name="QueryRequest", res_name="QueryResult", errors=["NOT_FOUND"], max_result_chars=200000)
ASKREQ = {"subject": S(1, 200), "predicate": C("Predicate"), "qualifiers?": R("Qualifiers"), "as_of?": C("IsoDate"),
          "via_object?": B, "include_unconfirmed?": B, "include_weak?": B, "compact?": S_COMPACT,
          "doc?": C("DocSelector"), "include_history?": S_HISTORY,
          "revision?": I(1, None, "with a `doc` that names ONE document: fold only what that revision of it states (tks.history.rows_at_revision); "
                                  "with doc + as_of and no revision, the revision current on as_of is used")}
op("facts.ask", "Fold one slot over confirmed facts as of a date. via_object answers 'who owns X'; a set predicate (member_of, uses, owns) answers a SET of objects, or with via_object of subjects. Unconfirmed rows ride alongside.", ro=True,
   req=ASKREQ, req_ex={"subject": "ent_sync-engine", "predicate": "owns", "via_object": True}, req_name="AskRequest", res_name="AskResult",
   errors=["NOT_FOUND", "UNKNOWN_PREDICATE"])
op("facts.search", "Ranked token search over facts, staged facts, commitments and document titles (BM25 with a sqrt idf, stemming, phrases, "
                   "exclusions, registry aliases, filters). Deterministic: same database, same bytes.", ro=True,
   req_name="FactsSearchRequest", res_name="FactsSearchResult", max_result_chars=200000)
schema("FactsDescribeRequest", U(O({"fact_id": C("FactId")}), O({"claim_key": C("ClaimKey")}), O({"staged_fact_id": C("StagedFactId")}),
                                 desc="exactly one identifier"),
       {"fact_id": FCT}, [("two_ids", {"fact_id": FCT, "claim_key": CLM}), ("none", {})], kind="request")
op("facts.describe", "One claim in full: the fact or staged fact, dismissals, corroboration, links and the decisions that touched it.", ro=True,
   req_name="FactsDescribeRequest",
   res={"fact": nul(R("Fact")), "staged_fact": nul(R("StagedFact")),
        "claim": O({"claim_key": C("ClaimKey"), "dismissed": B, "corroborating_fact_ids": A(C("FactId"), 100),
                    "signature": nul(R("ClaimSignature"))}),
        "decisions": A(R("Decision"), 20),
        "slot_values?": nul(R("SlotGroup"))},     # ontology version 4: for a status / target_date claim, every known value of its slot, newest first
   res_ex={"fact": FACT, "staged_fact": None, "claim": {"claim_key": CLM, "dismissed": False, "corroborating_fact_ids": [],
                                                                          "signature": {"predicate": "owns", "subject_type": "Person", "object_type": "Service", "cardinality": "multi", "recency_first": False, "ontology_version": 2}},
          "decisions": []},
   errors=["NOT_FOUND"])
op("facts.dismiss", "Mark a claim wrong (claim-keyed: re-extractions of the same claim inherit the dismissal). History is kept.",
   req={"claim_key": C("ClaimKey"), "reason": S(1, 500)}, req_ex={"claim_key": CLM, "reason": "restatement, not a decision"},
   res={"decision": R("Decision")}, res_ex={"decision": DECISION_EXAMPLES[6]}, errors=["NOT_FOUND", "ALREADY_DISMISSED"], destructive=True)
op("facts.restore", "Undo a dismissal.", req={"claim_key": C("ClaimKey"), "reason?": S(1, 500)}, req_ex={"claim_key": CLM},
   res={"decision": R("Decision")}, res_ex={"decision": DECISION_EXAMPLES[7]}, errors=["NOT_FOUND", "NOT_DISMISSED"])

# ---- commitments --------------------------------------------------------------------------------------------------------
COMMIT_GROUP = O({"key": S(1, 200), "label": S(1, 300), "count": C("Count"), "confirmed": C("Count"), "unconfirmed": C("Count"),
                  "by_status": {"type": "object", "additionalProperties": C("Count"), "x-reason": "keys are record statuses"},
                  "by_kind": {"type": "object", "additionalProperties": C("Count"), "x-reason": "keys are record kinds"},
                  "due_min": nul(C("IsoDate")), "due_max": nul(C("IsoDate")), "rec_ids": A(S(1, 64), 20)},
                 "one group of a group_by answer; key is an entity id, '~<normalised surface>' for an unresolved surface, a document id, or '(none)'")
op("commitments.query", "Commitment records with server-side filters: text, kind, status (one or a list), owner (id, alias, surface or first name), "
                        "due window, overdue as of a date, document (id or title words), unresolved owner, stated_by (who WROTE the sentence: the author of its "
                        "correspondence block, matched like owner and separate from it); group_by doc, owner or entity.", ro=True,
   req={"text?": S(1, 200), "kind?": ONE_OR_MANY(E(*RECORD_KINDS), 6),
        "status?": ONE_OR_MANY(E(*RECORD_STATUSES), 5), "owner?": S(1, 200), "stated_by?": S(1, 200), "subject?": S(1, 200),
        "for_person?": S(1, 200, None, None, "entity-views (EV-6): records this person has to act on: `owner` matches OR the record's addressee is them"),
        "unresolved_owner?": B, "has_owner?": B, "has_due?": B, "due_after?": C("IsoDate"), "due_before?": C("IsoDate"),
        "overdue?": B, "as_of?": C("IsoDate"), "since?": C("IsoDate"), "until?": C("IsoDate"), "doc_id?": C("DocId"),
        "doc?": C("DocSelector"), "include_unconfirmed?": B, "include_weak?": B,
        "order?": E("observed", "due", "relevance"), "group_by?": E("doc", "owner", "entity"), "with_rows?": B,
        "limit?": C("Limit"), "offset?": C("Count"), "cursor?": C("Cursor"), "compact?": S_COMPACT, "include_history?": S_HISTORY},
   req_ex={"kind": "action", "status": ["open", "planned"], "owner": ENT_PRIYA, "due_before": "2026-12-31"},
   res={"commitments": A(R("CommitmentRow"), 200), "next_cursor": nul(C("Cursor")), "total": C("Count"),
        "groups?": nul(A(COMMIT_GROUP, 200)), "counts?": O({"confirmed": C("Count"), "unconfirmed": C("Count")}),
        "limit_applied?": C("Limit"), "offset?": C("Count"), "truncated?": B, "order?": E("observed", "due", "relevance")},
   res_ex={"commitments": [CROW], "next_cursor": None, "total": 1, "groups": None, "counts": {"confirmed": 0, "unconfirmed": 1},
           "limit_applied": 50, "offset": 0, "truncated": False, "order": "observed"})
ASK_ROW = O({"rec_id": S(1, 64), "band": E("overdue", "due_soon", "upcoming", "undated", "stale", "done"), "days": nul(I()),
             "status": E(*RECORD_STATUSES), "text": C("ShortText"), "quote": S(1, 4000), "due": nul(C("IsoDate")), "due_end": nul(C("IsoDate")),
             "due_display": nul(S(1, 100)), "due_confidence": nul(C("DateConfidence")), "role": E("owner", "addressee"),
             "asked_by": nul(S(1, 200)), "source": O({"doc_id": S(1, 300), "title": nul(S(1, 300)), "date": nul(C("IsoDate"))}),
             "copies": A(S(1, 64), 50)},
            "one ask: urgency band and days to the due day (negative when late), who asked (the writer of the sentence; null for the person's own "
            "notes and meeting summaries), its source, and the rec ids of the other copies of the same sentence that were collapsed into it")
op("commitments.asks", "My open asks (AS-6): the actions a person owns or was asked to do as the workspace's reader (owner OR addressee), with status, "
                       "due date, source and who asked, by urgency: overdue (up to 14 days late), due within 7 days, upcoming, undated, then stale "
                       "(older overdue), then done (with include_done). Copies of one ask across thread copies collapse into one row. person defaults to the workspace owner; as_of "
                       "to the workspace clock.", ro=True,
   req={"person?": S(1, 200), "as_of?": C("IsoDate"), "include_done?": B, "include_stale?": B, "text?": S(1, 200), "limit?": C("Limit")},
   req_ex={"as_of": D0},
   res={"person": S(1, 200), "as_of": C("IsoDate"), "asks": A(ASK_ROW, 200), "total": C("Count"), "truncated": B, "collapsed": C("Count"),
        "counts": O({"overdue": C("Count"), "due_soon": C("Count"), "upcoming": C("Count"), "undated": C("Count"), "stale": C("Count"),
                     "done": C("Count")})},
   res_ex={"person": ENT_PRIYA, "as_of": D0, "total": 1, "truncated": False, "collapsed": 0,
           "counts": {"overdue": 0, "due_soon": 1, "upcoming": 0, "undated": 0, "stale": 0, "done": 0},
           "asks": [{"rec_id": "1122334455667788", "band": "due_soon", "days": 3, "status": "open", "text": "Send the Q1 plan.",
                     "quote": "Please send your Q1 plan by 12/11.", "due": "2026-12-11", "due_end": None, "due_display": "2026-12-11",
                     "due_confidence": "high", "role": "addressee", "asked_by": "Rask, Tomo",
                     "source": {"doc_id": "em-20261205-01", "title": "Q1 planning", "date": "2026-12-05"}, "copies": []}]})
op("commitments.report", "Prepared views: open actions, by owner, overdue, promotion candidates (unresolved owners).", ro=True,
   req={"report": E("open_actions", "by_owner", "overdue", "promotion_candidates", "quality"), "as_of?": C("IsoDate")},
   req_ex={"report": "overdue", "as_of": D0},
   res={"report": E("open_actions", "by_owner", "overdue", "promotion_candidates", "quality"), "as_of": C("IsoDate"),
        "groups": A(O({"key": S(1, 200), "label": S(1, 300), "count": C("Count"), "commitment_ids": A(C("CommitmentId"), 200)}), 500),
        "quality": nul(O({"records": C("Count"), "owners_unverified": C("Count"), "owners_fixed_by_layout": C("Count"),
                          "without_owner": C("Count"), "unresolved_owner": C("Count")}))},
   res_ex={"report": "overdue", "as_of": D0, "groups": [{"key": ENT_PRIYA, "label": "Priya Nair", "count": 1, "commitment_ids": [CMT]}],
           "quality": None})
