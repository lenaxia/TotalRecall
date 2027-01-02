#!/usr/bin/env python3
"""Generate the examples of the `api` area (examples/api/...): >= 3 valid and >= 3 invalid instances per schema.

  /usr/bin/python3 tools/gen_api_examples.py [--repo REPO_ROOT]

Requests: synthetic (invented names, example.com, dates 2030-2031) plus, where one exists, a recorded conformance request rewritten
(placeholders resolved, names and dates replaced). Results: recorded results of conformance/cases/l1.session+r2.jsonl and
l1.scale_session+r2.jsonl, rewritten the same way (years + 4, invented names), the smallest distinct ones first. Invalid instances are
near-misses of one rule each (missing required key, unknown key, wrong type, bad enum / pattern, idempotency_key missing on a
mutating operation, idempotency_key sent to a read-only one). Every instance is checked against its schema before it is written:
a "valid" one that fails or an "invalid" one that passes stops the run.
"""
from __future__ import annotations

import copy
import json
import os
import re
import shutil
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import api_spec as S  # noqa: E402

if "--repo" in sys.argv:
    S.REPO = os.path.expanduser(sys.argv[sys.argv.index("--repo") + 1])
import check_api_recorded as K  # noqa: E402  (registry, recorded calls, placeholder resolution)

ROOT = HERE.parent
EX = ROOT / "examples" / "api"

# ------------------------------------------------------------------------------------------------ rewriting recorded data
NAMES = [("Iris Moll", "Ada Brook"), ("Moll, Iris", "Brook, Ada"), ("Mira Kahn", "Tess Quill"), ("Kahn, Mira", "Quill, Tess"),
         ("Tobi Rask", "Ivo Marsh"), ("Rask, Tobi", "Marsh, Ivo"), ("Hana Ito", "Lena Voss"), ("Kelp Farm", "Lantern"),
         ("Kelp", "Lantern"), ("Reef Survey", "Orchard Api"), ("Reef", "Orchard"), ("Drip Controller", "Beacon Relay"),
         ("Drip", "Beacon"), ("Ulvara Nursery", "Fern Garden"), ("Ulvara", "Fern"), ("mkahn", "tquill"),
         ("example.invalid", "example.com"), ("Iris", "Ada"), ("Mira", "Tess"), ("Tobi", "Ivo"), ("Hana", "Lena"),
         ("KF", "LT"), ("DRC", "BRL")]
IDS = [("kelp", "lantern"), ("reef", "orchard"), ("drip", "beacon"), ("ulvara", "fern"), ("iris", "ada"), ("mira", "tess"),
       ("tobi", "ivo"), ("hana", "lena")]


def rw_str(s: str) -> str:
    for a, b in NAMES:
        s = s.replace(a, b)
    for a, b in IDS:
        s = re.sub(rf"(?<![a-z0-9]){a}(?![a-z0-9])", b, s)
    # years 2024..2029 -> +4 (keeps leap years and weekdays of the leap cycle)
    return re.sub(r"(?<![0-9])(202[4-9])(?=-[0-9]{2})", lambda m: str(int(m.group(1)) + 4), s)


def rewrite(v):
    if isinstance(v, str):
        return rw_str(v)
    if isinstance(v, list):
        return [rewrite(x) for x in v]
    if isinstance(v, dict):
        return {rw_str(k): rewrite(x) for k, x in v.items()}
    return v


# ------------------------------------------------------------------------------------------------ synthetic request values
KEY = "ex-2030-0001"
SAMPLE = {
    "external_key": "notes/lantern-weekly-2030-03-04.md", "date": "2030-03-04", "fidelity": "STT_SUMMARY",
    "title": "Lantern weekly", "flags": ["draft"], "doc_id": "doc_3f2a9c1e0b7d4a6f8e5c2b19", "revision": 1,
    "include_text": True, "include_chunks": False, "date_from": "2030-01-01", "date_to": "2031-12-31", "kind": "fact",
    "source_type": "meeting", "possible_hr": False, "flags_any": ["draft"], "with_rows": True, "state": "active",
    "limit": 20, "cursor": "o20", "offset": 0, "add": ["sensitive"], "remove": ["draft"],
    "doc_ids": ["doc_3f2a9c1e0b7d4a6f8e5c2b19"], "kinds": ["extract_chunk"], "priority": 1,
    "work_item_id": "wi_5d1e9a03c7b2f468", "include_prompt": True, "worker": {"id": "ada-laptop", "kind": "agent", "model": "m-1"},
    "exclude_doc_ids": ["doc_0a1b2c3d4e5f60718293a4b5"], "max_items": 2, "lease_seconds": 600, "guide_version": "g-2030.1",
    "reclaim_own": False, "lease_id": "lse_8c4e2a7f19b3d506", "extend_seconds": 300,
    "response": {"category": "notes", "facts": [], "entities": []}, "step_token": "0a1b2c3d", "reason": "cannot_do",
    "note": "the chunk is a table I cannot read", "derive": True, "auto_promote": True, "dry_run": True,
    "subject": "lantern", "predicate": "owns", "as_of": "2030-06-30", "via_object": False, "include_unconfirmed": True,
    "include_weak": False, "doc": "lantern weekly", "compact": True, "include_history": False, "text": "Lantern",
    "include": "doc", "since": "2030-01-01", "until": "2030-12-31", "owner": "Ada Brook", "stated_by": "Tess Quill",
    "status": "open", "unconfirmed": False, "match": "all", "detail": False, "for_person": "Ada Brook", "unresolved_owner": False,
    "has_owner": True, "has_due": True, "due_after": "2030-04-01", "due_before": "2030-09-30", "overdue": False,
    "order": "due", "group_by": "owner", "person": "ada", "include_done": False, "include_stale": False, "include_own": True,
    "include_involved": False, "include_lapsed": False, "include_waiting": True, "max_bytes": 12000, "entity_id": "lantern",
    "surface": "Lantern", "limits": {"actions": 10}, "types": ["Project"], "docs": 5, "per_doc": 3, "history": True,
    "view": "slot", "only_changed": True, "from_rev": 1, "to_rev": 2, "include_rows": True, "max_sections": 40,
    "entity": "lantern", "depth": 2, "include_staged": True, "mentions": False, "max_nodes": 60, "source": "lantern",
    "target": "orchard-api", "max_hops": 3, "k": 3, "format": "json", "min_docs": 2, "index": [], "answers": [],
    "claim_key": "7e3b1d9a2c4f6081a5b3c2d1", "new_type": "Service", "decision_id": "d2-00000008-4b8e2f1a9c3d70651e2f3a4b", "last": 2,
    "min_confidence": 0.8, "full": False, "new_entity_id": "lantern-two", "name": "Lantern Two", "type": "Project",
    "aliases": ["L2"], "evidence": [{"quote": "Lantern Two is a separate project.", "doc_id": "doc_3f2a9c1e0b7d4a6f8e5c2b19"}],
    "allow_unspecific": False, "force": False, "event_id": "rev-2c9a7e1b4d3f60581a2b3c4d", "include_reverted": False,
    "doc_type": "STT_SUMMARY", "action": "alias:lantern", "members": ["Lanturn", "Lantern app"], "answer": "alias:lantern",
    "days": 7, "idempotency_key": KEY, "actor": None,
}
SAMPLE_BY_OP = {
    "documents.put": {"text": "Lantern weekly\n\nAda Brook owns Lantern.\nLaunch target is 2030-05-15.\n", "doc_id": None},
    "documents.list": {"kind": "STT_SUMMARY", "title": "lantern"},
    "tasks.release": {"note": "the chunk is a table I cannot read"},
    "tasks.next": {"doc_id": None, "kinds": ["categorize_document"]},
    "tasks.status": {"doc_id": None},
    "tasks.submit": {"actor": {"id": "tess-review"}},
    "facts.query": {"predicate": "owns", "limit": 10},
    "facts.search": {"kind": "fact,commitment", "status": ["open", "planned"], "text": "launch target"},
    "commitments.query": {"kind": ["action"], "text": "budget"},
    "commitments.asks": {"cursor": None, "text": None},
    "entities.get": {"surface": None},
    "entities.search": {"limit": 10},
    "facts.history": {"text": "lantern", "predicate": "target_date"},
    "documents.diff": {"doc_id": "doc_3f2a9c1e0b7d4a6f8e5c2b19"},
    "clarifications.queue": {"kind": "person", "limit": 20},
    "clarifications.pack": {"kind": "any", "limit": 10},
    "clarifications.apply_pack": {"index": [{"id": "q1", "members": ["Lanturn"], "head": None, "type_guess": "project",
                                             "choices": [{"label": "Lantern", "answer": "alias:lantern"}]}],
                                  "answers": [{"id": "q1", "choice": "Lantern"}]},
    "facts.dismiss": {"reason": "the quote is about another project"},
    "facts.restore": {"reason": "dismissed by mistake"},
    "clarifications.undo": {"decision_id": None},
    "auto.run": {"doc_ids": ["doc_3f2a9c1e0b7d4a6f8e5c2b19"]},
    "auto.revert": {"reason": "wrong promotion"},
    "entities.split": {"reason": "two projects share the name"},
    "entities.alias_remove": {"reason": "the alias belongs to another team"},
    "registry.events": {"limit": 50, "offset": 0, "status": "alias", "entity_id": "lantern"},
    "poc.ingest_doc": {"text": "Ada Brook owns Lantern.", "source": "notes/2030-03-04.md", "doc_id": "lantern-notes-1"},
    "poc.apply_response": {"doc_id": "lantern-notes-1", "response": {"facts": []}},
    "poc.resolve_clarification": {"surface": "Lanturn"},
    "poc.answer_group": {"answer": "alias:lantern"},
}
# per def name: a value of the wrong kind (the near-miss of that rule)
BAD = {
    "string": (123, "not-a-string"), "string_or_null": (42, "not-a-string"), "strings": ("L2", "not-a-list"),
    "bool_or_null": ("yes", "not-a-boolean"), "date_opt": ("2030-1-5", "date-not-zero-padded"),
    "iso_date": ("next week", "not-a-date"), "int_or_null": ("5", "integer-as-string"), "limit_clamped": (0, "limit-zero"),
    "limit_1_200": (500, "limit-above-200"), "limit_1_50": (51, "limit-above-50"), "limit_1_500": (0, "limit-zero"), "offset": (-1, "negative-offset"), "int_ge0_or_null": (-2, "negative-integer"),
    "int_ge1_or_null": (0, "zero-revision"), "cursor": ("page2", "bad-cursor"), "cursor_asks": ("page2", "bad-cursor"),
    "doc_id_list": ([""], "empty-document-id"), "string_list": ("extract_chunk", "string-not-list"),
    "doc_flags": (["urgent"], "unknown-flag"), "fidelity_opt": ("PODCAST", "unknown-fidelity"),
    "nd_date": ("04/03/2030", "date-not-iso"), "document_text": ("   \n ", "blank-text"), "step_token": ("0A1B2C3D", "step-token-upper-case"),
    "worker": ({"kind": "agent"}, "worker-without-id"), "actor": ({"kind": "agent"}, "actor-without-id"),
    "include_doc": ("quotes", "unknown-include"), "clarification_action": ("merge:lantern", "bad-action"),
    "pack_index": ([{"id": "q1"}], "index-entry-without-members"), "pack_answers": ([3], "answer-not-object"),
    "doc_spec": (7, "doc-as-number"), "offset_loose": (-3, "negative-offset"),
    "idempotency_key": ("abc", "idempotency-key-too-short"),
}


def reg_errors(inst, name):
    return K.errs(inst, K.OURS, name)


def ref_name(t):
    """The common def a key type refers to (or None)."""
    r = t.get("$ref") if isinstance(t, dict) else None
    if r:
        return r.rsplit("/", 1)[-1]
    if isinstance(t, dict) and "allOf" in t:
        return ref_name(t["allOf"][0])
    return None


class Writer:
    def __init__(self):
        self.n_valid = self.n_invalid = 0
        self.problems = []

    def put(self, schema_name, kind, fname, inst):
        e = reg_errors(inst, schema_name + ".schema.json")
        ok = (not e) if kind == "valid" else bool(e)
        if not ok:
            self.problems.append(f"{schema_name} {kind}/{fname}: {'unexpectedly valid' if not e else e[:2]}")
            return False
        d = EX / schema_name[len("api/"):] / kind
        d.mkdir(parents=True, exist_ok=True)
        (d / fname).write_text(json.dumps(inst, indent=2, ensure_ascii=False) + "\n")
        if kind == "valid":
            self.n_valid += 1
        else:
            self.n_invalid += 1
        return True


def sample(op, k):
    v = SAMPLE_BY_OP.get(op["name"], {}).get(k, SAMPLE.get(k, "x"))
    return copy.deepcopy(v)


def requests(w: Writer, op, recorded):
    n = op["name"]
    name = f"api/ops/{n}.request"
    sch = json.load(open(ROOT / "schemas" / f"{name}.schema.json"))
    props = sch["properties"]
    minimal = {k: sample(op, k) for k in op["required"]}
    if op["mutating"]:
        minimal["idempotency_key"] = KEY
    if n == "entities.get":
        minimal["entity_id"] = "lantern"
    if n == "clarifications.undo":
        minimal["last"] = 1
    if n == "facts.history":
        minimal["text"] = "lantern"
    full = dict(minimal)
    for k in op["optional"] + (["actor"] if op["mutating"] else []):
        v = sample(op, k)
        if v is not None:
            full[k] = v
    if n == "entities.get":
        full.pop("surface", None)
    if n == "clarifications.undo":
        full.pop("decision_id", None)
    if n == "tasks.reconcile":
        full["dry_run"] = False
    valid = []
    if w.put(name, "valid", "minimal.json", minimal):
        valid.append(minimal)
    if full != minimal and w.put(name, "valid", "all-keys.json", full):
        valid.append(full)
    nulls = dict(minimal)
    for k in op["optional"]:
        if k in props and not reg_errors({**minimal, k: None}, name + ".schema.json"):
            nulls[k] = None
    if nulls != minimal:
        w.put(name, "valid", "optional-keys-null.json", nulls)
    for i, a in enumerate(recorded[:2]):
        w.put(name, "valid", f"recorded-{i + 1}.json", a)
    if len(list((EX / name[4:] / "valid").glob("*.json"))) < 3:
        # a second minimal call: another key (a retry of a mutating call) or the empty object
        alt = dict(minimal)
        if op["mutating"]:
            alt["idempotency_key"] = "ex-2030-0002"
        elif not op["required"]:
            alt = {}
            if n in ("entities.get",):
                alt = {"surface": "Lantern"}
        else:
            alt = {k: (v + " alt" if isinstance(v, str) else v) for k, v in minimal.items()}
        w.put(name, "valid", "second-call.json", alt)
    if len(list((EX / name[4:] / "valid").glob("*.json"))) < 3:
        w.put(name, "valid", "same-as-minimal-with-actor.json" if op["mutating"] else "empty-object.json",
              {**minimal, "actor": None} if op["mutating"] else ({} if not op["required"] else minimal))
    # invalid
    w.put(name, "invalid", "unknown-key.json", {**minimal, "colour": "blue"})
    if op["mutating"]:
        bad = dict(minimal)
        bad.pop("idempotency_key")
        w.put(name, "invalid", "missing-idempotency-key.json", bad)
        w.put(name, "invalid", "idempotency-key-too-short.json", {**minimal, "idempotency_key": "abc"})
        w.put(name, "invalid", "idempotency-key-bad-character.json", {**minimal, "idempotency_key": "ex 2030 0001"})
    else:
        w.put(name, "invalid", "idempotency-key-on-read.json", {**minimal, "idempotency_key": KEY})
    for k in op["required"]:
        bad = dict(minimal)
        bad.pop(k)
        w.put(name, "invalid", f"missing-{k.replace('_', '-')}.json", bad)
        w.put(name, "invalid", f"null-{k.replace('_', '-')}.json", {**minimal, k: None})
        break
    done = 0
    for k, t in props.items():
        if k == "idempotency_key":
            continue
        rn = ref_name(t)
        cand = BAD.get(rn) if rn else None
        if cand is None:
            inner = t["allOf"][0] if "allOf" in t else t
            if isinstance(inner, dict) and inner.get("type") == "string" and "enum" in inner:
                cand = ("sideways", "unknown-value")
            elif isinstance(inner, dict) and "anyOf" in inner and inner["anyOf"] and inner["anyOf"][0].get("enum"):
                cand = ("sideways", "unknown-value")
            elif isinstance(inner, dict) and "anyOf" in inner and len(inner["anyOf"]) == 3 and "pattern" in json.dumps(inner):
                cand = (["nonsense"], "unknown-value")
            elif isinstance(inner, dict) and inner.get("type") == "string":
                cand = (99, "not-a-string")
            elif isinstance(inner, dict) and inner.get("type") == "integer":
                cand = (-5, "below-minimum")
            elif isinstance(inner, dict) and inner.get("type") == "array":
                cand = ("x", "not-a-list")
        if cand is None:
            continue
        val, label = cand
        inst = {**(full if k in full else minimal), k: copy.deepcopy(val)}
        if w.put(name, "invalid", f"{k.replace('_', '-')}-{label}.json", inst):
            done += 1
        if done >= 2:
            break
    w.put(name, "invalid", "not-an-object.json", [minimal])


def pick_results(calls, k=3):
    seen, out = set(), []
    good = [c["result"] for c in calls if c["result"] is not None and not K.is_digest(c["result"])]
    good.sort(key=lambda r: len(json.dumps(r)))
    for r in good:
        sig = json.dumps(sorted(r.keys())) if isinstance(r, dict) else type(r).__name__
        if sig in seen and len(out) < k - 1:
            continue
        rr = rewrite(r)
        if len(json.dumps(rr)) > 20000:
            continue
        seen.add(sig)
        out.append(rr)
        if len(out) >= k:
            break
    return out


def wrong_type(v):
    if isinstance(v, bool):
        return "yes"
    if isinstance(v, (int, float)):
        return "seven"
    if isinstance(v, str):
        return 7
    if isinstance(v, list):
        return {"not": "a list"}
    if isinstance(v, dict):
        return ["not", "an", "object"]
    return {"not": "null"}


def responses(w: Writer, op, calls):
    n = op["name"]
    name = f"api/ops/{n}.response"
    sch = json.load(open(ROOT / "schemas" / f"{name}.schema.json"))
    picks = pick_results(calls)
    if n == "workspace.capabilities" and picks:
        # recorded by the Python reference (notes/api-mismatches.md API-R1); the Rust code writes "tks-rust"
        base0 = {**picks[0], "implementation": "tks-rust"}
        picks = [base0, {**base0, "storage_schema_version": base0["storage_schema_version"] + 1},
                 {**base0, "ontology_version": base0["ontology_version"] + 1}]
    for i, r in enumerate(picks):
        w.put(name, "valid", f"recorded-{i + 1}.json", r)
    base = picks[0] if picks else {}
    vdir = EX / name[4:] / "valid"
    extra = 0
    while len(list(vdir.glob("*.json"))) < 3 and extra < 3:
        extra += 1
        v = copy.deepcopy(base)
        if op["mutating"] and "receipt" in v and extra == 1:
            v["receipt"]["replayed"] = True
            w.put(name, "valid", "replayed.json", v)
            continue
        if op["mutating"] and extra == 2:
            v.pop("receipt", None)
            w.put(name, "valid", "without-key.json", v)
            continue
        opt = [k for k in v if k not in sch.get("required", [])]
        if opt:
            v.pop(opt[0])
            w.put(name, "valid", f"without-{opt[0].replace('_', '-')}.json", v)
        else:
            w.put(name, "valid", f"copy-{extra}.json", v)
    req = sch.get("required", [])
    if req and isinstance(base, dict):
        v = copy.deepcopy(base)
        v.pop(req[0], None)
        w.put(name, "invalid", f"missing-{req[0].replace('_', '-')}.json", v)
    if sch.get("additionalProperties") is False:
        w.put(name, "invalid", "extra-key.json", {**base, "colour": "blue"})
    for k in (req or list(base))[:4]:
        if k in base:
            if w.put(name, "invalid", f"{k.replace('_', '-')}-wrong-type.json", {**base, k: wrong_type(base[k])}):
                break
    if op["mutating"] and "receipt" in base:
        v = copy.deepcopy(base)
        v["receipt"]["audit_id"] = "aud_NOT-HEX"
        w.put(name, "invalid", "receipt-bad-audit-id.json", v)
    w.put(name, "invalid", "not-an-object.json", [base])
    idir = EX / name[4:] / "invalid"
    if len(list(idir.glob("*.json"))) < 3:
        w.put(name, "invalid", "string-body.json", "ok")
        w.put(name, "invalid", "null-body.json", None)


def envelope_examples(w: Writer):
    name = "api/error"
    base = {"code": "INVALID_REQUEST", "message": "unknown request key(s): colour", "retryable": False, "retry_after_seconds": None,
            "issues": [], "docs": None, "details": {"path": "colour", "unknown": ["colour"]}}
    w.put(name, "valid", "unknown-key.json", base)
    w.put(name, "valid", "idempotency-mismatch.json", {
        "code": "IDEMPOTENCY_MISMATCH", "message": "idempotency_key 'ex-2030-0001' was used with a different documents.put request",
        "retryable": False, "retry_after_seconds": None, "issues": [], "docs": None,
        "details": {"operation": "documents.put", "idempotency_key": "ex-2030-0001"}})
    w.put(name, "valid", "unsupported-operation.json", {
        "code": "UNSUPPORTED", "message": "operation \"documents.shred\" is not implemented by this server", "retryable": False,
        "retry_after_seconds": None, "issues": [], "docs": None, "details": {"operation": "documents.shred"}})
    w.put(name, "valid", "rate-limited.json", {
        "code": "RATE_LIMITED", "message": "too many requests", "retryable": True, "retry_after_seconds": 5, "issues": [],
        "docs": None, "details": None})
    w.put(name, "valid", "with-issue.json", {
        "code": "VALIDATION_FAILED", "message": "the answer has 1 problem", "retryable": False, "retry_after_seconds": None,
        "issues": [{"path": "facts[0].quote", "code": "QUOTE_NOT_VERBATIM", "severity": "error",
                    "message": "the quote is not in the chunk", "fix": {"action": "requote", "allowed_values": None,
                                                                        "suggested_value": None,
                                                                        "instruction": "copy the sentence exactly"}}],
        "docs": None, "details": {"work_item_id": "wi_5d1e9a03c7b2f468"}})
    b = dict(base)
    b.pop("message")
    w.put(name, "invalid", "missing-message.json", b)
    w.put(name, "invalid", "extra-key.json", {**base, "status": 400})
    w.put(name, "invalid", "empty-message.json", {**base, "message": ""})
    w.put(name, "invalid", "unknown-code.json", {**base, "code": "BAD_THING"})
    w.put(name, "invalid", "details-as-string.json", {**base, "details": "colour"})
    w.put(name, "invalid", "message-too-long.json", {**base, "message": "x" * 501})
    w.put(name, "invalid", "issue-extra-key.json", {**base, "issues": [{"path": "", "code": "BAD_TYPE", "severity": "error",
                                                                         "message": "m", "fix": {"action": "none", "allowed_values": None,
                                                                                                "suggested_value": None,
                                                                                                "instruction": "i"},
                                                                         "hint": "x"}]})


def http_examples(w: Writer):
    name = "api/http/reply"
    ct = "application/json; charset=utf-8"
    w.put(name, "valid", "stats-200.json", {"status": 200, "content_type": ct, "retry_after": None,
                                            "body": {"contested": 0, "entities": 6, "facts": 0, "pending": 0, "staged": 0}})
    w.put(name, "valid", "healthz-200.json", {"status": 200, "content_type": ct, "retry_after": None, "body": {"ok": True}})
    w.put(name, "valid", "too-large-413-projected.json", {"status": 413, "content_type": ct, "retry_after": None,
                                                          "body": {"code": "TOO_LARGE", "details": None, "retryable": False}})
    w.put(name, "valid", "rate-limited-429-full.json", {
        "status": 429, "content_type": ct, "retry_after": "5",
        "body": {"code": "RATE_LIMITED", "message": "too many requests", "retryable": True, "retry_after_seconds": 5, "issues": [],
                 "docs": None, "details": None}})
    w.put(name, "invalid", "status-302.json", {"status": 302, "content_type": ct, "retry_after": None, "body": {}})
    w.put(name, "invalid", "retry-after-integer.json", {"status": 429, "content_type": ct, "retry_after": 5,
                                                        "body": {"code": "RATE_LIMITED", "details": None, "retryable": True}})
    w.put(name, "invalid", "error-without-code.json", {"status": 404, "content_type": ct, "retry_after": None,
                                                       "body": {"details": None, "retryable": False}})
    w.put(name, "invalid", "text-plain.json", {"status": 200, "content_type": "text/plain", "retry_after": None, "body": {}})


def main():
    if EX.exists():
        shutil.rmtree(EX)
    w = Writer()
    ops = S.extract_ops(S.REPO)
    calls = K.load_calls()
    for op in ops:
        n = op["name"]
        rec_args = []
        for c in calls.get(n, []):
            if c["error"] or c["call"].get("no_key"):
                continue
            a = K.unplace(c["call"].get("args") or {})
            if op["mutating"] and "idempotency_key" not in a:
                a["idempotency_key"] = "ex-2030-0003"
            a = rewrite(a)
            if len(json.dumps(a)) < 4000 and a not in rec_args:
                rec_args.append(a)
        rec_args.sort(key=lambda a: -len(a))
        requests(w, op, [a for a in rec_args if not reg_errors(a, f"api/ops/{n}.request.schema.json")])
        responses(w, op, calls.get(n, []))
    envelope_examples(w)
    http_examples(w)
    print(f"{w.n_valid} valid and {w.n_invalid} invalid examples written")
    for p in w.problems:
        print("SKIPPED", p)


if __name__ == "__main__":
    main()
