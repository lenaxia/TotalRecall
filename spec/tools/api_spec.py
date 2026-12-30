"""Area `api`: what the Level-1 dispatcher accepts and returns, as data (read by gen_api.py and gen_api_examples.py).

Every entry was read off the Rust code of this repository; the line numbers are in `x-source` of the generated
schemas. `REPO` is the checkout the tools read (read-only): the OPS table is parsed from tks-l1/src/ops.rs at generation time, so a
key added to or removed from OPS shows up as a missing key-type entry here (gen_api.py fails loudly).
"""
from __future__ import annotations

import os
import re

REPO = os.environ.get("TKS_REPO", os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
OPS_RS = "rust/crates/tks-l1/src/ops.rs"


def extract_ops(repo: str = REPO):
    """The OPS table of tks-l1/src/ops.rs: [{name, required, optional, mutating, shape, pending, line}]."""
    text = open(os.path.join(repo, OPS_RS)).read()
    start = text.index("pub static OPS: &[OpDef] = &[")
    end = text.index("\n];", start)
    body = text[start:end]
    base = text[:start].count("\n") + 1
    out, i = [], 0
    while True:
        m = re.search(r"\bop\(", body[i:])
        if not m:
            break
        s = i + m.end()
        depth, j = 1, s
        while depth:
            depth += {"(": 1, ")": -1}.get(body[j], 0)
            j += 1
        inner = body[s:j - 1]
        lists = re.findall(r"&\[(.*?)\]", inner, re.S)
        tail = [p.strip() for p in inner[inner.rindex("]") + 1:].split(",") if p.strip()]
        out.append(dict(
            name=re.match(r'\s*"([^"]+)"', inner).group(1),
            required=re.findall(r'"([^"]+)"', lists[0]),
            optional=re.findall(r'"([^"]+)"', lists[1]),
            mutating=tail[0] == "true", shape=tail[1], pending=None if tail[2] == "None" else tail[2],
            line=base + body[:i + m.start()].count("\n")))
        i = j
    return out


# ------------------------------------------------------------------------------------------------ key types
# A key type is a $ref into common.schema.json (`#/$defs/<name>`) or an inline schema. `C(name)` builds the ref.
def C(name: str) -> dict:
    return {"$ref": "../common.schema.json#/$defs/" + name}


def enum_or_null(values, desc=""):
    d = {"anyOf": [{"type": "string", "enum": list(values)}, {"type": "null"}]}
    if desc:
        d["description"] = desc
    return d


def ci(word: str) -> str:
    """A case-insensitive regex for `word` (portable: no inline flags)."""
    return "".join(f"[{c.upper()}{c.lower()}]" if c.isalpha() else re.escape(c) for c in word)


def set_of(values, desc: str) -> dict:
    """`tks_search::args::as_set`: null / "" / [] = absent; a string is split on commas; items are stripped and case-folded and
    must be one of `values`."""
    alt = "|".join(ci(v) for v in values)
    item = f"\\s*({alt})\\s*"
    return {
        "description": desc + " A comma-separated string or a list; values are trimmed and case-insensitive.",
        "anyOf": [
            {"type": "null"},
            {"type": "string", "pattern": f"^({item})?(,({item})?)*$"},
            {"type": "array", "items": {"type": "string", "pattern": f"^{item}$"}},
        ],
    }


KINDS_FACT = ["fact", "staged", "commitment", "document"]
RECORD_STATUSES = ["open", "planned", "done", "blocked", "hedged"]
RECORD_KINDS = ["action", "blocker", "decision", "event", "milestone", "risk"]
DOC_FLAGS = ["possible_hr", "sensitive", "draft", "generated"]
FIDELITIES = ["DESIGN_DOC", "RAW_TRANSCRIPT", "STT_SUMMARY", "DERIVED"]
RELEASE_REASONS = ["cannot_do", "too_large", "privacy_block", "error", "cancelled_by_user"]
HISTORY_VIEWS = ["slot", "slips", "owners", "decisions"]

# default type of a key name (used by every op unless KEYS_BY_OP overrides it)
KEY_DEFAULT = {
    "idempotency_key": C("idempotency_key"),
    "actor": C("actor_any"),
    "limit": C("limit_clamped"),
    "offset": C("offset"),
    "cursor": C("cursor"),
    "as_of": C("date_opt"),
    "since": C("date_opt"),
    "until": C("date_opt"),
    "doc": C("doc_spec"),
    "compact": C("flag"),
    "include_history": C("flag"),
    "include_unconfirmed": C("flag"),
    "include_weak": C("flag"),
    "dry_run": C("flag"),
    "include_text": C("flag"),
    "include_staged": C("flag"),
    "mentions": C("flag"),
    "reason": C("string"),
    "entity_id": C("string"),
    "doc_ids": C("string_list"),
    "kinds": C("string_list"),
    "text": C("loose_text"),
}

# (op, key) -> type, where the op reads the key differently from the default; "x" = source file:line of the check
KEYS_BY_OP: dict = {
    "documents.put": {
        "external_key": ({"type": "string", "minLength": 1, "maxLength": 512}, "tks-l1/src/ops.rs:1675"),
        "text": (C("document_text"), "tks-l1/src/ops.rs:1684"),
        "date": (C("nd_date"), "tks-l1/src/ops.rs:1694"),
        "fidelity": (C("fidelity_opt"), "tks-l1/src/ops.rs:1698"),
        "title": (C("loose_text"), "tks-l1/src/ops.rs:1723"),
        "flags": (C("doc_flags"), "tks-l1/src/ops.rs:1576"),
        "doc_id": (C("loose_text"), "tks-l1/src/ops.rs:1722"),
        "revision": ({"anyOf": [{"type": "integer", "minimum": 1}, {"type": "null"}]}, "tks-l1/src/ops.rs:1715"),
    },
    "documents.get": {
        "doc_id": (C("string"), "tks-l1/src/ops.rs:1821"),
        "include_chunks": (C("flag"), "tks-l1/src/ops.rs:1857"),
        "revision": ({"type": "integer", "minimum": 1,
                      "description": "1 .. the current revision; null is refused (the key must be absent for the current one)"},
                     "tks-l1/src/ops.rs:1845"),
    },
    "documents.revisions": {"doc_id": (C("string"), "tks-l1/src/ops.rs:1894")},
    "documents.flag": {
        "doc_id": (C("string"), "tks-l1/src/ops.rs:1959"),
        "add": (C("doc_flags"), "tks-l1/src/ops.rs:1957"),
        "remove": (C("doc_flags"), "tks-l1/src/ops.rs:1958"),
    },
    "documents.list": {
        "title": (C("string_or_null"), "tks-engine/src/read.rs:960"),
        "date_from": (C("date_opt"), "tks-engine/src/read.rs:945"),
        "date_to": (C("date_opt"), "tks-engine/src/read.rs:946"),
        "kind": (C("any"), "tks-engine/src/read.rs:955"),
        "fidelity": (C("any"), "tks-engine/src/read.rs:958"),
        "source_type": (C("any"), "tks-engine/src/read.rs:966"),
        "possible_hr": (C("bool_or_null"), "tks-engine/src/read.rs:967"),
        "flags_any": (C("any"), "tks-engine/src/read.rs:970"),
        "with_rows": (C("bool_or_null"), "tks-engine/src/read.rs:968"),
        "state": (C("string_or_null"), "tks-engine/src/read.rs:951"),
    },
    "documents.diff": {
        "doc_id": (C("loose_text"), "tks-history/src/docdiff.rs:679"),
        "from_rev": (C("int_ge1_or_null"), "tks-history/src/docdiff.rs:706"),
        "to_rev": (C("int_ge1_or_null"), "tks-history/src/docdiff.rs:706"),
        "include_rows": (C("flag"), "tks-history/src/docdiff.rs:753"),
        "max_sections": ({"anyOf": [{"type": "integer", "minimum": 1, "maximum": 200}, {"type": "null"}]},
                         "tks-history/src/docdiff.rs:712"),
        "offset": (C("offset"), "tks-history/src/docdiff.rs:719"),
    },
    "tasks.plan": {
        "priority": (C("ignored"), "tks-l1/src/ops.rs:845"),
    },
    "tasks.get": {
        "work_item_id": (C("string"), "tks-l1/src/ops.rs:852"),
        "include_prompt": (C("flag"), "tks-l1/src/ops.rs:853"),
    },
    "tasks.next": {
        "worker": (C("worker"), "tks-tasks/src/tasks.rs:110"),
        "doc_id": (C("loose_text"), "tks-l1/src/ops.rs:855"),
        "doc_ids": (C("doc_id_list"), "tks-l1/src/ops.rs:1193"),
        "exclude_doc_ids": (C("doc_id_list"), "tks-l1/src/ops.rs:1193"),
        "max_items": (C("int_or_null"), "tks-l1/src/ops.rs:866"),
        "lease_seconds": (C("int_or_null"), "tks-l1/src/ops.rs:895"),
        "guide_version": (C("ignored"), "tks-l1/src/ops.rs:854"),
        "reclaim_own": (C("flag"), "tks-l1/src/ops.rs:886"),
    },
    "tasks.heartbeat": {
        "work_item_id": (C("string"), "tks-l1/src/ops.rs:903"),
        "lease_id": (C("string"), "tks-l1/src/ops.rs:904"),
        "extend_seconds": (C("int_or_null"), "tks-l1/src/ops.rs:905"),
    },
    "tasks.submit": {
        "work_item_id": (C("string"), "tks-l1/src/ops.rs:947"),
        "lease_id": (C("string"), "tks-l1/src/ops.rs:948"),
        "response": (C("any"), "tks-l1/src/ops.rs:944"),
        "step_token": (C("step_token"), "tks-l1/src/ops.rs:911"),
        "guide_version": (C("ignored"), "tks-l1/src/ops.rs:910"),
        "actor": (C("actor_submit"), "tks-l1/src/ops.rs:926"),
    },
    "tasks.release": {
        "work_item_id": (C("string"), "tks-l1/src/ops.rs:976"),
        "lease_id": (C("string"), "tks-l1/src/ops.rs:977"),
        "reason": ({"type": "string", "enum": RELEASE_REASONS}, "tks-l1/src/ops.rs:958"),
        "note": (C("loose_text"), "tks-l1/src/ops.rs:979"),
    },
    "tasks.requeue": {"work_item_id": (C("string"), "tks-l1/src/ops.rs:986")},
    "tasks.status": {
        "doc_id": (C("loose_text"), "tks-l1/src/ops.rs:999"),
        "doc_ids": (C("doc_id_list"), "tks-l1/src/ops.rs:995"),
    },
    "tasks.reconcile": {
        "derive": (C("bool_or_null"), "tks-l1/src/ops.rs:2065"),
        "auto_promote": ({"not": C("falsy_not_null"),
                          "description": "a falsy value other than null answers UNSUPPORTED (the workspace policy always runs)"},
                         "tks-l1/src/ops.rs:2056"),
    },
    "facts.ask": {
        "subject": (C("loose_text"), "tks-history/src/ask.rs:80"),
        "predicate": (C("loose_text"), "tks-history/src/ask.rs:81"),
        "as_of": (C("loose_text"), "tks-history/src/ask.rs:83"),
        "via_object": (C("flag"), "tks-history/src/ask.rs:84"),
        "doc": (C("any"), "tks-history/src/ask.rs:87"),
        "revision": (C("any"), "tks-history/src/ask.rs:90"),
    },
    "facts.query": {
        "text": (C("string"), "tks-l1/src/ops.rs:1041"),
        "predicate": (C("loose_text"), "tks-l1/src/ops.rs:1018"),
        "limit": (C("int_ge1_or_null"), "tks-engine/src/retrieve.rs:778"),
        "include": (C("include_doc"), "tks-engine/src/retrieve.rs:64"),
    },
    "facts.search": {
        "text": (C("string"), "tks-l1/src/ops.rs:1054"),
        "kind": (set_of(KINDS_FACT, "Row kinds."), "tks-engine/src/read.rs:4796"),
        "owner": (C("string_or_null"), "tks-engine/src/read.rs:4822"),
        "stated_by": (C("string_or_null"), "tks-engine/src/read.rs:4824"),
        "status": (set_of(RECORD_STATUSES, "Commitment statuses."), "tks-engine/src/read.rs:4799"),
        "unconfirmed": (C("flag"), "tks-engine/src/read.rs:4805"),
        "predicate": (C("string_or_null"), "tks-engine/src/read.rs:4807"),
        "possible_hr": (C("flag"), "tks-engine/src/read.rs:4806"),
        "match": (enum_or_null(["auto", "all", "any"]), "tks-engine/src/read.rs:4792"),
        "detail": (C("flag"), "tks-engine/src/read.rs:4804"),
    },
    "commitments.query": {
        "text": (C("string_or_null"), "tks-engine/src/read.rs:5338"),
        "kind": (set_of(RECORD_KINDS, "Record kinds."), "tks-engine/src/read.rs:5256"),
        "status": (set_of(RECORD_STATUSES, "Record statuses."), "tks-engine/src/read.rs:5267"),
        "owner": (C("string_or_null"), "tks-engine/src/read.rs:5319"),
        "stated_by": (C("string_or_null"), "tks-engine/src/read.rs:5321"),
        "subject": (C("string_or_null"), "tks-engine/src/read.rs:5336"),
        "for_person": (C("string_or_null"), "tks-engine/src/read.rs:5325"),
        "unresolved_owner": (C("bool_or_null"), "tks-engine/src/read.rs:5308"),
        "has_owner": (C("bool_or_null"), "tks-engine/src/read.rs:5307"),
        "has_due": (C("bool_or_null"), "tks-engine/src/read.rs:5309"),
        "due_after": (C("date_opt"), "tks-engine/src/read.rs:5268"),
        "due_before": (C("date_opt"), "tks-engine/src/read.rs:5269"),
        "overdue": (C("bool_or_null"), "tks-engine/src/read.rs:5273"),
        "doc_id": (C("doc_spec"), "tks-engine/src/read.rs:5248"),
        "include_unconfirmed": (C("bool_or_null"), "tks-engine/src/read.rs:5305"),
        "include_weak": (C("bool_or_null"), "tks-engine/src/read.rs:5304"),
        "order": (enum_or_null(["observed", "due", "relevance"]), "tks-engine/src/read.rs:5286"),
        "group_by": (enum_or_null(["doc", "owner", "entity"]), "tks-engine/src/read.rs:5279"),
        "with_rows": (C("bool_or_null"), "tks-engine/src/read.rs:5303"),
        "compact": (C("bool_or_null"), "tks-engine/src/read.rs:5243"),
        "include_history": (C("bool_or_null"), "tks-engine/src/read.rs:5244"),
    },
    "commitments.asks": {
        "person": (C("loose_text"), "tks-asks/src/view.rs:1243"),
        "include_done": (C("flag"), "tks-asks/src/view.rs:1291"),
        "include_stale": (C("flag"), "tks-asks/src/view.rs:1292"),
        "include_own": (C("flag"), "tks-asks/src/view.rs:1296"),
        "include_involved": (C("flag"), "tks-asks/src/view.rs:1299"),
        "include_lapsed": (C("flag"), "tks-asks/src/view.rs:1300"),
        "include_waiting": (C("flag"), "tks-asks/src/view.rs:1301"),
        "text": (C("string_or_null"), "tks-engine/src/read.rs:5338"),
        "cursor": (C("cursor_asks"), "tks-asks/src/view.rs:1278"),
        "max_bytes": ({"anyOf": [{"type": "integer", "minimum": 1}, {"type": "null"}]}, "tks-asks/src/view.rs:1267"),
    },
    "entities.get": {
        "entity_id": (C("string_or_null"), "tks-history/src/entity.rs:1355"),
        "surface": (C("string_or_null"), "tks-history/src/entity.rs:1355"),
        "limits": (C("any"), "tks-history/src/entity.rs:1378"),
        "doc": (C("any"), "tks-history/src/entity.rs:1358"),
        "revision": (C("any"), "tks-history/src/entity.rs:1358"),
    },
    "entities.search": {
        "text": (C("loose_text"), "tks-history/src/entity.rs:1848"),
        "types": (C("any"), "tks-history/src/entity.rs:1851"),
        "limit": (C("limit_clamped"), "tks-history/src/entity.rs:1849"),
    },
    "facts.timeline": {
        "text": (C("loose_text"), "tks-history/src/timeline.rs:405"),
        "docs": (C("limit_clamped"), "tks-history/src/timeline.rs:400"),
        "per_doc": (C("limit_clamped"), "tks-history/src/timeline.rs:401"),
        "history": (C("flag"), "tks-history/src/timeline.rs:404"),
    },
    "facts.history": {
        "view": (enum_or_null(HISTORY_VIEWS), "tks-history/src/views.rs:1325"),
        "text": (C("loose_text"), "tks-history/src/views.rs:1333"),
        "predicate": (C("any"), "tks-history/src/views.rs:1342"),
        "doc": (C("any"), "tks-history/src/views.rs:1349"),
        "revision": (C("any"), "tks-history/src/views.rs:1350"),
        "only_changed": (C("flag"), "tks-history/src/views.rs:1373"),
        "limit": (C("limit_clamped"), "tks-history/src/views.rs:287"),
        "offset": (C("offset_loose"), "tks-history/src/util.rs:86"),
    },
    "graph.neighbourhood": {
        "entity": (C("loose_text"), "tks-history/src/graph.rs:478"),
        "depth": (C("loose_int"), "tks-history/src/graph.rs:479"),
        "kinds": (C("any"), "tks-history/src/graph.rs:367"),
        "max_nodes": (C("loose_int"), "tks-history/src/graph.rs:481"),
        "as_of": (C("any"), "tks-history/src/graph.rs:468"),
    },
    "graph.path": {
        "source": (C("loose_text"), "tks-history/src/graph.rs:688"),
        "target": (C("loose_text"), "tks-history/src/graph.rs:689"),
        "max_hops": (C("loose_int"), "tks-history/src/graph.rs:691"),
        "k": (C("loose_int"), "tks-history/src/graph.rs:692"),
        "as_of": (C("any"), "tks-history/src/graph.rs:468"),
    },
    "graph.export": {
        "format": ({"anyOf": [{"type": "string", "enum": ["json", "graphml"]}, C("falsy")]}, "tks-history/src/graph.rs:808"),
        "as_of": (C("any"), "tks-history/src/graph.rs:468"),
    },
    "clarifications.queue": {
        "kind": (C("loose_text"), "tks-l1/src/ops.rs:1268"),
        "min_docs": (C("int_ge0_or_null"), "tks-l1/src/ops.rs:1249"),
        "limit": (C("limit_1_200"), "tks-l1/src/ops.rs:1241"),
        "offset": (C("int_ge0_or_null"), "tks-l1/src/ops.rs:1249"),
    },
    "clarifications.pack": {
        "kind": (C("loose_text"), "tks-l1/src/ops.rs:1338"),
        "min_docs": (C("int_ge0_or_null"), "tks-l1/src/ops.rs:1249"),
        "limit": (C("limit_1_200"), "tks-l1/src/ops.rs:1241"),
        "offset": (C("int_ge0_or_null"), "tks-l1/src/ops.rs:1249"),
    },
    "clarifications.apply_pack": {
        "index": (C("pack_index"), "tks-l1/src/ops.rs:1386"),
        "answers": (C("pack_answers"), "tks-l1/src/ops.rs:1413"),
    },
    "facts.dismiss": {
        "claim_key": (C("string"), "tks-l1/src/ops.rs:1115"),
        "reason": (C("string"), "tks-l1/src/ops.rs:1116"),
    },
    "facts.restore": {
        "claim_key": (C("string"), "tks-review/src/ops.rs:336"),
        "reason": (C("ignored"), "tks-review/src/ops.rs:335"),
    },
    "entities.retype": {
        "entity_id": (C("string"), "tks-l1/src/ops.rs:1123"),
        "new_type": (C("string"), "tks-l1/src/ops.rs:1124"),
    },
    "clarifications.undo": {
        "decision_id": (C("string_or_null"), "tks-review/src/ops.rs:344"),
        "last": ({"anyOf": [{"type": "integer", "minimum": 1, "maximum": 20}, {"type": "null"}]}, "tks-l1/src/ops.rs:1550"),
    },
    "auto.run": {
        "doc_ids": (C("any"), "tks-review/src/ops.rs:389"),
        "min_confidence": ({"type": ["number", "null"]}, "tks-review/src/ops.rs:393"),
        "full": (C("flag"), "tks-review/src/ops.rs:404"),
    },
    "auto.revert": {
        "decision_id": (C("string"), "tks-review/src/ops.rs:344"),
        "reason": (C("ignored"), "tks-review/src/ops.rs:343"),
    },
    "entities.split": {
        "new_entity_id": (C("string"), "tks-review/src/ops.rs:291"),
        "name": (C("string"), "tks-review/src/ops.rs:292"),
        "type": (C("string"), "tks-review/src/ops.rs:293"),
        "aliases": (C("strings"), "tks-review/src/ops.rs:283"),
        "evidence": (C("any"), "tks-review/src/ops.rs:284"),
        "allow_unspecific": (C("flag"), "tks-review/src/ops.rs:298"),
    },
    "entities.alias_remove": {
        "aliases": (C("strings"), "tks-review/src/ops.rs:317"),
    },
    "registry.undo": {
        "event_id": (C("string"), "tks-review/src/ops.rs:150"),
        "force": (C("flag"), "tks-review/src/ops.rs:150"),
    },
    "registry.events": {
        "status": (C("any"), "tks-review/src/ops.rs:135"),
        "entity_id": (C("any"), "tks-review/src/ops.rs:135"),
        "include_reverted": (C("flag"), "tks-review/src/ops.rs:142"),
        "limit": ({"anyOf": [{"type": "integer", "minimum": 1, "maximum": 200}, {"const": True}],
                   "description": "1..200 (a boolean counts as 0/1, so true is 1); null is refused"}, "tks-review/src/ops.rs:121"),
        "offset": ({"anyOf": [{"type": "integer", "minimum": 0}, {"type": "boolean"}],
                    "description": ">= 0 (a boolean counts as 0/1); null is refused"}, "tks-review/src/ops.rs:125"),
    },
    "poc.ingest_doc": {
        "text": (C("string"), "tks-l1/src/ops.rs:1074"),
        "source": (C("string"), "tks-l1/src/ops.rs:1075"),
        "date": (C("string"), "tks-l1/src/ops.rs:1076"),
        "doc_id": (C("loose_text"), "tks-l1/src/ops.rs:1079"),
        "doc_type": (C("loose_text"), "tks-l1/src/ops.rs:1078"),
    },
    "poc.apply_response": {
        "doc_id": (C("string"), "tks-l1/src/ops.rs:1094"),
        "response": (C("any"), "tks-l1/src/ops.rs:1095"),
    },
    "poc.resolve_clarification": {
        "surface": (C("string"), "tks-l1/src/ops.rs:1106"),
        "action": (C("clarification_action"), "tks-engine/src/facade.rs:647"),
    },
    "poc.answer_group": {
        "members": ({"type": "array", "description": "the surfaces of the group (non-string items are dropped)"},
                    "tks-l1/src/ops.rs:1484"),
        "answer": (C("string"), "tks-l1/src/ops.rs:1488"),
    },
    "poc.prune_idempotency": {"days": (C("int_or_null"), "tks-l1/src/ops.rs:1176")},
}

# whole-request rules beyond per-key types (allOf members), with the source line
REQUEST_RULES = {
    "tasks.next": ([{"not": {"required": ["doc_id", "doc_ids"],
                             "properties": {"doc_id": {"not": {"type": "null"}}, "doc_ids": {"not": {"type": "null"}}}},
                     "description": "give doc_id or doc_ids, not both"}], "tks-l1/src/ops.rs:855"),
    "tasks.status": ([{"not": {"required": ["doc_id", "doc_ids"],
                               "properties": {"doc_id": {"not": {"type": "null"}}, "doc_ids": {"not": {"type": "null"}}}},
                       "description": "give doc_id or doc_ids, not both"}], "tks-l1/src/ops.rs:989"),
    "entities.get": ([{"oneOf": [
        {"required": ["entity_id"], "properties": {"entity_id": {"type": "string", "minLength": 1},
                                                  "surface": {"anyOf": [{"type": "null"}, {"const": ""}]}}},
        {"required": ["surface"], "properties": {"surface": {"type": "string", "minLength": 1},
                                                "entity_id": {"anyOf": [{"type": "null"}, {"const": ""}]}}}],
        "description": "exactly one of entity_id or surface (a non-empty string)"}], "tks-l1/src/ops.rs:1071"),
    "clarifications.undo": ([{"oneOf": [
        {"required": ["decision_id"], "properties": {"decision_id": {"type": "string"}, "last": {"type": "null"}}},
        {"required": ["last"], "properties": {"last": {"type": "integer"}, "decision_id": {"type": "null"}}}],
        "description": "exactly one of decision_id or last"}], "tks-l1/src/ops.rs:1539"),
    "commitments.query": ([{"if": {"required": ["overdue"], "properties": {"overdue": {"const": True}}},
                            "then": {"required": ["as_of"], "properties": {"as_of": C("iso_date")}},
                            "description": "overdue needs as_of (the clock is never read)"}], "tks-engine/src/read.rs:5274"),
    "facts.history": ([{"if": {"anyOf": [{"not": {"required": ["view"]}},
                                         {"properties": {"view": {"anyOf": [{"type": "null"}, {"const": "slot"}]}},
                                          "required": ["view"]}]},
                        "then": {"required": ["text"], "properties": {"text": {"type": "string", "minLength": 1}}},
                        "description": "view slot (the default) needs text (the subject)"}], "tks-history/src/views.rs:1338"),
}

# one sentence per operation for the docs and the schema descriptions (the code's own wording where it has one)
SUMMARY = {
    "workspace.capabilities": "What this server implements: spec version, operation lists, work-item kinds, limits.",
    "workspace.stats": "Row counts: facts, open staged facts, entities, pending clarifications, contested slots.",
    "documents.put": "Add a document or its next revision (same external_key); never returns the text.",
    "documents.get": "One document's metadata; its text and chunks only when asked; `revision` picks an older revision.",
    "documents.revisions": "Every revision of a document, oldest first, with hashes and chunk counts.",
    "documents.list": "The document catalogue with filters and paging.",
    "documents.flag": "Add or remove document flags (sensitive, draft, generated; possible_hr is accepted and dropped).",
    "tasks.plan": "Create the work items (steps) the named documents still need.",
    "tasks.get": "One work item; its prompt only with include_prompt.",
    "tasks.next": "Lease the next work item(s) to a worker.",
    "tasks.heartbeat": "Extend a lease.",
    "tasks.submit": "Submit the answer of a leased work item.",
    "tasks.release": "Give a lease back with a reason.",
    "tasks.requeue": "Put a work item back in the queue.",
    "tasks.status": "Per-document step status.",
    "tasks.reconcile": "Merge the accepted steps of documents into the store (pass 4) and run auto-promotion.",
    "facts.ask": "The value(s) of one slot (subject, predicate), with the evidence.",
    "facts.query": "Everything known about an entity, surface or phrase.",
    "facts.search": "Ranked word search over facts, staged facts, commitments and document titles.",
    "commitments.query": "Actions, decisions, risks, milestones with filters.",
    "commitments.asks": "What people asked a person to do, still open, most urgent first.",
    "entities.get": "The page of one entity (or the topic page of a phrase).",
    "entities.search": "Entities by name.",
    "facts.timeline": "Dated statements about a subject, by document.",
    "facts.history": "How a slot changed (slot), date slips, owner changes, decision chains.",
    "documents.diff": "What changed between two revisions of a document.",
    "graph.neighbourhood": "The graph around one entity.",
    "graph.path": "Paths between two entities.",
    "graph.export": "The whole graph as JSON or GraphML.",
    "clarifications.queue": "Ranked groups of unknown names (facade shape).",
    "clarifications.pack": "Review questions for the top groups plus the index that maps answers back.",
    "clarifications.apply_pack": "Apply the answers of a pack as decisions (audited, undoable).",
    "facts.dismiss": "Mark a claim wrong; later extractions of it stay dismissed.",
    "facts.restore": "Withdraw the dismissal of a claim.",
    "entities.retype": "Change the type of an entity.",
    "clarifications.undo": "Revert one review decision (decision_id) or the last N (last).",
    "auto.run": "Evaluate definitions and auto-promote what is over threshold.",
    "auto.revert": "Revert one automatic decision.",
    "entities.split": "Split aliases off an entity into a new one.",
    "entities.alias_remove": "Remove aliases from an entity.",
    "registry.undo": "Undo one registry event.",
    "registry.events": "The registry decisions, newest first.",
    "poc.ingest_doc": "Legacy facade: queue a document for extraction (returns the prompt).",
    "poc.apply_response": "Legacy facade: apply an extraction response to a document.",
    "poc.pending": "Legacy facade: pending clarification questions.",
    "poc.resolve_clarification": "Legacy facade: resolve one surface (alias:<id> | new:<Type>:<id> | noise).",
    "poc.answer_group": "Legacy facade: one answer for a group of surfaces.",
    "poc.harvest": "Legacy facade: unresolved surfaces with counts.",
    "poc.prune_idempotency": "Delete idempotency receipts older than `days` (default the retention policy).",
    "poc.promote": "Promote staged facts whose clarifications are resolved.",
}
