"""Object schemas, part 3: model-facing response schemas, work items, lookup contract, query/ask results, capabilities, export."""
from lib import *
from defs_common import *
from defs_objects1 import *
from defs_objects2 import *

common("ChunkLabel", S(4, 5, r"^c\d{3,4}$", None, "short per-document label shown to models; the core maps it to a chunk_id"),
       "c001", [("looks_like_chunk_id", "chk_00aa11bb22cc33dd")])
SCHEMAS["Chunk"]["schema"]["properties"]["label"] = C("ChunkLabel")
SCHEMAS["Chunk"]["schema"]["required"].insert(2, "label")
SCHEMAS["Chunk"]["valid"]["label"] = "c001"

# ---- model-facing candidate items --------------------------------------------------------------------------------
TERM_ITEM = {"term": "Sync Engine", "kind_guess": "service", "definition": "the service that replicates data between regions",
             "definition_form": "explicit", "expansion": None,
             "quote": "The Sync Engine is the service that replicates data between regions."}
schema("TermItem", O({"term": S(1, 200), "kind_guess": C("TermKind"), "definition": nul(S(1, 1000)),
                      "definition_form": C("DefinitionForm"), "expansion": nul(S(1, 200)), "quote": nul(C("Quote"))},
                     "a name, acronym, codename or jargon term a document uses. explicit => definition and a quote that contains the "
                     "term are required (checked by code); expansion only when the text spells the abbreviation out"),
       TERM_ITEM, [("missing_definition_form", {k: v for k, v in TERM_ITEM.items() if k != "definition_form"}),
                   ("missing_expansion_key", {k: v for k, v in TERM_ITEM.items() if k != "expansion"})], kind="response")
FACT_CAND = {"subject": {"surface": "Priya", "entity_id": ENT_PRIYA, "type_guess": "Person"}, "predicate": "owns", "qualifiers": {},
             "object": {"kind": "entity", "surface": "the sync engine", "entity_id": ENT_SYNC, "type_guess": "Service"},
             "valid_from": {"iso": "2026-12-01", "raw": None, "direction": None}, "time_resolution": "EXPLICIT_DATE",
             "assertion_mode": "FORWARD_DECISION", "supersedes_slot": True, "retracts": False,
             "quote": "Priya now owns the sync engine."}
FACT_CAND_PROPS = {"subject": R("Endpoint"), "predicate": C("Predicate"), "qualifiers": R("Qualifiers"), "object": R("ObjectRef"),
                   "valid_from": R("PartialDate"), "time_resolution": C("TimeResolution"),
                   "assertion_mode": C("ExtractAssertionMode"), "supersedes_slot": B, "retracts": B, "quote": C("Quote")}
schema("FactCandidate", O(FACT_CAND_PROPS, "a claim a model extracted; code resolves endpoints, checks types, quotes and dates"),
       FACT_CAND, [("unknown_predicate", {**FACT_CAND, "predicate": "likes"}),
                   ("retraction_mode_not_allowed", {**FACT_CAND, "assertion_mode": "RETRACTION"}),
                   ("invented_qualifier", {**FACT_CAND, "qualifiers": {"scope": "migration"}})], kind="response")
REC_CAND = {"kind": "action", "text": COMMIT["text"], "owner": COMMIT["owner"], "subject": ENDPOINT,
            "due": {"iso": None, "raw": "the 14th", "direction": "future"}, "status": "open", "quote": COMMIT["quote"]}
schema("RecordCandidate", O({"kind": C("RecordKind"), "text": C("ShortText"), "owner": nul(R("Endpoint")),
                             "subject": nul(R("Endpoint")), "due": nul(R("PartialDate")), "status": C("RecordStatus"),
                             "quote": C("Quote")}, "a commitment record a model extracted"),
       REC_CAND, [("bad_status", {**REC_CAND, "status": "someday"})], kind="response")
MENTION = {"surface": "Project Hydra", "type_guess": "Project", "quote": "Project Hydra kicks off next Monday."}
schema("EntityMention", O({"surface": C("Surface"), "type_guess": C("TypeGuess"), "quote": C("Quote")},
                          "a named thing in the records that is not in the known-entity list"),
       MENTION, [("no_quote", {"surface": "x", "type_guess": "unknown"})], kind="response")
NO_ITEM = {"row": 12, "reason": "header-like row: no commitment"}
schema("NoItem", O({"row": I(1), "reason": S(1, 300)}, "a table row that carries no item, with the reason"), NO_ITEM,
       [("row_zero", {"row": 0, "reason": "x"})], kind="response")
ITEM_PROPS = {"facts": A(R("FactCandidate"), 200), "records": A(R("RecordCandidate"), 200),
              "entities": A(R("EntityMention"), 200), "new_terms": A(R("TermItem"), 100),
              "unresolved_mentions": A(C("Surface"), 100)}
EXTRACT_RESP = {"facts": [FACT_CAND], "records": [REC_CAND], "entities": [MENTION], "new_terms": [TERM_ITEM],
                "unresolved_mentions": ["Sink Enjin"]}
IDENT_PROPS = {"step_token?": C("StepToken"), "step?": C("StepKey")}
PROOF_PROPS = {"nothing_missing?": B, "paragraphs_checked?": C("Count"), "rows_checked?": A(I(1), 2000, 0, True)}
schema("ExtractChunkResponse", O({**ITEM_PROPS, **PROOF_PROPS, **IDENT_PROPS},
                                 "expected answer of an extract_chunk work item (pass 2). An answer with NO item at all (no facts, records, entities, "
                                 "new_terms) is accepted only with the coverage proof: nothing_missing=true plus paragraphs_checked (prose) or rows_checked "
                                 "(table chunks: the table's own row numbers). step_token/step, when present, must name the leased item"),
       EXTRACT_RESP,
       [("facts_not_list", {**EXTRACT_RESP, "facts": {}}), ("extra_key", {**EXTRACT_RESP, "summary": "done"}),
        ("nothing_missing_not_bool", {**EXTRACT_RESP, "nothing_missing": "yes"}), ("step_token_bad", {**EXTRACT_RESP, "step_token": "zz"})],
       extra_valid=[("empty_with_paragraph_proof", {"facts": [], "records": [], "entities": [], "new_terms": [], "unresolved_mentions": [],
                                                    "nothing_missing": True, "paragraphs_checked": 3, "step": "extract_chunk:c001"}),
                    ("empty_with_row_proof", {"facts": [], "records": [], "entities": [], "new_terms": [], "unresolved_mentions": [],
                                              "nothing_missing": True, "rows_checked": [1, 2, 3, 4], "step_token": "3fa91c07"})],
       kind="response")
REVIEW_EDIT = {"id": "R2", "field": "owner", "value": "Priya", "reason": "the row names Priya as the owner"}
schema("ReviewCorrection", O({"id": S(2, 6, r"^[Rr][0-9]{1,4}$"), "field": E("kind", "status", "owner", "subject", "due", "due_raw", "date_direction", "text"),
                              "value": nul(S(1, 500)), "reason": S(1, 300)},
                             "XF-7: the independent reviewer corrects ONE field of a listed record (its id in the review prompt's list); value null clears it"),
       REVIEW_EDIT, [("fact_id", {**REVIEW_EDIT, "id": "F1"}), ("no_reason", {k: v for k, v in REVIEW_EDIT.items() if k != "reason"})], kind="response")
schema("ReviewReject", O({"id": S(2, 6, r"^[RrFf][0-9]{1,4}$"), "reason": S(1, 300)},
                         "XF-7: the independent reviewer rejects a listed record or fact as a whole (a duplicate, not stated, a misreading)"),
       {"id": "F3", "reason": "duplicate of F1"}, [("no_reason", {"id": "R1"})], kind="response")
REVIEW_RESP = {**{k: [] for k in ITEM_PROPS}, "records": [REC_CAND], "paragraphs_checked": 4, "rows_checked": [], "no_item": []}
schema("ReviewChunkResponse", O({**ITEM_PROPS, "paragraphs_checked": C("Count"), "rows_checked": A(I(1), 2000, 0, True),
                                 "no_item": A(R("NoItem"), 2000), "nothing_missing?": B, "corrections?": A(R("ReviewCorrection"), 200),
                                 "rejects?": A(R("ReviewReject"), 200), **IDENT_PROPS},
                                "expected answer of a review_chunk work item (pass 3): what is missing (facts, records, ...), corrections of listed records "
                                "and rejects of listed items (XF-7), plus a coverage proof (paragraphs read; for table chunks every row number)"),
       REVIEW_RESP, [("no_coverage_proof", {k: v for k, v in REVIEW_RESP.items() if k != "paragraphs_checked"})], kind="response",
       extra_valid=[("with_edits", {**REVIEW_RESP, "records": [], "corrections": [REVIEW_EDIT], "rejects": [{"id": "R3", "reason": "duplicate of R1"}]})])
RELATION = {"subject": "Priya", "predicate": "owns", "object": "sync engine migration", "quote": "Priya is leading the sync engine migration.",
            "subject_type_guess": "Person", "object_type_guess": "unknown"}
schema("RelationCandidate", O({"subject": C("Surface"), "predicate": C("Predicate"), "object": S(1, 300), "quote": C("Quote"),
                               "subject_type_guess?": C("TypeGuess"), "object_type_guess?": C("TypeGuess"), "object_kind?": E("entity", "value"),
                               "object_raw?": S(1, 100), "date_direction?": C("DateDirection"), "assertion_mode?": C("ExtractAssertionMode"),
                               "valid_from?": C("IsoDate"), "valid_from_raw?": S(1, 100)},
                              "a relation between two named things in the short format of the relations step (endpoints as written; code resolves "
                              "them, fills qualifiers, time_resolution and the default assertion_mode OBSERVATION, then validates like a FactCandidate; "
                              "unknown endpoints are staged, never an error)"),
       RELATION, [("unknown_predicate", {**RELATION, "predicate": "likes"}), ("no_quote", {k: v for k, v in RELATION.items() if k != "quote"})],
       kind="response")
REL_RESP = {"facts": [RELATION], "items_checked": 3}
schema("ExtractRelationsResponse", O({"facts": A(R("RelationCandidate"), 200), "items_checked": C("Count"), "no_relations?": B, **IDENT_PROPS},
                                     "expected answer of an extract_relations work item (the relations step, one per chunk after the review): ONLY relations, "
                                     "plus the coverage proof items_checked (blank-line-separated blocks read; table chunks: data rows, within a tolerance of "
                                     "max(1, n/4)). An answer without a relation needs no_relations = true; `{}` is never valid (EMPTY_OBJECT); a wrong "
                                     "count is COVERAGE_PROOF_MISMATCH. step_token/step, when present, must name the leased item"),
       REL_RESP, [("no_items_checked", {"facts": [RELATION]}), ("facts_not_list", {**REL_RESP, "facts": {}}), ("extra_key", {**REL_RESP, "records": []}),
                  ("no_relations_not_bool", {"facts": [], "items_checked": 2, "no_relations": "yes"})],
       extra_valid=[("no_relations", {"facts": [], "items_checked": 2, "no_relations": True, "step": "extract_relations:c001"})], kind="response")
LINK = {"subject": "TRAMS", "predicate": "replaces", "object": "Queue Monitor Service", "quote": "Deprecate the Queue Monitor Service (QMS) in favor of TRAMS."}
LINK_RESP = {"facts": [LINK], "sentences_checked": 1}
schema("ExtractLinksResponse", O({"facts": A(R("RelationCandidate"), 200), "sentences_checked": C("Count"), "no_links?": B, **IDENT_PROPS},
                                 "expected answer of an extract_links work item (the links step, graph / ontology 5): ONLY replaces / part_of / "
                                 "depends_on / related_to facts between named things, in the relations step's short format; sentences_checked = the "
                                 "number of candidate sentences the item listed (exact). An answer without a link needs no_links = true"),
       LINK_RESP, [("no_sentences_checked", {"facts": [LINK]}), ("facts_not_list", {**LINK_RESP, "facts": {}}),
                   ("extra_key", {**LINK_RESP, "records": []})],
       extra_valid=[("no_links", {"facts": [], "sentences_checked": 2, "no_links": True})], kind="response")
CAT_RESP = {"category": "weekly planning notes", "category_type": "meeting_notes",
            "purpose": "Record decisions and owners from the weekly planning sync.",
            "topics": [{"name": "Sync engine migration", "chunk_labels": ["c001", "c002"]}], "key_terms": [TERM_ITEM],
            "expected_item_kinds": [{"kind": "actions", "min": 1, "max": 5}],
            "reading_notes": "The owner appears before the item in each bullet.", "suggested_chunking": []}
schema("CategorizeDocumentResponse",
       O({"category": S(1, 300), "category_type": C("CategoryType"), "purpose": S(1, 500),
          "topics": A(O({"name": S(1, 200), "chunk_labels": A(C("ChunkLabel"), 200, 1, True)}), 50),
          "key_terms": A(R("TermItem"), 25),
          "expected_item_kinds": A(O({"kind": C("ItemKind"), "min": C("Count"), "max": C("Count")}), 10),
          "reading_notes": S(0, 1000), "suggested_chunking": A(C("Count"), 100, 0, True), **IDENT_PROPS},
         "expected answer of a categorize_document work item (pass 1); min <= max is checked by code"),
       CAT_RESP, [("bad_category_type", {**CAT_RESP, "category_type": "poem"}),
                  ("chunk_label_is_id", {**CAT_RESP, "topics": [{"name": "x", "chunk_labels": [CHK]}]})], kind="response")
DERIVED_CAND = {**FACT_CAND, "derived_from": [CMT]}
schema("DeriveResponse", O({"facts": A(O({**FACT_CAND_PROPS, "derived_from": A(C("CommitmentId"), 20, 1, True)}), 200)},
                           "expected answer of a derive work item: facts implied by reconciled records; every fact names its source records"),
       {"facts": [DERIVED_CAND]}, [("derived_from_missing", {"facts": [FACT_CAND]})], kind="response")
_cg = {"confidence": C("Confidence"), "rationale": S(1, 500), "evidence_quotes": A(C("Quote"), 5)}
_cg_ex = {"confidence": 0.8, "rationale": "The surface is one OCR-style typo away from the registered name.", "evidence_quotes": []}
CG = [(O({"decision": K("alias"), "entity_id": C("EntityId"), **_cg}), {"decision": "alias", "entity_id": ENT_SYNC, **_cg_ex}),
      (O({"decision": K("new_entity"), "entity_type": C("EntityType"), "slug": C("Slug"), "name": S(1, 200),
          "definition": nul(S(1, 1000)), **_cg}),
       {"decision": "new_entity", "entity_type": "Project", "slug": "project-hydra", "name": "Project Hydra", "definition": None, **_cg_ex}),
      (O({"decision": K("noise"), **_cg}), {"decision": "noise", **_cg_ex}),
      (O({"decision": K("merge"), **_cg}), {"decision": "merge", **_cg_ex}),
      (O({"decision": K("skip"), **_cg}), {"decision": "skip", **_cg_ex})]
schema("ClarifyGroupResponse", U(*[s for s, _ in CG], desc="a suggestion for a clarification group; recorded as a suggestion, binds nothing"),
       CG[0][1], [("alias_without_entity", {k: v for k, v in CG[0][1].items() if k != "entity_id"}),
                  ("unknown_decision", {**CG[0][1], "decision": "delete_everything"})], kind="response")
CLARIFY_EXAMPLES = [e for _, e in CG]

# ---- lookup contract ----------------------------------------------------------------------------------------------------------------
LCTX = O({"quote?": S(1, 500), "doc?": S(1, 200), "scope?": S(1, 200)}, "context allowed to leave under the source's privacy policy")
LREQ = [
    (O({"v": K(1), "op": K("resolve"), "query": O({"surface": C("Surface"), "type_guess?": C("TypeGuess"), "context?": LCTX})}),
     {"v": 1, "op": "resolve", "query": {"surface": "Priya N", "type_guess": "Person"}}),
    (O({"v": K(1), "op": K("scope"), "scope": O({"kind": C("ScopeKind"), "anchor": S(1, 200), "depth?": I(0, 10), "name?": S(1, 100)})}),
     {"v": 1, "op": "scope", "scope": {"kind": "team_of", "anchor": "pnair", "depth": 1}}),
    (O({"v": K(1), "op": K("define"), "term": S(1, 200), "context?": LCTX}), {"v": 1, "op": "define", "term": "ZAPI"}),
    (O({"v": K(1), "op": K("describe"), "id": S(1, 200)}), {"v": 1, "op": "describe", "id": "pnair"}),
]
schema("LookupRequest", U(*[s for s, _ in LREQ], desc="privacy-filtered request to an outside source; document flags never travel"),
       LREQ[0][1], [("unknown_op", {"v": 1, "op": "delete", "id": "x"}), ("flags_present", {"v": 1, "op": "resolve", "query": {"surface": "x", "context": {"flags": ["possible_hr"]}}})])
LOOKUP_EXAMPLES = {"resolve": LREQ[0][1], "scope": LREQ[1][1], "define": LREQ[2][1], "describe": LREQ[3][1]}
SREC = {"id": "pnair", "name": "Priya Nair", "type": "person", "aliases": ["Priya"], "attributes": {"team": "platform"},
        "url": "https://directory.example/pnair", "as_of": "2026-12-01", "quote": None}
schema("SourceRecord", O({"id": S(1, 200), "name": S(1, 300), "type": nul(S(1, 50)), "aliases": A(S(1, 200), 50),
                          "attributes": C("Attributes"), "url": nul(S(1, 2000, None, "uri")),
                          "as_of": nul(S(10, 32, r"^\d{4}-\d{2}-\d{2}(T[0-9:.]+Z)?$")), "quote": nul(S(1, 1000))},
                         "one record from an outside source"),
       SREC, [("attributes_nested", {**SREC, "attributes": {"a": {"b": 1}}})], kind="response")
CAND = {**SREC, "score": 0.9}
_member = O({"id": nul(S(1, 200)), "name": nul(S(1, 300)), "type": nul(S(1, 50)), "aliases": A(S(1, 200), 50),
             "attributes": C("Attributes"), "url": nul(S(1, 2000, None, "uri")), "quote": nul(S(1, 1000))})
LRESP = [
    (O({"v": K(1), "op": K("resolve"), "candidates": A(O({**SCHEMAS["SourceRecord"]["schema"]["properties"], "score": C("Confidence")}), 25),
        "complete": B}), {"v": 1, "op": "resolve", "candidates": [CAND], "complete": False}),
    (O({"v": K(1), "op": K("scope"), "members": A(_member, 1000), "as_of": nul(S(10, 32)), "url": nul(S(1, 2000, None, "uri")),
        "quote": nul(S(1, 1000)), "complete": B}),
     {"v": 1, "op": "scope", "members": [{"id": "pnair", "name": "Priya Nair", "type": "person", "aliases": [], "attributes": {},
                                          "url": None, "quote": None}], "as_of": "2026-12-01", "url": None, "quote": None, "complete": True}),
    (O({"v": K(1), "op": K("define"), "definitions": A(O({"text": S(1, 1000), "quote": nul(S(1, 1000)), "url": nul(S(1, 2000, None, "uri")),
                                                          "as_of": nul(S(10, 32)), "confidence": C("Confidence"),
                                                          "kind_guess": nul(C("TermKind"))}), 10)}),
     {"v": 1, "op": "define", "definitions": [{"text": "Simple API translation layer", "quote": None, "url": None, "as_of": None,
                                               "confidence": 0.7, "kind_guess": "service"}]}),
    (O({"v": K(1), "op": K("describe"), "record": nul(R("SourceRecord"))}), {"v": 1, "op": "describe", "record": SREC}),
    (O({"v": K(1), "op": C("LookupOp"), "error": O({"code": E("unsupported", "not_found", "rate_limited", "error"),
                                                  "message": S(0, 500), "retry_after": nul(N(0, 86400))})}),
     {"v": 1, "op": "describe", "error": {"code": "not_found", "message": "no such id", "retry_after": None}}),
]
schema("LookupResponse", U(*[s for s, _ in LRESP], desc="answer of an outside source, validated strictly when a model produced it"),
       LRESP[0][1], [("score_above_one", {"v": 1, "op": "resolve", "candidates": [{**CAND, "score": 3}], "complete": False}),
                     ("error_and_payload", {"v": 1, "op": "define", "definitions": [], "error": {"code": "error", "message": "", "retry_after": None}})],
       kind="response")
LOOKUP_RESP_EXAMPLES = [e for _, e in LRESP]

# ---- leases and work items ----------------------------------------------------------------------------------------------------------------
schema("WorkerRef", O({"id": S(1, 128), "kind": E("agent", "script", "human"), "model": nul(S(1, 100))},
                      "who executes work items; id is stable across calls (independent review compares ids)"),
       {"id": "agent-a", "kind": "agent", "model": None}, [("bad_kind", {"id": "x", "kind": "daemon", "model": None})])
LEASE = {"lease_id": LSE, "work_item_id": WI, "worker_id": "agent-a", "acquired_at": T0, "expires_at": T1, "heartbeat_at": None, "extensions": 0}
schema("Lease", O({"lease_id": C("LeaseId"), "work_item_id": C("WorkItemId"), "worker_id": S(1, 128), "acquired_at": C("Timestamp"),
                   "expires_at": C("Timestamp"), "heartbeat_at": nul(C("Timestamp")), "extensions": C("Count")},
                  "time-limited exclusive claim on a work item; a lease that lapses without heartbeat counts as an attempt (attempts + 1; needs_attention at max_attempts)"),
       LEASE, [("expires_without_z", {**LEASE, "expires_at": "2026-12-08T19:44:11"})])
RSREF = {"id": "ExtractChunkResponse", "version": 1}
schema("ResponseSchemaRef", O({"id": S(1, 100, r"^[A-Z][A-Za-z0-9]+$"), "version": I(1)}, "names the schema a submission is validated against"),
       RSREF, [("lower_case_id", {"id": "extract", "version": 1})])
WI_IN = [
    (O({"kind": K("categorize_document"), "doc_id": C("DocId"), "revision": I(1), "chunk_labels": A(C("ChunkLabel"), 1000, 1)}),
     {"kind": "categorize_document", "doc_id": DOC, "revision": 1, "chunk_labels": ["c001", "c002"]}),
    (O({"kind": K("extract_chunk"), "doc_id": C("DocId"), "revision": I(1), "chunk_id": C("ChunkId"), "chunk_label": C("ChunkLabel")}),
     {"kind": "extract_chunk", "doc_id": DOC, "revision": 1, "chunk_id": CHK, "chunk_label": "c001"}),
    (O({"kind": K("review_chunk"), "doc_id": C("DocId"), "revision": I(1), "chunk_id": C("ChunkId"), "chunk_label": C("ChunkLabel"),
        "extracted_by": nul(S(1, 128))}),
     {"kind": "review_chunk", "doc_id": DOC, "revision": 1, "chunk_id": CHK, "chunk_label": "c001", "extracted_by": "agent-a"}),
    (O({"kind": K("extract_relations"), "doc_id": C("DocId"), "revision": I(1), "chunk_id": C("ChunkId"), "chunk_label": C("ChunkLabel")}),
     {"kind": "extract_relations", "doc_id": DOC, "revision": 1, "chunk_id": CHK, "chunk_label": "c001"}),
    (O({"kind": K("extract_links"), "doc_id": C("DocId"), "revision": I(1), "chunk_id": C("ChunkId"), "chunk_label": C("ChunkLabel"),
        "sentences": A(S(1, 4000), 100, 1)}),
     {"kind": "extract_links", "doc_id": DOC, "revision": 1, "chunk_id": CHK, "chunk_label": "c001",
      "sentences": ["Deprecate the Queue Monitor Service (QMS) in favor of TRAMS."]}),
    (O({"kind": K("lookup"), "source": C("Slug"), "request_id": C("LookupRequestId"), "request": R("LookupRequest")}),
     {"kind": "lookup", "source": "people", "request_id": LKQ, "request": LREQ[0][1]}),
    (O({"kind": K("clarify_group"), "group_id": C("ClarificationGroupId"), "surfaces": A(C("Surface"), 50, 1)}),
     {"kind": "clarify_group", "group_id": CLG, "surfaces": ["Sink Enjin"]}),
    (O({"kind": K("derive"), "doc_id": C("DocId"), "revision": I(1), "commitment_ids": A(C("CommitmentId"), 200, 1, True)}),
     {"kind": "derive", "doc_id": DOC, "revision": 1, "commitment_ids": [CMT]}),
]
schema("WorkItemInputs", U(*[s for s, _ in WI_IN], desc="structured, kind-specific inputs (ids and parameters, not document text)"),
       WI_IN[1][1], [("kind_unknown", {"kind": "summarize", "doc_id": DOC}), ("extract_without_chunk", {"kind": "extract_chunk", "doc_id": DOC, "revision": 1})])
WI_INPUT_EXAMPLES = {e["kind"]: e for _, e in WI_IN}
PROMPT = {"text": "You are a knowledge extractor...\n## CHUNK TEXT\n\"\"\"Priya now owns the sync engine.\"\"\"", "chars": 94,
          "estimated_tokens": 26, "untrusted_spans": [[58, 94]]}
schema("Prompt", O({"text": S(0, 120000), "chars": C("Count"), "estimated_tokens": C("Count"),
                    "untrusted_spans": A(A(C("Count"), 2, 2), 50)},
                   "core-rendered prompt; untrusted_spans mark document text (data, never instructions)"),
       PROMPT, [("span_triple", {**PROMPT, "untrusted_spans": [[1, 2, 3]]})])
WORK_ITEM = {"work_item_id": WI, "kind": "extract_chunk", "state": "leased", "template_id": "extract_chunk", "template_version": 1,
             "response_schema": RSREF, "inputs": WI_IN[1][1], "prompt": PROMPT, "priority": 50, "attempts": 0, "max_attempts": 3,
             "depends_on": [WI2], "doc_id": DOC, "created_at": T0, "lease": LEASE, "state_digest": SHA,
             "step_token": "3fa91c07", "guide_version": None, "guide_changed": False, "answered": None}
schema("WorkItem", O({"work_item_id": C("WorkItemId"), "kind": C("WorkItemKind"), "state": C("WorkItemState"),
                      "template_id": S(1, 100, r"^[a-z][a-z0-9_]*$"), "template_version": I(1), "response_schema": R("ResponseSchemaRef"),
                      "inputs": R("WorkItemInputs"), "prompt": nul(R("Prompt")), "priority": I(0, 100), "attempts": C("Count"),
                      "max_attempts": I(1, 10), "depends_on": A(C("WorkItemId"), 100, 0, True), "doc_id": nul(C("DocId")),
                      "created_at": C("Timestamp"), "lease": nul(R("Lease")), "state_digest": C("Sha256"),
                      "step_token": C("StepToken"), "guide_version": nul(C("GuideVersion")), "guide_changed": B,
                      "answered": nul(O({"answered_at": C("Timestamp"), "guide_version": nul(C("GuideVersion")), "guide_held": B,
                                         "worker_id": nul(S(1, 128))}))},
                     "a unit of model work (attempts counts rejected submissions, lapsed leases and error releases; at max_attempts the state is needs_attention): template + structured inputs + core-rendered prompt + expected response schema. step_token is the "
                     "identity of the document's current step (changes when any step is accepted or reopened); guide_version is the static guide a "
                     "compact prompt relies on (null = self-contained prompt); guide_changed is true when the worker's held guide differs; "
                     "answered records when and under which guide an accepted answer was given"),
       WORK_ITEM, [("prompt_is_string", {**WORK_ITEM, "prompt": "plain text"}), ("bad_state", {**WORK_ITEM, "state": "running"}),
                   ("step_token_not_hex", {**WORK_ITEM, "step_token": "not-a-tok"}), ("guide_version_no_hash", {**WORK_ITEM, "guide_version": "2"})],
       extra_valid=[("compact_prompt", {**WORK_ITEM, "guide_version": "2.ab12cd", "guide_changed": True}),
                    ("answered", {**WORK_ITEM, "state": "submitted", "lease": None,
                                  "answered": {"answered_at": T1, "guide_version": "2.ab12cd", "guide_held": True, "worker_id": "agent-a"}})])
EFFECTS_SUBMIT = {"facts_stored": 3, "facts_staged": 1, "records_stored": 2, "entities_proposed": 1, "terms_recorded": 2,
                  "clarifications_opened": 1, "owners_unverified": 0}
schema("SubmitEffects", O({k: C("Count") for k in EFFECTS_SUBMIT}, "what an accepted submission STORED, counted from the stored (validated) answer, never from the raw one; each count is the number of list items of that key, a key the step does not accept counts 0. pass 1: terms_recorded = key_terms, every other count 0. pass 2 / pass 3: facts_stored = facts, records_stored = records, entities_proposed = entities, terms_recorded = new_terms. relations: facts_stored = facts. facts_staged and clarifications_opened are 0 at every step (staging and clarifications happen at reconcile / apply). owners_unverified counts records whose owner the chunk text did not support (owner nulled, record kept)"),
       EFFECTS_SUBMIT, [("negative", {**EFFECTS_SUBMIT, "facts_stored": -2})])
SUBMIT = {"work_item_id": WI, "accepted": False, "state": "leased", "attempts_used": 1, "attempts_left": 2, "issues": [ISSUE],
          "warnings": [], "effects": None, "next_work_item_ids": [],
          "receipt": {"idempotency_key": IDEM, "replayed": False, "audit_id": AUD, "at": T0}}
schema("SubmitResult", O({"work_item_id": C("WorkItemId"), "accepted": B, "state": C("WorkItemState"), "attempts_used": C("Count"),
                          "attempts_left": C("Count"), "issues": A(R("ValidationIssue"), 200), "warnings": A(R("ValidationIssue"), 200),
                          "effects": nul(R("SubmitEffects")), "next_work_item_ids": A(C("WorkItemId"), 200),
                          "receipt": R("Receipt")},
                         "outcome of tasks.submit; on accepted=false the lease stays and issues say how to repair the payload"),
       SUBMIT, [("issues_not_list", {**SUBMIT, "issues": "bad"})])
