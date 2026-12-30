"""Scenario transcripts -> spec/examples/scenarios/*.json (each step is checked against the operation's schemas)."""
from __future__ import annotations

import json
from pathlib import Path

from lib import OPS, SCHEMAS
from defs_common import *
from defs_objects1 import *
from defs_objects2 import *
from defs_objects3 import *
from defs_objects4 import *
import defs_ops  # noqa: F401
from defs_ops1 import KINDS_COUNT  # noqa: F401
from defs_ops2 import DECISION_AUTO, GOLD  # noqa: F401
from minischema import Registry, check

DOC_TEXT = ("Planning sync 2026-12-01.\n\nPriya now owns the sync engine. Sink Enjin is down again.\n\n"
            "Priya will migrate the sync engine to the new queue by the 14th.\n")
KEYCOUNT = [0]


def idem():
    KEYCOUNT[0] += 1
    return f"scn-{KEYCOUNT[0]:04d}-0000"


def rc(replayed=False, n=None):
    n = n or KEYCOUNT[0]
    return {"idempotency_key": f"scn-{n:04d}-0000", "replayed": replayed, "audit_id": f"aud_{n:016x}", "at": T0}


class Script:
    def __init__(self, name, description):
        self.name, self.description, self.steps = name, description, []

    def call(self, op, request, response=None, error=None, note=None, caller="jvalden"):
        o = OPS[op]
        request = dict(request)
        if not o["readonly"]:
            request["idempotency_key"] = idem()
        if response is not None and not o["readonly"] and "receipt" in SCHEMAS[o["result"]]["schema"]["properties"]:
            response = {**response, "receipt": rc()}
        self.steps.append({"n": len(self.steps) + 1, "operation": op, "caller": caller, "request": request,
                           "response": response, "error": error, "note": note})
        return request

    def doc(self):
        return {"name": self.name, "description": self.description, "steps": self.steps}


W_CAT, W_EXT, W_REV = "wi_c0c0c0c0c0c0c0c0", "wi_e1e1e1e1e1e1e1e1", "wi_f2f2f2f2f2f2f2f2"
L1, L2, L3 = "lse_1111111111111111", "lse_2222222222222222", "lse_3333333333333333"
LEASE_FMT = lambda lid, wid, who: {**LEASE, "lease_id": lid, "work_item_id": wid, "worker_id": who}  # noqa: E731
AGENT_A = {"id": "agent-a", "kind": "agent", "model": None}
AGENT_B = {"id": "agent-b", "kind": "agent", "model": None}
PROMPT_X = {"text": "You are a knowledge extractor...", "chars": 32, "estimated_tokens": 9, "untrusted_spans": [[0, 0]]}


def wi(wid, kind, inputs, lease, deps=(), state="leased"):
    return {**WORK_ITEM, "work_item_id": wid, "kind": kind, "state": state, "template_id": kind, "inputs": inputs,
            "response_schema": {"id": {"categorize_document": "CategorizeDocumentResponse", "extract_chunk": "ExtractChunkResponse",
                                       "review_chunk": "ReviewChunkResponse", "extract_relations": "ExtractRelationsResponse", "extract_links": "ExtractLinksResponse",
                                       "lookup": "LookupResponse"}[kind], "version": 1},
            "prompt": PROMPT_X, "lease": lease, "depends_on": list(deps)}


def extract_document():
    s = Script("extract-document", "Ingest a toy document, lease work items, submit answers (one rejected with a fix hint), reconcile, "
                                   "query, answer a clarification, undo it.")
    caps = {**CAP, "operations": [o for o in OPS]}
    s.call("workspace.capabilities", {}, caps, note="clients negotiate first")
    doc = {**DOCUMENT, "title": None, "chunk_count": 1, "stage": "unplanned", "byte_length": len(DOC_TEXT)}
    s.call("documents.put", {"external_key": DOCUMENT["external_key"], "text": DOC_TEXT, "fidelity": "STT_SUMMARY", "date": "2026-12-01"},
           {"document": doc, "created": True, "revision_changed": True, "chunks": 1})
    s.call("tasks.plan", {"doc_ids": [DOC]},
           {"created": 3, "existing": 0, "by_kind": {"categorize_document": 1, "extract_chunk": 1, "review_chunk": 1, "extract_relations": 0, "extract_links": 0,
                                                      "lookup": 0, "clarify_group": 0, "derive": 0}, "work_item_ids": [W_CAT, W_EXT, W_REV]})
    s.call("tasks.next", {"worker": AGENT_A, "kinds": ["categorize_document"]},
           {"items": [wi(W_CAT, "categorize_document", {"kind": "categorize_document", "doc_id": DOC, "revision": 1, "chunk_labels": ["c001"]},
                         LEASE_FMT(L1, W_CAT, "agent-a"))], "empty_reason": None}, caller="agent-a")
    cat = {**CAT_RESP, "topics": [{"name": "Sync engine", "chunk_labels": ["c001"]}], "key_terms": []}
    s.call("tasks.submit", {"work_item_id": W_CAT, "lease_id": L1, "response": cat},
           {"work_item_id": W_CAT, "accepted": True, "state": "submitted", "attempts_used": 1, "attempts_left": 2, "issues": [], "warnings": [],
            "effects": {"facts_stored": 0, "facts_staged": 0, "records_stored": 0, "entities_proposed": 0, "terms_recorded": 0,
                        "clarifications_opened": 0, "owners_unverified": 0}, "next_work_item_ids": [W_EXT], "receipt": rc()}, caller="agent-a")
    s.call("tasks.next", {"worker": AGENT_A, "kinds": ["extract_chunk"]},
           {"items": [wi(W_EXT, "extract_chunk", {"kind": "extract_chunk", "doc_id": DOC, "revision": 1, "chunk_id": CHK, "chunk_label": "c001"},
                         LEASE_FMT(L2, W_EXT, "agent-a"), deps=[W_CAT])], "empty_reason": None}, caller="agent-a")
    good_fact = {**FACT_CAND, "subject": {"surface": "Priya", "entity_id": ENT_PRIYA, "type_guess": "Person"},
                 "object": {"kind": "entity", "surface": "the sync engine", "entity_id": ENT_SYNC, "type_guess": "Service"},
                 "valid_from": {"iso": "2026-12-01", "raw": None, "direction": None}}
    sink = {**FACT_CAND, "subject": {"surface": "Sink Enjin", "entity_id": None, "type_guess": "Service"}, "predicate": "status",
            "object": {"kind": "value", "text": "blocked"}, "assertion_mode": "OBSERVATION", "supersedes_slot": False,
            "time_resolution": "DEFAULTED_TO_OBSERVED", "valid_from": {"iso": "2026-12-01", "raw": None, "direction": None},
            "quote": "Sink Enjin is down again."}
    rec = {**REC_CAND, "owner": {"surface": "Priya", "entity_id": ENT_PRIYA, "type_guess": "Person"},
           "subject": {"surface": "the sync engine", "entity_id": ENT_SYNC, "type_guess": "Service"},
           "quote": "Priya will migrate the sync engine to the new queue by the 14th.", "due": {"iso": None, "raw": "the 14th", "direction": "future"}}
    bad = {"facts": [{**good_fact, "predicate": "likes", "quote": "Priya has taken over the sync engine."}, sink], "records": [rec],
           "entities": [], "new_terms": [], "unresolved_mentions": ["Sink Enjin"]}
    issues = [
        {"path": "/facts/0/predicate", "code": "UNKNOWN_PREDICATE", "severity": "error", "message": "predicate 'likes' is not in the ontology",
         "fix": {"action": "choose", "allowed_values": ["uses", "owns", "reports_to", "member_of", "status", "target_date", "replaces", "part_of", "depends_on", "related_to"],
                 "suggested_value": "owns", "instruction": "Use one of the allowed predicates; ownership changes use `owns`."}},
        {"path": "/facts/0/quote", "code": "QUOTE_NOT_VERBATIM", "severity": "error",
         "message": "quote is not a verbatim substring of chunk c001: 'Priya has taken over the sync engine.'",
         "fix": {"action": "requote", "allowed_values": None, "suggested_value": "Priya now owns the sync engine.",
                 "instruction": "Copy the quote from the CHUNK TEXT of this item; do not paraphrase."}}]
    s.call("tasks.submit", {"work_item_id": W_EXT, "lease_id": L2, "response": bad},
           {"work_item_id": W_EXT, "accepted": False, "state": "leased", "attempts_used": 1, "attempts_left": 2, "issues": issues, "warnings": [],
            "effects": None, "next_work_item_ids": [], "receipt": rc()}, caller="agent-a",
           note="rejected in-band: the lease stays, every issue carries a machine-readable fix")
    ok = {"facts": [good_fact, sink], "records": [rec], "entities": [], "new_terms": [], "unresolved_mentions": ["Sink Enjin"]}
    s.call("tasks.submit", {"work_item_id": W_EXT, "lease_id": L2, "response": ok},
           {"work_item_id": W_EXT, "accepted": True, "state": "submitted", "attempts_used": 2, "attempts_left": 1, "issues": [], "warnings": [],
            "effects": {"facts_stored": 1, "facts_staged": 1, "records_stored": 1, "entities_proposed": 0, "terms_recorded": 0,
                        "clarifications_opened": 1, "owners_unverified": 0}, "next_work_item_ids": [W_REV], "receipt": rc()}, caller="agent-a")
    s.call("tasks.next", {"worker": AGENT_B, "kinds": ["review_chunk"]},
           {"items": [wi(W_REV, "review_chunk", {"kind": "review_chunk", "doc_id": DOC, "revision": 1, "chunk_id": CHK, "chunk_label": "c001",
                                                  "extracted_by": "agent-a"}, LEASE_FMT(L3, W_REV, "agent-b"), deps=[W_EXT])],
            "empty_reason": None}, caller="agent-b", note="independent review: a different worker id than the extractor")
    s.call("tasks.submit", {"work_item_id": W_REV, "lease_id": L3,
                            "response": {"facts": [], "records": [], "entities": [], "new_terms": [], "unresolved_mentions": [],
                                         "paragraphs_checked": 3, "rows_checked": [], "no_item": []}},
           {"work_item_id": W_REV, "accepted": True, "state": "submitted", "attempts_used": 1, "attempts_left": 2, "issues": [], "warnings": [],
            "effects": {"facts_stored": 0, "facts_staged": 0, "records_stored": 0, "entities_proposed": 0, "terms_recorded": 0,
                        "clarifications_opened": 0, "owners_unverified": 0}, "next_work_item_ids": [], "receipt": rc()}, caller="agent-b")
    s.call("tasks.reconcile", {"doc_ids": [DOC]},
           {"documents_reconciled": 1, "facts_stored": 1, "facts_staged": 1, "records_stored": 1, "records_merged": 0, "derived_facts": 0,
            "clarifications_opened": 1, "owners_unverified": 0, "owners_fixed_by_layout": 0, "auto_decisions": [], "issues": []})
    ask = {**ASK_EXAMPLES["RESOLVED"], "answer": {"entity_id": ENT_PRIYA, "text": "Priya Nair"}, "slot": "?|owns|object=ent_sync-engine"}
    s.call("facts.ask", {"subject": "ent_sync-engine", "predicate": "owns", "via_object": True}, ask, note="who owns the sync engine?")
    unconf = {**FACT_ROW, "row_id": STG, "confirmed": False, "slot_key": "?sink enjin|status|", "predicate": "status",
              "subject": {"surface": "Sink Enjin", "entity_id": None, "type_guess": "Service"},
              "object": {"kind": "value", "text": "blocked"}, "assertion_mode": "OBSERVATION", "time_resolution": "DEFAULTED_TO_OBSERVED",
              "quote": "Sink Enjin is down again.", "staged_status": "open", "reason": "unresolved_endpoint", "match": "surface",
              "match_score": 1.0, "match_reasons": ["unresolved surface equals the query text"], "matched_entity": None, "matched_surface": "Sink Enjin"}
    s.call("facts.query", {"text": "Sink Enjin"},
           {"query": "Sink Enjin", "entities": [], "facts": [unconf], "commitments": [],
            "counts": {"facts_confirmed": 0, "facts_unconfirmed": 1, "commitments": 0, "commitments_unconfirmed": 0}, "truncated": False,
            "next_cursor": None}, note="unconfirmed rows are returned, marked confirmed=false; they never change a fold")
    grp = {**GROUP, "members": [{"surface": "Sink Enjin", "doc_count": 1}], "impact": {"facts_unblocked": 1, "commitments_unblocked": 0, "documents": 1}}
    s.call("clarifications.queue", {"kind": "service"},
           {"items": [{**REVIEW_EXAMPLES[0], "group": grp}], "next_cursor": None,
            "totals": {"clarification_groups": 1, "contested_slots": 0, "type_conflicts": 0, "auto_review": 0, "stale_decisions": 0, "held_facts": 0}},
           note="the agent relays the question to the user")
    dec = {**DECISION_EXAMPLES[0], "surfaces": ["Sink Enjin"], "effects": {**EFFECTS, "facts_promoted": 1}}
    s.call("clarifications.answer", {"group_id": CLG, "answer": {"action": "alias", "entity_id": ENT_SYNC}, "basis": "human_stated"},
           {"decision": dec, "applied": True, "queued_for_human": False, "effects": dec["effects"]},
           note="the user said 'Sink Enjin is the sync engine'; the core promotes the staged fact")
    rev = {**DECISION_EXAMPLES[8], "reverts": DEC, "reason": "user changed their mind"}
    s.call("clarifications.undo", {"decision_id": DEC},
           {"reverted": [rev], "entities_removed": [], "facts_demoted": 1})
    s.call("audit.tail", {"since_seq": 0, "limit": 5}, {"events": [AUDIT], "next_seq": None}, caller="jvalden")
    return s.doc()


def lookup_and_auto():
    s = Script("lookup-and-auto", "Enrich a clarification group through a source (queued lookup executed by a wrapper), let auto-promotion act, "
                                  "review and revert it.")
    s.call("clarifications.enrich", {"limit": 10}, {"work_item_ids": [WI], "served_from_cache": 0, "blocked_by_privacy": 0, "no_source": 0})
    lk_in = {"kind": "lookup", "source": "people", "request_id": LKQ, "request": LREQ[0][1]}
    item = {**WORK_ITEM, "work_item_id": WI, "kind": "lookup", "template_id": "lookup", "inputs": lk_in,
            "response_schema": {"id": "LookupResponse", "version": 1}, "prompt": None, "lease": LEASE_FMT(LSE, WI, "wrapper-1"), "depends_on": []}
    s.call("tasks.next", {"worker": {"id": "wrapper-1", "kind": "script", "model": None}, "kinds": ["lookup"]},
           {"items": [item], "empty_reason": None}, caller="wrapper-1",
           note="the core does no I/O: a wrapper reads the privacy-filtered request, queries the directory and submits the answer")
    s.call("tasks.submit", {"work_item_id": WI, "lease_id": LSE, "response": LRESP[0][1]},
           {"work_item_id": WI, "accepted": True, "state": "submitted", "attempts_used": 1, "attempts_left": 2, "issues": [], "warnings": [],
            "effects": {"facts_stored": 0, "facts_staged": 0, "records_stored": 0, "entities_proposed": 0, "terms_recorded": 0,
                        "clarifications_opened": 0, "owners_unverified": 0}, "next_work_item_ids": [], "receipt": rc()}, caller="wrapper-1")
    s.call("auto.run", {"dry_run": True}, {"dry_run": True, "evaluated": 3, "decisions": [DECISION_AUTO],
                                           "skipped": [{"surface": "Atlas", "reason": "conflicting_expansion"}]},
           note="dry run first: nothing changes, the user sees what would be bound")
    s.call("auto.run", {"dry_run": False}, {"dry_run": False, "evaluated": 3, "decisions": [DECISION_AUTO],
                                            "skipped": [{"surface": "Atlas", "reason": "conflicting_expansion"}]})
    s.call("auto.log", {"state": "auto", "limit": 10}, {"decisions": [DECISION_AUTO], "next_cursor": None})
    s.call("auto.revert", {"decision_id": DEC, "reason": "wrong entity"},
           {"decision": {**DECISION_EXAMPLES[8], "reverts": DEC}, "reverted": DEC, "effects": EFFECTS})
    return s.doc()


def errors_and_idempotency():
    s = Script("errors-and-idempotency", "Idempotent replay, key reuse with a different request, an expired lease, a read-only workspace.")
    put_req = {"external_key": DOCUMENT["external_key"], "text": DOC_TEXT, "fidelity": "STT_SUMMARY", "date": "2026-12-01"}
    first = s.call("documents.put", put_req, {"document": DOCUMENT, "created": True, "revision_changed": True, "chunks": 1})
    s.steps.append({"n": len(s.steps) + 1, "operation": "documents.put", "caller": "jvalden", "request": dict(first),
                    "response": {"document": DOCUMENT, "created": True, "revision_changed": True, "chunks": 1,
                                 "receipt": {**rc(), "replayed": True}}, "error": None,
                    "note": "same key + same request: the original result, receipt.replayed=true, no second audit event"})
    s.steps.append({"n": len(s.steps) + 1, "operation": "documents.put", "caller": "jvalden",
                    "request": {**put_req, "text": "different text", "idempotency_key": first["idempotency_key"]}, "response": None,
                    "error": {"code": "IDEMPOTENCY_MISMATCH", "message": "this idempotency key was already used with a different request",
                              "retryable": False, "retry_after_seconds": None, "issues": [], "docs": None, "details": None},
                    "note": "key reuse with a different body is an error, never a silent overwrite"})
    s.steps.append({"n": len(s.steps) + 1, "operation": "tasks.heartbeat", "caller": "agent-a",
                    "request": {"work_item_id": WI, "lease_id": LSE, "idempotency_key": "scn-9001-0000"}, "response": None,
                    "error": {"code": "LEASE_EXPIRED", "message": "the lease lapsed at 2026-12-08T19:44:11Z; the item is back in the pool",
                              "retryable": False, "retry_after_seconds": None, "issues": [], "docs": None,
                              "details": {"work_item_id": WI, "lease_id": LSE, "state": "pending", "expired_at": T1, "held": None, "path": None, "current_step": None}},
                    "note": "the worker discards its answer and calls tasks.next"})
    s.steps.append({"n": len(s.steps) + 1, "operation": "documents.delete", "caller": "jvalden",
                    "request": {"doc_id": DOC, "reason": "wrong file", "idempotency_key": "scn-9002-0000"}, "response": None,
                    "error": {"code": "READ_ONLY", "message": "the workspace is open read-only", "retryable": False,
                              "retry_after_seconds": None, "issues": [], "docs": None, "details": None}, "note": "mutations fail on a read-only workspace"})
    return s.doc()


def lease_attempts():
    s = Script("lease-attempts", "Lease lifecycle and attempts: a lapsed lease counts as an attempt, an error release counts, a rejected answer counts; "
                                 "at max_attempts the item is needs_attention (dead) until a person requeues it; cannot_do goes straight to needs_attention.")
    A_, B_ = {"id": "agent-a", "kind": "agent", "model": None}, {"id": "agent-b", "kind": "agent", "model": None}
    LA, LB, LC = "lse_aaaaaaaaaaaaaaaa", "lse_bbbbbbbbbbbbbbbb", "lse_cccccccccccccccc"
    inp = {"kind": "extract_chunk", "doc_id": DOC, "revision": 1, "chunk_id": CHK, "chunk_label": "c001"}

    def item(lease, attempts, state="leased"):
        return {**WORK_ITEM, "work_item_id": W_EXT, "template_id": "extract_chunk", "inputs": inp, "lease": lease, "attempts": attempts,
                "state": state, "depends_on": [], "prompt": PROMPT_X}
    s.call("tasks.next", {"worker": A_, "kinds": ["extract_chunk"], "lease_seconds": 30},
           {"items": [item(LEASE_FMT(LA, W_EXT, "agent-a"), 0)], "empty_reason": None}, caller="agent-a", note="lease_seconds is clamped to 30..3600")
    s.steps.append({"n": len(s.steps) + 1, "operation": "tasks.heartbeat", "caller": "agent-a",
                    "request": {"work_item_id": W_EXT, "lease_id": LA, "idempotency_key": idem()}, "response": None,
                    "error": {"code": "LEASE_EXPIRED", "message": "the lease lapsed at 2026-12-08T19:44:11Z; the item is back in the pool",
                              "retryable": False, "retry_after_seconds": None, "issues": [], "docs": None,
                              "details": {"work_item_id": W_EXT, "lease_id": LA, "state": "pending", "expired_at": T1, "held": None, "path": None, "current_step": None}},
                    "note": "the lapse was settled by the first operation after expiry: attempts 0 -> 1, state pending"})
    s.call("tasks.next", {"worker": B_, "kinds": ["extract_chunk"]},
           {"items": [item(LEASE_FMT(LB, W_EXT, "agent-b"), 1)], "empty_reason": None}, caller="agent-b")
    s.call("tasks.release", {"work_item_id": W_EXT, "lease_id": LB, "reason": "error", "note": "model timeout"},
           {"work_item_id": W_EXT, "state": "pending", "attempts": 2}, caller="agent-b", note="reason error: back to the pool, counted")
    s.call("tasks.next", {"worker": A_, "kinds": ["extract_chunk"]},
           {"items": [item(LEASE_FMT(LC, W_EXT, "agent-a"), 2)], "empty_reason": None}, caller="agent-a")
    s.call("tasks.submit", {"work_item_id": W_EXT, "lease_id": LC, "response": {"facts": [{"predicate": "likes"}]}},
           {"work_item_id": W_EXT, "accepted": False, "state": "needs_attention", "attempts_used": 3, "attempts_left": 0,
            "issues": [{"path": "/facts/0/predicate", "code": "UNKNOWN_PREDICATE", "severity": "error", "message": "predicate 'likes' is not in the ontology",
                        "fix": {"action": "choose", "allowed_values": ["uses", "owns", "reports_to", "member_of", "status", "target_date", "replaces", "part_of", "depends_on", "related_to"],
                                "suggested_value": "owns", "instruction": "Use one of the allowed predicates."}}],
            "warnings": [], "effects": None, "next_work_item_ids": [], "receipt": rc()}, caller="agent-a",
           note="the third counted attempt: the lease is released (attempts_exhausted) and the item is dead until a person requeues it")
    s.call("tasks.status", {"doc_id": DOC},
           {"documents": [{"doc_id": DOC, "stage": "categorized", "chunks_total": 1, "extract_done": 0, "review_done": 0, "pending": 0, "leased": 0,
                           "needs_attention": 1, "reconcile_stale": False, "reopened": 0}],
            "attention": [{"work_item_id": W_EXT, "kind": "extract_chunk", "reason": "3 of 3 attempts used or released by the worker"}]})
    s.call("tasks.requeue", {"work_item_id": W_EXT}, {"work_item_id": W_EXT, "state": "pending", "attempts": 0},
           note="a person returns the dead item to the pool with a fresh attempt count")
    s.call("tasks.next", {"worker": B_, "kinds": ["extract_chunk"]},
           {"items": [item(LEASE_FMT("lse_dddddddddddddddd", W_EXT, "agent-b"), 0)], "empty_reason": None}, caller="agent-b")
    s.call("tasks.release", {"work_item_id": W_EXT, "lease_id": "lse_dddddddddddddddd", "reason": "cannot_do"},
           {"work_item_id": W_EXT, "state": "needs_attention", "attempts": 0}, caller="agent-b",
           note="cannot_do / too_large / privacy_block: the worker cannot or may not do it, a human decides (attempts unchanged)")
    return s.doc()


def step_contract():
    s = Script("step-contract", "The step contract: identity token, refusals of a stale or misdirected answer (no attempt counted), the empty-answer "
                                "proof, reopening one step (redo), guide versions, the commitments quality report.")
    tok = "3fa91c07"
    item = {**WORK_ITEM, "work_item_id": W_EXT, "template_id": "extract_chunk", "step_token": tok, "guide_version": "2.ab12cd",
            "guide_changed": False, "lease": LEASE_FMT(L2, W_EXT, "agent-a"), "depends_on": [W_CAT],
            "inputs": {"kind": "extract_chunk", "doc_id": DOC, "revision": 1, "chunk_id": CHK, "chunk_label": "c001"}, "prompt": PROMPT_X}
    s.call("tasks.next", {"worker": AGENT_A, "kinds": ["extract_chunk"], "guide_version": "2.ab12cd"}, {"items": [item], "empty_reason": None},
           caller="agent-a", note="the worker holds guide 2.ab12cd: the prompt is compact and relies on it; a different held version would set guide_changed")
    empty = {"facts": [], "records": [], "entities": [], "new_terms": [], "unresolved_mentions": []}

    def rejected(issues, used):
        return {"work_item_id": W_EXT, "accepted": False, "state": "leased", "attempts_used": used, "attempts_left": 3 - used, "issues": issues,
                "warnings": [], "effects": None, "next_work_item_ids": [], "receipt": rc()}
    s.call("tasks.submit", {"work_item_id": W_EXT, "lease_id": L2, "response": {}, "step_token": tok},
           rejected([{"path": "", "code": "EMPTY_OBJECT", "severity": "error", "message": "`{}` is not an answer for extract_chunk c001",
                      "fix": {"action": "replace", "allowed_values": None, "suggested_value": None,
                              "instruction": "Reply with the answer object (facts, records, entities, new_terms, unresolved_mentions) or, when the chunk holds "
                                             "nothing to add, with the coverage proof (nothing_missing + paragraphs_checked)."}}], 1), caller="agent-a")
    s.call("tasks.submit", {"work_item_id": W_EXT, "lease_id": L2, "response": empty, "step_token": tok},
           rejected([{"path": "", "code": "EMPTY_ANSWER", "severity": "error",
                      "message": "empty answer for extract_chunk c001 not accepted: no coverage proof",
                      "fix": {"action": "add", "allowed_values": None, "suggested_value": "nothing_missing=true, paragraphs_checked=3",
                              "instruction": "Add nothing_missing=true and paragraphs_checked: the number of paragraphs (blocks separated by blank lines) "
                                             "you read in this chunk (it has 3)."}}], 2), caller="agent-a",
           note="a chained or misdirected submit looks exactly like an empty answer, so it proves nothing")
    s.steps.append({"n": len(s.steps) + 1, "operation": "tasks.submit", "caller": "agent-a",
                    "request": {"work_item_id": W_EXT, "lease_id": L2, "response": {**empty, "nothing_missing": True, "paragraphs_checked": 3},
                                "step_token": "00000000", "idempotency_key": idem()}, "response": None,
                    "error": {"code": "STEP_TOKEN_MISMATCH", "message": "step_token 00000000 is not the current token 3fa91c07; nothing was stored",
                              "retryable": False, "retry_after_seconds": None, "issues": [], "docs": None, "details": None},
                    "note": "a token from an older step: refused without counting an attempt"})
    s.steps.append({"n": len(s.steps) + 1, "operation": "tasks.submit", "caller": "agent-a",
                    "request": {"work_item_id": W_EXT, "lease_id": L2,
                                "response": {**empty, "nothing_missing": True, "paragraphs_checked": 3, "step": "extract_chunk:c009"},
                                "step_token": tok, "idempotency_key": idem()}, "response": None,
                    "error": {"code": "STEP_MISMATCH", "message": "this answer is for step extract_chunk:c009 but the item is extract_chunk:c001",
                              "retryable": False, "retry_after_seconds": None, "issues": [], "docs": None, "details": None},
                    "note": "the answer names a different chunk than the leased item"})
    s.call("tasks.submit", {"work_item_id": W_EXT, "lease_id": L2, "step_token": tok, "guide_version": "2.ab12cd",
                            "response": {**empty, "nothing_missing": True, "paragraphs_checked": 3, "step": "extract_chunk:c001"}},
           {"work_item_id": W_EXT, "accepted": True, "state": "submitted", "attempts_used": 3, "attempts_left": 0, "issues": [], "warnings": [],
            "effects": {"facts_stored": 0, "facts_staged": 0, "records_stored": 0, "entities_proposed": 0, "terms_recorded": 0,
                        "clarifications_opened": 0, "owners_unverified": 0}, "next_work_item_ids": [W_REV], "receipt": rc()}, caller="agent-a",
           note="empty answer with the coverage proof is accepted; the step records guide_version and answered_at")
    s.call("tasks.redo", {"work_item_id": W_EXT, "reason": "the empty answer missed the last paragraph"},
           {"work_item_id": W_EXT, "state": "pending", "moved_response_id": "rsp_00112233aabbccdd", "dependents": [W_REV],
            "reconcile_stale": True, "step_token": "9c01ab52"}, note="only this step reopens; later answers stay and the reconcile output is marked stale")
    s.call("tasks.status", {"doc_id": DOC},
           {"documents": [{"doc_id": DOC, "stage": "extracted", "chunks_total": 1, "extract_done": 0, "review_done": 0, "pending": 1, "leased": 0,
                           "needs_attention": 0, "reconcile_stale": True, "reopened": 1}], "attention": []})
    s.call("tasks.stale_guide", {}, {"current_version": "2.ab12cd", "documents": [
        {"doc_id": DOC, "versions": [{"guide_version": "1.0f3a2b", "steps": 1}, {"guide_version": "2.ab12cd", "steps": 2}],
         "older": [{"guide_version": "1.0f3a2b", "steps": 1}], "unrecorded": 0}]})
    s.call("commitments.report", {"report": "quality"},
           {"report": "quality", "as_of": D0, "groups": [], "quality": {"records": 40, "owners_unverified": 3, "owners_fixed_by_layout": 5,
                                                                        "without_owner": 6, "unresolved_owner": 2}})
    return s.doc()


def operation_reference(covered):
    """One call per operation not shown in the narrative scenarios, using the operation's own examples."""
    from lib import SCHEMAS
    import gen_bindings
    s = Script("operation-reference", "A tour of the operations the narrative scenarios do not use. Requests and results are the operations' "
                                      "own valid examples (not a coherent story).")
    for oid in gen_bindings.op_ids():
        if oid in covered:
            continue
        o = OPS[oid]
        req = dict(SCHEMAS[o["request"]]["valid"])
        res = SCHEMAS[o["result"]]["valid"]
        s.call(oid, req, dict(res) if isinstance(res, dict) else res, note=o["summary"])
    return s.doc()


def run(spec: Path):
    out = spec / "examples" / "scenarios"
    out.mkdir(parents=True, exist_ok=True)
    reg = Registry(spec / "schemas")
    problems = []
    docs = [fn() for fn in (extract_document, lookup_and_auto, errors_and_idempotency, step_contract, lease_attempts)]
    docs.append(operation_reference({st["operation"] for d in docs for st in d["steps"]}))
    for sc in docs:
        errs = check(sc, "Scenario.json", reg)
        problems += [f"scenario {sc['name']}: {e}" for e in errs[:5]]
        for st in sc["steps"]:
            o = OPS[st["operation"]]
            for e in check(st["request"], o["request"] + ".json", reg)[:3]:
                problems.append(f"scenario {sc['name']} step {st['n']} request: {e}")
            if st["response"] is not None:
                for e in check(st["response"], o["result"] + ".json", reg)[:3]:
                    problems.append(f"scenario {sc['name']} step {st['n']} response: {e}")
        (out / f"{sc['name']}.json").write_text(json.dumps(sc, indent=2, ensure_ascii=False) + "\n")
    return problems
