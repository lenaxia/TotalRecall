#!/usr/bin/env python3
"""Generate the `api` area: schemas/api/{common,error}.schema.json, schemas/api/ops/<op>.{request,response}.schema.json,
schemas/api/http/*.schema.json.

  /usr/bin/python3 tools/gen_api.py [--repo REPO_ROOT]

Inputs (read-only): the OPS table of rust/crates/tks-l1/src/ops.rs (parsed), the key types of tools/api_spec.py (read off the
code), the error registry of rust/crates/tks-core/src/error.rs (parsed), and the recorded results of
conformance/cases/l1.session+r2.jsonl and l1.scale_session+r2.jsonl (to infer the result shapes the code does not fix in one place).
"""
from __future__ import annotations

import json
import os
import re
import sys
from collections import Counter, OrderedDict
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import api_spec as S  # noqa: E402

if "--repo" in sys.argv:
    S.REPO = os.path.expanduser(sys.argv[sys.argv.index("--repo") + 1])
REPO = S.REPO
ROOT = HERE.parent
OUT = ROOT / "schemas" / "api"
BASE = "https://schemas.tks.invalid/v1/api/"
DRAFT = "https://json-schema.org/draft/2020-12/schema"
C = S.C
WARN: list = []


# ------------------------------------------------------------------------------------------------ source lines
_FILES: dict = {}


def src_lines(rel: str):
    if rel not in _FILES:
        _FILES[rel] = open(os.path.join(REPO, "rust/crates", rel)).read().split("\n")
    return _FILES[rel]


def fix_source(src: str, key: str) -> str:
    """`crate/src/f.rs:N`: move N to the nearest line (within 60) that names `"key"`; keep N when none does."""
    rel, _, n = src.rpartition(":")
    n = int(n)
    lines = src_lines(rel)
    needle = f'"{key}"'
    for d in range(0, 61):
        for ln in (n + d, n - d):
            if 1 <= ln <= len(lines) and needle in lines[ln - 1]:
                return f"rust/crates/{rel}:{ln}"
    WARN.append(f"{src}: no line names {needle} near it")
    return f"rust/crates/{rel}:{n}"


def line_of(rel: str, needle: str, start: int = 1) -> int:
    lines = src_lines(rel)
    for i in range(start - 1, len(lines)):
        if needle in lines[i]:
            return i + 1
    WARN.append(f"{rel}: {needle!r} not found")
    return start


# ------------------------------------------------------------------------------------------------ error registry
def error_registry():
    text = open(os.path.join(REPO, "rust/crates/tks-core/src/error.rs")).read()
    rows = re.findall(r'^\s+(\w+), "([A-Z_]+)", (\d+), (true|false), (\w+), (true|false);', text, re.M)
    return [dict(code=r[1], status=int(r[2]), retryable=r[3] == "true", category=r[4].lower(), issue=r[5] == "true") for r in rows]


# ------------------------------------------------------------------------------------------------ common.schema.json
def falsy_variants():
    return [{"type": "null"}, {"const": False}, {"const": 0}, {"const": ""},
            {"type": "array", "maxItems": 0}, {"type": "object", "maxProperties": 0}]


def common(codes):
    L1 = "rust/crates/tks-l1/src/ops.rs"
    RULES = "rust/crates/tks-l1/src/rules.rs"
    d = OrderedDict()
    d["any"] = {"description": "Any JSON value: the code reads the key leniently (or not at all) and never refuses it.",
                "x-note": "the key is still subject to the unknown-key check of the dispatcher"}
    d["ignored"] = {"description": "Accepted by the dispatcher (listed in OPS) but never read by the handler.",
                    "x-note": "see notes/api-mismatches.md"}
    d["flag"] = {"description": "A flag read with Python truthiness: absent / null / false / 0 / \"\" / [] / {} mean false (or the "
                                "default), anything else true. Send a boolean.",
                 "x-intended-type": "boolean"}
    d["falsy"] = {"description": "A value Python reads as false.", "anyOf": falsy_variants()}
    d["falsy_not_null"] = {"description": "A falsy value other than null.", "anyOf": falsy_variants()[1:]}
    d["bool_or_null"] = {"description": "true, false, or null (= absent); any other type is INVALID_REQUEST.",
                         "type": ["boolean", "null"], "x-source": "rust/crates/tks-engine/src/read.rs:178"}
    d["string"] = {"description": "A string (any other type is INVALID_REQUEST `<key> must be a string`).", "type": "string"}
    d["strings"] = {"description": "A list of strings.", "type": "array", "items": {"type": "string"},
                    "x-source": "rust/crates/tks-review/src/ops.rs:47"}
    d["string_or_null"] = {"description": "A string or null (= absent); any other type is INVALID_REQUEST.",
                           "type": ["string", "null"], "x-source": "rust/crates/tks-engine/src/read.rs:169"}
    d["loose_text"] = {"description": "Text the handler reads as a string; a value of another type is converted (Python str) or "
                                      "treated as absent, never refused. Send a string.", "x-intended-type": "string"}
    d["string_list"] = {"description": "A list of strings or null (= absent).",
                        "anyOf": [{"type": "array", "items": {"type": "string"}}, {"type": "null"}],
                        "x-source": f"{L1}:{line_of('tks-l1/src/ops.rs', 'fn strings(&self')}"}
    d["doc_id_list"] = {"description": "A list of non-empty document ids or null (= absent).",
                        "anyOf": [{"type": "array", "items": {"type": "string", "minLength": 1}}, {"type": "null"}],
                        "x-source": f"{L1}:{line_of('tks-l1/src/ops.rs', 'fn id_list')}"}
    d["int_or_null"] = {"description": "An integer or null (a float or a boolean is INVALID_REQUEST).", "type": ["integer", "null"],
                        "x-source": f"{L1}:{line_of('tks-l1/src/ops.rs', 'fn int(&self')}"}
    d["int_ge0_or_null"] = {"description": "An integer >= 0 or null; 0 means the default.",
                            "anyOf": [{"type": "integer", "minimum": 0}, {"type": "null"}],
                            "x-source": f"{L1}:{line_of('tks-l1/src/ops.rs', 'fn usize_arg')}"}
    d["int_ge1_or_null"] = {"description": "An integer >= 1 or null (= the default). Upper bounds that depend on the data (the current "
                                           "revision) are checked by the handler.",
                            "anyOf": [{"type": "integer", "minimum": 1}, {"type": "null"}]}
    d["loose_int"] = {"description": "An integer read leniently (a numeric string parses, a falsy value or anything else gives the "
                                     "default); the handler clamps it to its range.", "x-intended-type": "integer"}
    d["limit_clamped"] = {"description": "An integer >= 1 or null (= the operation's default); values above 200 are lowered to 200.",
                          "anyOf": [{"type": "integer", "minimum": 1}, {"type": "null"}],
                          "x-source": "rust/crates/tks-search/src/args.rs:34"}
    for mx in (50, 200, 500):
        d[f"limit_1_{mx}"] = {"description": f"An integer from 1 to {mx}, or null (= the operation's default). 0, a negative or "
                                            f"larger number, a fraction, a boolean or a string is INVALID_REQUEST with details.path "
                                            f"`limit` (D26: one limit rule; nothing is lowered).",
                              "anyOf": [{"type": "integer", "minimum": 1, "maximum": mx}, {"type": "null"}],
                              "x-source": f"{RULES}:{line_of('tks-l1/src/rules.rs', 'pub fn limit_max')}"}
    d["offset"] = {"description": "An integer >= 0 or null (= 0).", "anyOf": [{"type": "integer", "minimum": 0}, {"type": "null"}],
                   "x-source": "rust/crates/tks-search/src/args.rs:48"}
    d["offset_loose"] = {"description": "`int(offset or 0)`: an integer >= 0, a boolean, a float (truncated) or a numeric string; null "
                                        "and \"\" are 0; a negative value is refused.",
                         "anyOf": [{"type": "integer", "minimum": 0}, {"type": "boolean"}, {"type": "null"},
                                   {"type": "number", "exclusiveMinimum": -1},
                                   {"type": "string", "pattern": "^\\s*(\\+?[0-9]+)?\\s*$"}],
                         "x-source": "rust/crates/tks-history/src/util.rs:86"}
    d["cursor"] = {"description": "A `next_cursor` value (`o<offset>`), \"\" or null (= the first page). It wins over `offset`.",
                   "anyOf": [{"type": "string", "pattern": "^(o[0-9]+)?$"}, {"type": "null"}],
                   "x-source": "rust/crates/tks-engine/src/read.rs:201"}
    d["cursor_asks"] = {"description": "commitments.asks: a `next_cursor` value (`o<offset>`); any falsy value is the first page.",
                        "anyOf": [{"type": "string", "pattern": "^(o[0-9]+)?$"}] + falsy_variants(),
                        "x-source": "rust/crates/tks-asks/src/view.rs:1278"}
    d["iso_date"] = {"description": "A calendar date YYYY-MM-DD (checked as a real date).", "type": "string",
                     "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$", "format": "date",
                     "x-source": "rust/crates/tks-dates/src/lib.rs:207"}
    d["date_opt"] = {"description": "A calendar date YYYY-MM-DD, or \"\" / null (= absent).",
                     "anyOf": [{"$ref": "#/$defs/iso_date"}, {"const": ""}, {"type": "null"}],
                     "x-source": "rust/crates/tks-search/src/args.rs:24"}
    d["nd_date"] = {"description": "documents.put `date`: ten characters `DDDD-DD-DD` where D is a decimal digit; the calendar is not "
                                   "checked (2030-02-30 passes).", "type": "string",
                    "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$",
                    "x-source": f"{L1}:{line_of('tks-l1/src/ops.rs', 'fn is_nd_date')}",
                    "x-note": "the code accepts any Unicode decimal digit (category Nd); the pattern admits ASCII digits only"}
    d["document_text"] = {"description": "Document text with at least one non-space character; more than 1,048,576 characters is "
                                         "TOO_LARGE (not INVALID_REQUEST).", "type": "string", "pattern": "\\S",
                          "maxLength": 1048576, "x-source": f"{L1}:{line_of('tks-l1/src/ops.rs', 'text must be a non-empty string')}"}
    d["fidelity"] = {"type": "string", "enum": S.FIDELITIES, "description": "How the text was produced."}
    d["fidelity_opt"] = {"description": "A fidelity, or a falsy value for the default STT_SUMMARY.",
                         "anyOf": [{"$ref": "#/$defs/fidelity"}] + falsy_variants(),
                         "x-source": f"{L1}:{line_of('tks-l1/src/ops.rs', 'fidelity must be one of')}"}
    d["doc_flag"] = {"type": "string", "enum": S.DOC_FLAGS,
                     "description": "A document flag; possible_hr is still accepted and dropped (HR-0)."}
    d["doc_flags"] = {"description": "A list of distinct document flags, or a falsy value (none).",
                      "anyOf": [{"type": "array", "items": {"$ref": "#/$defs/doc_flag"}, "uniqueItems": True, "maxItems": 4}]
                      + falsy_variants(),
                      "x-source": f"{L1}:{line_of('tks-l1/src/ops.rs', 'fn check_flags')}"}
    d["doc_spec"] = {"description": "Which documents: a document id or title words, a list of them, or null (all). An empty list (or "
                                    "a list of blanks) is all.",
                     "anyOf": [{"type": "null"}, {"type": "string"}, {"type": "array", "items": {"type": "string"}}],
                     "x-source": "rust/crates/tks-engine/src/read.rs:887"}
    d["include_doc"] = {"description": "facts.query `include`: \"doc\" (the default when the key is absent or null), \"\" for bare rows; "
                                       "a list or comma string of the same.",
                        "anyOf": [{"type": "null"}, {"type": "string", "pattern": "^(\\s*[Dd][Oo][Cc]\\s*)?(,(\\s*[Dd][Oo][Cc]\\s*)?)*$"},
                                  {"type": "array", "items": {"type": "string", "pattern": "^\\s*[Dd][Oo][Cc]\\s*$"}}],
                        "x-source": "rust/crates/tks-engine/src/retrieve.rs:64"}
    d["step_token"] = {"description": "The work item's step token: 8 lower-case hex characters, or null.",
                       "anyOf": [{"type": "string", "pattern": "^[0-9a-f]{8}$"}, {"type": "null"}],
                       "x-source": f"{L1}:{line_of('tks-l1/src/ops.rs', 'step_token must be 8 lower-case hex')}"}
    d["worker"] = {"description": "Who leases: an id string, or an object with `id` (1..128 characters), `kind` (agent | script | "
                                  "human, default script) and `model`; other keys are ignored.",
                   "anyOf": [{"type": "string", "minLength": 1, "maxLength": 128},
                             {"type": "object", "properties": {
                                 "id": {"type": "string", "minLength": 1, "maxLength": 128},
                                 "kind": {"type": "string", "enum": ["agent", "script", "human"]},
                                 "model": {"description": "recorded as given"}},
                              "required": ["id"], "additionalProperties": True, "x-extensible": True,
                              "x-reason": "worker_ref keeps id, kind and model and drops the rest"}],
                   "x-source": "rust/crates/tks-tasks/src/tasks.rs:110"}
    d["actor"] = {"description": "Who performs the call (D25; audit only, not authentication): an object with `id` (1..128 "
                                 "characters) and the optional `kind` (human | agent | script | system) and `on_behalf_of` (1..128 "
                                 "characters), or the id alone as a string. Recorded in the receipt and as the actor of the registry "
                                 "events the call writes; tasks.submit reads `id` as who wrote the answer. Not part of the request an "
                                 "idempotency key is checked against.",
                  "type": ["string", "object"], "minLength": 1, "maxLength": 128,
                  "properties": {"id": {"type": "string", "minLength": 1, "maxLength": 128},
                                 "kind": {"type": "string", "enum": ["human", "agent", "script", "system"]},
                                 "on_behalf_of": {"type": ["string", "null"], "minLength": 1, "maxLength": 128}},
                  "required": ["id"], "additionalProperties": False,
                  "x-source": f"{RULES}:{line_of('tks-l1/src/rules.rs', 'pub fn actor_ref')}"}
    d["idempotency_key"] = {"description": "8..128 characters of [A-Za-z0-9._:-]. Required on every mutating operation; the same key "
                                           "with the same request replays the stored result, with a different request is "
                                           "IDEMPOTENCY_MISMATCH.",
                            "type": "string", "minLength": 8, "maxLength": 128, "pattern": "^[A-Za-z0-9._:-]{8,128}$",
                            "x-source": f"{L1}:{line_of('tks-l1/src/ops.rs', 'fn key_ok')}"}
    d["clarification_action"] = {"description": "`alias:<entity id>` | `new:<Type>:<entity id>` | `noise`.", "type": "string",
                                 "pattern": "^(alias:[\\s\\S]*|new:[^:]*:[\\s\\S]*|noise)$",
                                 "x-source": "rust/crates/tks-engine/src/facade.rs:647"}
    d["pack_index"] = {"description": "The `index` of a clarifications.pack answer: entries with `id`, non-empty `members` and "
                                      "`choices` [{label, answer}]; `head` and `type_guess` are kept; other keys are ignored.",
                       "type": "array", "items": {
                           "type": "object", "properties": {
                               "id": {"type": "string"},
                               "members": {"type": "array", "minItems": 1},
                               "choices": {"type": "array", "items": {
                                   "type": "object", "properties": {"label": {"description": "read as a string (else \"\")"},
                                                                    "answer": {}},
                                   "additionalProperties": True, "x-extensible": True, "x-reason": "only label and answer are read"}},
                               "head": {}, "type_guess": {}},
                           "required": ["id", "members", "choices"], "additionalProperties": True, "x-extensible": True,
                           "x-reason": "only id, members, choices, head and type_guess are read"},
                       "x-source": f"{L1}:{line_of('tks-l1/src/ops.rs', 'an index entry needs id, members and choices')}"}
    d["pack_answers"] = {"description": "Answers: entries with `id` and a truthy `choice` (a choice label) and/or `other` (free text).",
                         "type": "array", "items": {
                             "type": "object", "properties": {"id": {"type": "string"}, "choice": {}, "other": {}},
                             "required": ["id"], "additionalProperties": True, "x-extensible": True,
                             "x-reason": "only id, choice and other are read"},
                         "x-source": f"{L1}:{line_of('tks-l1/src/ops.rs', 'an answer needs an id')}"}
    # results
    d["receipt"] = {"description": "The proof of one keyed call: added to the result of a mutating operation called with an "
                                   "idempotency_key. On a replay `replayed` is true and `at` is the time of the first call.",
                    "type": "object", "properties": {
                        "idempotency_key": {"$ref": "#/$defs/idempotency_key"},
                        "replayed": {"type": "boolean"},
                        "audit_id": {"$ref": "#/$defs/audit_id"},
                        "at": {"$ref": "#/$defs/timestamp"},
                        "actor": {"type": "object", "description": "D25: who the effect was recorded for (the actor of the first "
                                                                   "call, also on a replay); present when that call named one",
                                  "properties": {"id": {"type": "string", "minLength": 1, "maxLength": 128},
                                                 "kind": {"type": "string", "enum": ["human", "agent", "script", "system"]},
                                                 "on_behalf_of": {"type": "string", "minLength": 1, "maxLength": 128}},
                                  "required": ["id"], "additionalProperties": False}},
                    "required": ["idempotency_key", "replayed", "audit_id", "at"], "additionalProperties": False,
                    "x-source": "rust/crates/tks-tasks/src/facade.rs:23"}
    d["audit_id"] = {"description": "`aud_` + the first 16 hex of sha256(canonical JSON [\"audit\", operation, key, request_sha256]).",
                     "type": "string", "pattern": "^aud_[0-9a-f]{16}$",
                     "x-source": "rust/crates/tks-workspace/src/idempotency.rs:57"}
    d["timestamp"] = {"description": "UTC time `YYYY-MM-DDTHH:MM:SSZ` (the workspace clock).", "type": "string",
                      "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]{1,6})?Z$", "format": "date-time"}
    d["doc_id"] = {"description": "A document id: `doc_` + 24 lower-case hex for documents.put; legacy facade documents keep the id "
                                  "their caller gave.", "type": "string", "minLength": 1}
    d["entity_id"] = {"description": "An entity id (the registry's slug, e.g. `lantern`; provisional ids start with `anchor:`).",
                      "type": "string", "minLength": 1}
    d["work_item_id"] = {"type": "string", "pattern": "^wi_[0-9a-f]{16}$", "description": "`wi_` + 16 hex"}
    d["next_cursor"] = {"description": "The cursor of the next page (`o<offset>`), null on the last page.",
                        "anyOf": [{"type": "string", "pattern": "^o[0-9]+$"}, {"type": "null"}]}
    d["document"] = {"description": "A document as documents.put / get / flag return it (`_document_json`). `flags` is sorted, never "
                                    "holds possible_hr; `possible_hr` is therefore false; `state` is always active.",
                     "type": "object", "properties": {
                         "doc_id": {"$ref": "#/$defs/doc_id"},
                         "external_key": {"type": ["string", "null"]},
                         "fidelity": {"anyOf": [{"$ref": "#/$defs/fidelity"}, {"type": ["string", "null"]}]},
                         "date": {"type": ["string", "null"]},
                         "title": {"type": ["string", "null"]},
                         "possible_hr": {"type": "boolean"},
                         "flags": {"type": "array", "items": {"$ref": "#/$defs/doc_flag"}},
                         "revision": {"type": "integer", "minimum": 1},
                         "state": {"const": "active"}},
                     "required": ["doc_id", "external_key", "fidelity", "date", "title", "possible_hr", "flags", "revision", "state"],
                     "additionalProperties": False,
                     "x-source": f"{L1}:{line_of('tks-l1/src/ops.rs', 'fn document_json')}"}
    d["error_code"] = {"description": "Every code of the error registry (tks_core::ErrorCode, `spec/errors.json`).", "type": "string",
                       "enum": [c["code"] for c in codes], "x-source": "rust/crates/tks-core/src/error.rs:86"}
    d["error_code_http_status"] = {
        "description": "HTTP status of each code (the status an error envelope is sent with).", "x-status": [[c["code"], c["status"]] for c in codes],
        "x-retryable": [c["code"] for c in codes if c["retryable"]],
        "x-issue-codes": [c["code"] for c in codes if c["issue"]]}
    d["validation_issue"] = {
        "description": "One problem of a submitted answer (`tks_core::ValidationIssue`, serde deny_unknown_fields). Its code is one of "
                       "the issue codes (x-issue-codes).",
        "type": "object", "properties": {
            "path": {"type": "string"}, "code": {"$ref": "#/$defs/error_code"},
            "severity": {"type": "string", "enum": ["error", "warning"]}, "message": {"type": "string"},
            "fix": {"type": "object", "properties": {
                "action": {"type": "string", "enum": ["replace", "remove", "add", "choose", "requote", "retry_later", "none"]},
                "allowed_values": {"type": ["array", "null"], "items": {"type": "string"}},
                "suggested_value": {"type": ["string", "null"]}, "instruction": {"type": "string"}},
                "required": ["action", "allowed_values", "suggested_value", "instruction"], "additionalProperties": False}},
        "required": ["path", "code", "severity", "message", "fix"], "additionalProperties": False,
        "x-source": "rust/crates/tks-core/src/error.rs:209"}
    return {"$schema": DRAFT, "$id": BASE + "common.schema.json", "title": "api common definitions",
            "description": "Shared definitions of the Level-1 API (requests, results, the error envelope), as the Rust code checks and "
                           "writes them.", "x-library": True, "x-source": "rust/crates/tks-l1/src/ops.rs", "$defs": d}


def error_schema():
    L1 = "rust/crates/tks-l1/src/error.rs"
    return {
        "$schema": DRAFT, "$id": BASE + "error.schema.json", "title": "error envelope",
        "description": "What every surface (the dispatcher, HTTP, the SDK) returns for a failed call: all seven properties, always "
                       "present. `message` is never empty (the code when the message is) and cut at 500 characters; `retryable` is "
                       "the registry flag of the code; `docs` is always null today; `details` is an object or null; `issues` lists "
                       "ValidationIssue objects (empty for request errors). HTTP sends it with the code's status and, when "
                       "retry_after_seconds > 0, a Retry-After header.",
        "x-source": f"{L1}:{line_of('tks-l1/src/error.rs', 'pub fn envelope')}",
        "type": "object",
        "properties": {
            "code": {"anyOf": [{"$ref": "common.schema.json#/$defs/error_code"}, {"const": "TRANSPORT"}],
                     "description": "a registry code; TRANSPORT only in an SDK client's own error (the call did not reach the server "
                                    "or its answer was unreadable), never on the wire"},
            "message": {"type": "string", "minLength": 1, "maxLength": 500},
            "retryable": {"type": "boolean"},
            "retry_after_seconds": {"type": ["integer", "null"], "minimum": 0},
            "issues": {"type": "array", "items": {"$ref": "common.schema.json#/$defs/validation_issue"}},
            "docs": {"type": ["string", "null"]},
            "details": {"anyOf": [{"type": "null"}, {"$ref": "#/$defs/details"}]},
        },
        "required": ["code", "message", "retryable", "retry_after_seconds", "issues", "docs", "details"],
        "additionalProperties": False,
        "$defs": {"details": {
            "description": "Free-form context. Keys the code sets: `path` (the offending request key of every refusal, D26: "
                           "`actor.id` for a nested one), `unknown` (sorted unknown keys), `operation`, `pending`, "
                           "`idempotency_key`, `doc_id`, `event_id`, `decision_id`, `audit_id`, `fix` (a hint text).",
            "type": "object", "properties": {
                "path": {"type": "string"},
                "unknown": {"type": "array", "items": {"type": "string"}}, "operation": {"type": "string"},
                "pending": {"type": "string"}, "idempotency_key": {"type": "string"}, "fix": {"type": "string"}},
            "additionalProperties": True, "x-extensible": True,
            "x-reason": "each failure adds its own context keys"}},
    }


# ------------------------------------------------------------------------------------------------ requests
def request_schema(op):
    n = op["name"]
    over = S.KEYS_BY_OP.get(n, {})
    keys = op["required"] + op["optional"] + (["idempotency_key", "actor"] if op["mutating"] else [])
    props, required = OrderedDict(), []
    for k in keys:
        if k in over:
            t, src = over[k]
            t = dict(t)
            t.setdefault("x-source", fix_source(src, k))
        elif k in S.KEY_DEFAULT:
            t = dict(S.KEY_DEFAULT[k])
        else:
            raise SystemExit(f"no type for {n}.{k}: add it to tools/api_spec.py")
        if k in op["required"]:
            t = {"allOf": [t, {"not": {"type": "null"}}], "description": "required: present and not null"}
            required.append(k)
        props[k] = t
    if op["mutating"]:
        required.append("idempotency_key")
    sch = OrderedDict([
        ("$schema", DRAFT), ("$id", f"{BASE}ops/{n}.request.schema.json"), ("title", f"{n} request"),
        ("description", f"{S.SUMMARY[n]} Keys: exactly those of the OPS table (an unknown key is INVALID_REQUEST with "
                        f"details.unknown); a required key must be present and not null"
                        + ("; mutating: idempotency_key is required (Dispatcher.require_keys, on by default) and `actor` is "
                           "accepted" if op["mutating"] else "; read-only: idempotency_key is an unknown key here") + "."),
        ("x-source", f"rust/crates/tks-l1/src/ops.rs:{op['line']}"),
        ("x-operation", n), ("x-mutating", op["mutating"]), ("x-shape", op["shape"].lower()),
        ("type", "object"), ("properties", props), ("required", required), ("additionalProperties", False),
    ])
    rules = S.REQUEST_RULES.get(n)
    if rules:
        sch["allOf"] = rules[0]
        sch["x-rules-source"] = "rust/crates/" + rules[1]
    return sch


# ------------------------------------------------------------------------------------------------ responses
def load_recorded():
    out: dict = {}
    for fn in ("l1.session+r2.jsonl", "l1.scale_session+r2.jsonl"):
        p = os.path.join(REPO, "conformance/cases", fn)
        for line in open(p):
            d = json.loads(line)
            ins = d.get("input", {}).get("calls", [])
            res = d.get("expected", {}).get("result")
            if not isinstance(res, dict):
                continue
            for i, call in enumerate(res.get("calls", [])):
                a = ins[i] if i < len(ins) else {}
                out.setdefault(call["op"], []).append(
                    {"case": d["id"], "args": a.get("args"), "result": call.get("result"), "error": call.get("error")})
    return out


def is_digest(v):
    return isinstance(v, dict) and "sha256" in v and "bytes" in v


def jtype(v):
    if v is None:
        return "null"
    if isinstance(v, bool):
        return "boolean"
    if isinstance(v, int):
        return "integer"
    if isinstance(v, float):
        return "number"
    if isinstance(v, str):
        return "string"
    if isinstance(v, list):
        return "array"
    return "object"


def infer(values, depth=0, top=False):
    """A schema for the recorded values: types, object keys (required = in every sample, only at depth <= 1), array items."""
    types = Counter(jtype(v) for v in values)
    ts = sorted(types)
    if "integer" in ts and "number" in ts:
        ts.remove("integer")
    sch: dict = {"type": ts[0] if len(ts) == 1 else ts}
    objs = [v for v in values if isinstance(v, dict)]
    allkeys = {k for o in objs for k in o}
    if objs and any(not re.fullmatch(r"[a-z][a-z0-9_]*", k) or re.match(r"^(doc|wi|aud|ent|lease|ls|rec|fact)_[0-9a-f]{6,}", k)
                    for k in allkeys):
        # a map keyed by data (aliases, ids, slots): no property names, one schema for every value
        sch["additionalProperties"] = infer([x for o in objs for x in o.values()], depth + 1) if any(objs) else True
        sch["x-extensible"] = True
        sch["x-map"] = "keys are data (names, ids, slots)"
    elif objs and depth < 4:
        keys = OrderedDict()
        for o in objs:
            for k in o:
                keys.setdefault(k, []).append(o[k])
        sch["properties"] = OrderedDict((k, infer(vs, depth + 1)) for k, vs in keys.items())
        if depth <= 1:
            req = [k for k in keys if all(k in o for o in objs)]
            if req:
                sch["required"] = req
        sch["additionalProperties"] = True
        sch["x-extensible"] = True
        if not top:
            sch["x-reason"] = "shape inferred from recorded results; other paths may add keys"
    arrs = [x for v in values if isinstance(v, list) for x in v]
    if "array" in ts and arrs and depth < 4:
        sch["items"] = infer(arrs, depth + 1)
    return sch


def obj(props, required=None, closed=True, reason=None, **kw):
    d = OrderedDict([("type", "object"), ("properties", OrderedDict(props))])
    d["required"] = list(props) if required is None else required
    d["additionalProperties"] = not closed
    if not closed:
        d["x-extensible"] = True
        d["x-reason"] = reason or "open"
    d.update(kw)
    return d


R = lambda name: {"$ref": "../common.schema.json#/$defs/" + name}  # noqa: E731
INT0 = {"type": "integer", "minimum": 0}


def hand_results(rec):
    """Results whose top-level shape is written in one place (a json! literal); `None` = infer."""
    L1 = "tks-l1/src/ops.rs"
    h: dict = {}

    def src(rel, needle):
        return f"rust/crates/{rel}:{line_of(rel, needle)}"

    h["workspace.capabilities"] = (obj({
        "spec_version": {"const": "1.0.0-draft.1"}, "supported_majors": {"type": "array", "items": {"type": "integer"}},
        "storage_schema_version": {"type": "integer"}, "ontology_version": {"type": ["string", "integer"]},
        "implementation": {"const": "tks-rust"},
        "operations": {"type": "array", "items": {"type": "string"}, "description": "spec-shaped operations, sorted"},
        "poc_shaped": {"type": "array", "items": {"type": "string"}, "description": "facade-shaped operations, sorted"},
        "extensions": {"type": "array", "items": {"type": "string", "pattern": "^poc\\."}, "description": "the poc.* operations"},
        "work_item_kinds": {"type": "array", "items": {"type": "string"}},
        "limits": obj({"request_bytes": {"const": 2097152}, "document_chars": {"const": 1048576},
                       "idempotency_key": {"type": "array", "items": {"type": "integer"}, "minItems": 2, "maxItems": 2}})}),
        src(L1, "fn capabilities"))
    h["workspace.stats"] = (obj({k: INT0 for k in ("facts", "staged", "entities", "pending", "contested")}),
                            src("tks-engine/src/facade.rs", "pub fn stats"))
    put = OrderedDict([("document", R("document")), ("created", {"type": "boolean"}), ("revision_changed", {"type": "boolean"}),
                       ("chunks", {"const": 0, "description": "always 0: chunks are counted by documents.revisions"}),
                       ("revision_diff", {"type": "object", "description": "present when a new revision replaced the text",
                                          "additionalProperties": True, "x-extensible": True,
                                          "x-reason": "built by tks_engine::revisions::put_document"})])
    h["documents.put"] = (obj(put, required=["document", "created", "revision_changed", "chunks"]), src(L1, "\"revision_changed\":"))
    h["documents.get"] = (obj({
        "document": R("document"), "revision": {"type": "integer", "minimum": 1},
        "text": {"type": ["string", "null"], "description": "only with include_text"},
        "chunks": {"type": ["array", "null"], "description": "only with include_chunks",
                   "items": {"type": "object", "additionalProperties": True, "x-extensible": True,
                             "x-reason": "tks_engine::revisions::chunk_list"}}}), src(L1, "fn documents_get"))
    rev_item = obj(OrderedDict([("revision", {"type": "integer", "minimum": 1}), ("text_sha256", {"type": ["string", "null"]}),
                                ("raw_sha256", {"type": ["string", "null"]}), ("anchor_date", {"type": ["string", "null"]}),
                                ("ingested_at", {"type": ["string", "null"]}),
                                ("supersedes_revision", {"type": ["integer", "null"]}), ("chars", {"type": ["integer", "null"]}),
                                ("current", {"type": "boolean"}),
                                ("chunks", {"type": "object", "additionalProperties": True, "x-extensible": True,
                                            "x-reason": "chunk counts of a revision >= 2"}),
                                ("text", {"type": ["string", "null"], "description": "only with include_text"})]),
                   required=["revision", "text_sha256", "raw_sha256", "anchor_date", "ingested_at", "supersedes_revision", "chars",
                             "current"])
    h["documents.revisions"] = (obj(OrderedDict([
        ("doc_id", R("doc_id")), ("external_key", {"type": ["string", "null"]}),
        ("current_revision", {"type": "integer", "minimum": 1}), ("revisions", {"type": "array", "items": rev_item}),
        ("flags", {"type": "array", "items": {"type": "string"}, "minItems": 1, "description": "present when the document is flagged"})]),
        required=["doc_id", "external_key", "current_revision", "revisions"]), src(L1, "fn documents_revisions"))
    h["documents.flag"] = (obj({"document": R("document")}), src(L1, "fn documents_flag"))
    h["documents.list"] = (obj(OrderedDict([
        ("items", infer([x for c in rec.get("documents.list", []) if isinstance(c["result"], dict)
                         for x in [c["result"].get("items", [])]] or [[]], 1)),
        ("total", INT0), ("limit_applied", {"type": "integer", "minimum": 1}), ("offset", INT0),
        ("truncated", {"type": "boolean"}), ("next_cursor", R("next_cursor"))])), src("tks-engine/src/read.rs", "\"limit_applied\": lim"))
    zero = {"type": "integer"}
    recon = OrderedDict([("dry_run", {"const": True}), ("documents", {"type": "array", "description": "dry_run: the plan per document"}),
                         ("documents_reconciled", INT0), ("facts_stored", zero), ("facts_staged", zero), ("records_stored", zero),
                         ("records_merged", zero), ("derived_facts", zero), ("clarifications_opened", INT0),
                         ("owners_unverified", {"const": 0}), ("owners_fixed_by_layout", {"const": 0}),
                         ("auto_decisions", {"type": "array", "maxItems": 0}),
                         ("issues", {"type": "array", "maxItems": 200, "items": obj(OrderedDict([
                             ("path", {"type": "string"}), ("code", {"type": "string"}), ("severity", {"const": "error"}),
                             ("message", {"type": "string"}), ("fix", {"type": "null"})]))}),
                         ("complete", {"type": "boolean"})])
    h["tasks.reconcile"] = (obj(recon, required=[k for k in recon if k not in ("dry_run", "documents")]), src(L1, "fn tasks_reconcile"))
    sugg = obj({"entity_id": {"type": "string"}, "score": {"type": "number"}, "band": {"type": ["string", "null"]},
                "reasons": {"type": "array"}})
    ev = obj({"quote": {"type": ["string", "null"]}, "doc": {}, "source": {}})
    qitem = obj(OrderedDict([("members", {"type": "array", "items": {"type": "string"}}), ("type_guess", {"type": ["string", "null"]}),
                             ("impact", {"type": "number"}), ("docs", INT0), ("facts", INT0), ("facts_alone", {}), ("owners", INT0),
                             ("subjects", INT0), ("suggestions", {"type": "array", "items": sugg}),
                             ("evidence", {"type": "array", "items": ev})]))
    h["clarifications.queue"] = (obj({"items": {"type": "array", "items": qitem}, "next_cursor": {"type": "null"},
                                      "totals": obj({k: INT0 for k in ("clarification_groups", "contested_slots", "type_conflicts",
                                                                        "auto_review", "stale_decisions", "held_facts")})}),
                                 src(L1, "fn queue_compute"))
    choice = obj({"label": {"type": "string"}, "answer": {}})
    idx = obj({"id": {"type": "string"}, "members": {"type": "array"}, "head": {}, "type_guess": {},
               "choices": {"type": "array", "items": choice}})
    h["clarifications.pack"] = (obj(OrderedDict([
        ("questions", {"type": "array", "items": {"type": "object", "required": ["id", "text"], "additionalProperties": True,
                                                  "x-extensible": True, "x-reason": "kind all / commitment packs add keys",
                                                  "properties": {"id": {"type": "string"}, "text": {"type": "string"},
                                                                 "choices": {}}}}),
        ("index", {"type": "array", "items": {"type": "object", "required": ["id"], "additionalProperties": True,
                                              "x-extensible": True, "x-reason": "kind all / commitment packs add keys",
                                              "properties": {"id": {"type": "string"}}}}),
        ("focus", {"description": "kind all with min_docs > 1"}), ("open", {"description": "kind all with min_docs > 1"})]),
        required=["questions", "index"]), src(L1, "fn pack(c"))
    h["clarifications.apply_pack"] = (obj(OrderedDict([
        ("applied", INT0), ("skipped", INT0), ("unanswered", INT0),
        ("errors", {"type": "array", "items": {"type": "object", "additionalProperties": True, "x-extensible": True,
                                               "x-reason": "commitment-fix errors keep their own keys",
                                               "properties": {"id": {"type": "string"}, "error": {"type": "string", "maxLength": 500}}}}),
        ("facts_promoted", INT0), ("owners_bound", INT0)])), src(L1, "fn apply_pack"))
    h["poc.answer_group"] = (obj(OrderedDict((k, {}) for k in ("action", "entity_id", "audit_id", "promoted", "owners", "subjects",
                                                               "message"))), src(L1, "fn answer_group"))
    h["clarifications.undo"] = (obj(OrderedDict([("undone", {"type": "array"}), ("audit_id", {"type": "string",
                                                                                                "description": "decision_id form only"})]),
                                    required=["undone"]), src(L1, "fn clarifications_undo"))
    h["auto.revert"] = (obj(OrderedDict([("undone", {"type": "array", "minItems": 1, "maxItems": 1}),
                                         ("audit_id", {"type": "string"})])), src("tks-review/src/ops.rs", "pub fn undo_decision"))
    h["poc.pending"] = (obj({"items": {"type": "array", "items": {"type": "object", "additionalProperties": True, "x-extensible": True,
                                                                  "x-reason": "question kinds differ (confirm_fuzzy, ...)",
                                                                  "properties": {"type": {"type": "string"}, "id": {}}}}}),
                        src(L1, "\"poc.pending\" =>"))
    h["poc.harvest"] = (obj({"surfaces": {"type": "array", "items": obj({"surface": {"type": "string"}, "n": INT0, "docs": {}})}}),
                        src("tks-engine/src/facade.rs", "pub fn harvest"))
    h["poc.prune_idempotency"] = (obj({"pruned": INT0}), src(L1, "\"pruned\""))
    h["poc.promote"] = (obj(OrderedDict([("promoted", {}), ("rejected", {}), ("still_open", {}), ("held", INT0)]),
                            required=["promoted", "rejected", "still_open"]), src("tks-review/src/ops.rs", "pub fn poc_promote"))
    h["auto.run"] = (obj(OrderedDict((k, {}) for k in ("candidates", "applied", "flagged", "skipped", "evaluated", "dry_run",
                                                       "reevaluated", "held", "scanned_docs", "changed_docs"))),
                     src("tks-review/src/ops.rs", "pub fn report_json"))
    return h


def response_schema(op, rec, hand):
    n = op["name"]
    calls = [c for c in rec.get(n, []) if c["result"] is not None and not is_digest(c["result"])]
    results = [c["result"] for c in calls]
    desc = S.SUMMARY[n]
    if n in hand:
        body, src = hand[n]
        body = json.loads(json.dumps(body))
        how = "Top-level keys as the code writes them (one json! literal)."
        inferred = False
        # fill unconstrained hand properties from the recordings
        objs = [r for r in results if isinstance(r, dict)]
        for k, v in body["properties"].items():
            if v == {} and objs:
                vals = [o[k] for o in objs if k in o]
                if vals:
                    body["properties"][k] = infer(vals, 1)
    else:
        body = infer(results, 0, top=True) if results else {"type": "object", "properties": {}, "additionalProperties": True,
                                                            "x-extensible": True}
        src = f"rust/crates/tks-l1/src/ops.rs:{op['line']}"
        how = (f"Inferred from {len(results)} recorded result(s) of conformance/cases/l1.session+r2.jsonl and "
               f"l1.scale_session+r2.jsonl: the result is built by the engine crate the handler calls, with keys that depend on the "
               f"path; keys not seen may appear.")
        body["x-reason"] = "inferred: the producing crate builds the result on several paths"
        inferred = True
    if op["mutating"]:
        body.setdefault("properties", OrderedDict())
        body["properties"]["receipt"] = R("receipt")
        if "required" in body and "receipt" in body["required"]:
            body["required"].remove("receipt")
    if n == "facts.search" and "index" not in body.get("properties", {}):
        body["properties"]["index"] = {"description": "the search index summary; the conformance harness drops it before recording",
                                       "type": "object", "additionalProperties": True, "x-extensible": True,
                                       "x-reason": "not recorded"}
    rec_note = f" {len(results)} recorded result(s) validate against it." if results else " No recorded result."
    sch = OrderedDict([("$schema", DRAFT), ("$id", f"{BASE}ops/{n}.response.schema.json"), ("title", f"{n} result"),
                       ("description", f"{desc} {how}" + (" A mutating call with an idempotency_key also carries `receipt`."
                                                          if op["mutating"] else "") + rec_note),
                       ("x-source", src), ("x-operation", n), ("x-inferred", inferred)])
    sch.update(body)
    return sch


# ------------------------------------------------------------------------------------------------ http
def http_schemas(codes):
    srv = "tks-http/src/server.rs"
    healthz = {"$schema": DRAFT, "$id": BASE + "http/healthz.schema.json", "title": "GET /healthz body",
               "description": "The health check: 200 with this body, without authentication (it still answers only loopback peers "
                              "unless allow_non_loopback).", "x-source": "rust/crates/" + srv + ":" + str(line_of(srv, 'json!({"ok": true})')),
               "type": "object", "properties": {"ok": {"const": True}}, "required": ["ok"], "additionalProperties": False}
    statuses = sorted({c["status"] for c in codes} | {200})
    reply = {
        "$schema": DRAFT, "$id": BASE + "http/reply.schema.json", "title": "HTTP reply",
        "description": "One HTTP answer as the conformance case http.exchange records it: status, content type, Retry-After and the "
                       "body. The server adds no wrapper: a 200 body is the L1 result object, any other status carries the error "
                       "envelope (error.schema.json); every reply has Content-Type application/json; charset=utf-8 and Cache-Control: "
                       "no-store. The recorded body of an error keeps only code, details and retryable (the harness projection).",
        "x-source": f"rust/crates/{srv}:{line_of(srv, 'fn send(&mut self')}",
        "type": "object",
        "properties": {
            "status": {"type": "integer", "enum": statuses},
            "content_type": {"const": "application/json; charset=utf-8"},
            "retry_after": {"anyOf": [{"type": "string", "pattern": "^[1-9][0-9]*$"}, {"type": "null"}],
                            "description": "the Retry-After header value (decimal seconds): the envelope's retry_after_seconds when "
                                           "> 0 (5 for the per-minute limit, 1 for too many connections); null when absent"},
            "body": {"type": "object"}},
        "required": ["status", "content_type", "retry_after", "body"], "additionalProperties": False,
        "allOf": [{"if": {"properties": {"status": {"not": {"const": 200}}}},
                   "then": {"properties": {"body": {"$ref": "#/$defs/error_projection"}}}}],
        "$defs": {"error_projection": {
            "description": "The error body as recorded: a full envelope or the harness projection {code, details, retryable}.",
            "type": "object", "properties": {
                "code": {"$ref": "../common.schema.json#/$defs/error_code"}, "details": {"type": ["object", "null"]},
                "retryable": {"type": "boolean"}, "message": {"type": "string"}, "retry_after_seconds": {"type": ["integer", "null"]},
                "issues": {"type": "array"}, "docs": {"type": ["string", "null"]}},
            "required": ["code", "details", "retryable"], "additionalProperties": False}},
    }
    reply["description"] += " GET /healthz answers 200 {\"ok\": true} (no authentication)."
    return {"reply": reply}


def close_fragments(node, top=True):
    """A sub-schema that names `properties` without `additionalProperties` is a constraint fragment (if / then / not / oneOf
    branch): it says nothing about the other keys. Make that explicit, as validate.py asks."""
    if isinstance(node, dict):
        if "properties" in node and "additionalProperties" not in node:
            node["additionalProperties"] = True
            node["x-reason"] = "constraint fragment: it names some keys, the enclosing schema closes the object"
        for k, v in node.items():
            if k in ("properties", "$defs"):
                for vv in v.values():
                    close_fragments(vv, False)
            elif k not in ("enum", "const", "examples", "default", "required", "x-map"):
                close_fragments(v, False)
    elif isinstance(node, list):
        for x in node:
            close_fragments(x, False)


def dump(path: Path, doc):
    close_fragments(doc)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(doc, indent=2, ensure_ascii=False) + "\n")


# codes an operation answers beyond INVALID_REQUEST (and READ_ONLY / IDEMPOTENCY_MISMATCH / INTERNAL for every write): read in its
# handler's crate; recorded ones are added from the conformance cases
OP_ERRORS = {
    "documents.put": ["TOO_LARGE", "DOCUMENT_TEXT_CONFLICT", "DOCUMENT_KEY_CONFLICT", "BAD_DATE"],
    "documents.get": ["NOT_FOUND"], "documents.revisions": ["NOT_FOUND"], "documents.flag": ["NOT_FOUND"],
    "documents.diff": ["NOT_FOUND"],
    "tasks.get": ["NOT_FOUND"], "tasks.next": ["WORKER_LIMIT"], "tasks.heartbeat": ["LEASE_EXPIRED", "LEASE_MISMATCH"],
    "tasks.submit": ["LEASE_EXPIRED", "LEASE_MISMATCH", "WORK_ITEM_STATE", "STEP_MISMATCH", "STEP_TOKEN_MISMATCH",
                     "REVIEWER_NOT_INDEPENDENT", "VALIDATION_FAILED"],
    "tasks.release": ["LEASE_EXPIRED", "LEASE_MISMATCH"], "tasks.requeue": ["NOT_FOUND", "WORK_ITEM_STATE"],
    "tasks.reconcile": ["UNSUPPORTED"], "facts.dismiss": ["NOT_FOUND"], "facts.restore": ["NOT_FOUND"],
    "clarifications.undo": ["NOT_FOUND", "UNDO_BLOCKED"], "auto.revert": ["NOT_FOUND", "UNDO_BLOCKED"],
    "registry.undo": ["NOT_FOUND", "UNDO_BLOCKED", "UNSUPPORTED"], "entities.split": ["ENTITY_EXISTS"],
    "entities.get": ["NOT_FOUND"], "graph.neighbourhood": ["NOT_FOUND"], "graph.path": ["NOT_FOUND"],
}


def doc_table(ops, rec):
    rows = ["| operation | writes | shape | required | optional | result (top-level keys) | errors besides INVALID_REQUEST |",
            "|---|---|---|---|---|---|---|"]
    for op in ops:
        n = op["name"]
        sch = json.loads((OUT / "ops" / f"{n}.response.schema.json").read_text())
        keys = list(sch.get("properties", {}))
        req = set(sch.get("required", []))
        res = ", ".join(f"`{k}`" if k in req else f"`{k}`?" for k in keys) if keys else "(object)"
        if sch.get("x-inferred"):
            res += " (inferred)"
        errs = set(OP_ERRORS.get(n, [])) | {c["error"]["code"] for c in rec.get(n, []) if c["error"]}
        errs.discard("INVALID_REQUEST")
        if op["mutating"]:
            errs |= {"READ_ONLY", "IDEMPOTENCY_MISMATCH"}
        rows.append(f"| `{n}` | {'yes' if op['mutating'] else 'no'} | {op['shape'].lower()} | "
                    f"{', '.join(f'`{k}`' for k in op['required']) or '-'} | {', '.join(f'`{k}`' for k in op['optional']) or '-'} | "
                    f"{res} | {', '.join(sorted(errs)) or '-'} |")
    return "\n".join(rows)


def codes_table(codes):
    rows = ["| code | HTTP | retryable | category | issue code |", "|---|---|---|---|---|"]
    for c in codes:
        rows.append(f"| `{c['code']}` | {c['status']} | {'yes' if c['retryable'] else 'no'} | {c['category']} | "
                    f"{'yes' if c['issue'] else 'no'} |")
    return "\n".join(rows)


def write_doc_table(ops, rec, codes):
    doc = ROOT.parent / "docs" / "api.md"
    if not doc.exists():
        return
    text = doc.read_text()
    for a, b, body in (("<!-- ops:begin (generated by tools/gen_api.py) -->", "<!-- ops:end -->", doc_table(ops, rec)),
                       ("<!-- codes:begin (generated by tools/gen_api.py) -->", "<!-- codes:end -->", codes_table(codes))):
        if a in text and b in text:
            head, rest = text.split(a, 1)
            _, tail = rest.split(b, 1)
            text = head + a + "\n" + body + "\n" + b + tail
    doc.write_text(text)


def main():
    ops = S.extract_ops(REPO)
    codes = error_registry()
    rec = load_recorded()
    hand = hand_results(rec)
    dump(OUT / "common.schema.json", common(codes))
    dump(OUT / "error.schema.json", error_schema())
    for op in ops:
        dump(OUT / "ops" / f"{op['name']}.request.schema.json", request_schema(op))
        dump(OUT / "ops" / f"{op['name']}.response.schema.json", response_schema(op, rec, hand))
    for k, v in http_schemas(codes).items():
        dump(OUT / "http" / f"{k}.schema.json", v)
    write_doc_table(ops, rec, codes)
    missing = [o["name"] for o in ops if o["name"] not in S.SUMMARY]
    print(f"{len(ops)} operations, {2 * len(ops)} op schemas; codes {len(codes)}; summary missing {missing}")
    for w in WARN:
        print("WARN", w)


if __name__ == "__main__":
    main()
