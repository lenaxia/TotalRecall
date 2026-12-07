"""MCP server for TKS — zero-dependency stdio JSON-RPC (newline-delimited).

Run:  python3 -m tks.mcp_server [--db out/tks.db] [--corpus corpus-core]
Tools: tks_ask | tks_ingest | tks_pending | tks_resolve | tks_correct | tks_harvest | tks_stats

Clarifications are surfaced IN-BAND: ingest responses carry newly opened items and
tks_pending returns the whole inbox, so an agent can ask the user mid-conversation
and call tks_resolve with the answer.
"""
from __future__ import annotations

import json
import sys

SERVER_INFO = {"name": "tks", "version": "0.4.0"}

TOOLS = [
    {"name": "tks_ask", "description": "Query grounded, temporal knowledge. Returns an answer "
     "shape (RESOLVED/CONTESTED/DECOMPOSED/SET/ONLY_EVIDENCE/NO_EVIDENCE) with provenance.",
     "inputSchema": {"type": "object", "properties": {
         "subject": {"type": "string"}, "predicate": {"type": "string"},
         "as_of": {"type": "string", "description": "YYYY-MM-DD, folds truth as of this date"},
         "via_object": {"type": "boolean", "description": "query slots where subject-of-answer "
                        "is unknown: 'who owns X' -> subject=X, via_object=true"},
         "qualifiers": {"type": "object"}}, "required": ["subject", "predicate"]}},
    {"name": "tks_ingest", "description": "Queue a document for fact extraction. Returns the "
     "extraction prompt (run it through any LLM, then tks_apply) and any pending questions.",
     "inputSchema": {"type": "object", "properties": {
         "text": {"type": "string"}, "source": {"type": "string"},
         "date": {"type": "string"}, "doc_type": {"type": "string"}},
         "required": ["text", "source", "date"]}},
    {"name": "tks_apply", "description": "Ingest the LLM's extraction response for a queued doc.",
     "inputSchema": {"type": "object", "properties": {
         "doc_id": {"type": "string"}, "response": {"type": "object"}},
         "required": ["doc_id", "response"]}},
    {"name": "tks_pending", "description": "The inbox: clarifications needed, fuzzy binds to "
     "confirm, contested slots to adjudicate. Surface these to the user.",
     "inputSchema": {"type": "object", "properties": {}}},
    {"name": "tks_resolve", "description": "Answer a clarification: 'alias:<entity_id>' | "
     "'new:<Type>:<entity_id>' | 'noise'.",
     "inputSchema": {"type": "object", "properties": {
         "surface": {"type": "string"}, "action": {"type": "string"}},
         "required": ["surface", "action"]}},
    {"name": "tks_correct", "description": "Mark a claim wrong (claim-keyed; re-extractions inherit).",
     "inputSchema": {"type": "object", "properties": {
         "claim_key": {"type": "string"}, "reason": {"type": "string"}},
         "required": ["claim_key", "reason"]}},
    {"name": "tks_harvest", "description": "Unresolvable surfaces ranked — glossary candidates.",
     "inputSchema": {"type": "object", "properties": {}}},
    {"name": "tks_stats", "description": "Corpus counts + pending inbox size.",
     "inputSchema": {"type": "object", "properties": {}}},
]


def handle(msg: dict, kb) -> dict | None:
    """One JSON-RPC request -> response dict. None for notifications. Testable without I/O."""
    method, mid = msg.get("method"), msg.get("id")
    if method == "initialize":
        return {"jsonrpc": "2.0", "id": mid, "result": {
            "protocolVersion": "2024-11-05", "capabilities": {"tools": {}},
            "serverInfo": SERVER_INFO}}
    if method.startswith("notifications/"):
        return None
    try:
        if method == "tools/list":
            return {"jsonrpc": "2.0", "id": mid, "result": {"tools": TOOLS}}
        if method == "tools/call":
            name = msg["params"]["name"]
            args = msg["params"].get("arguments") or {}
            result = _dispatch(kb, name, args)
            return {"jsonrpc": "2.0", "id": mid, "result": {
                "content": [{"type": "text", "text": json.dumps(result, indent=1)}]}}
        return {"jsonrpc": "2.0", "id": mid,
                "error": {"code": -32601, "message": f"unknown method {method!r}"}}
    except Exception as e:  # fail loud into the RPC layer, never crash the loop
        return {"jsonrpc": "2.0", "id": mid,
                "error": {"code": -32000, "message": f"{type(e).__name__}: {e}"}}


def _dispatch(kb, name: str, args: dict):
    if name == "tks_ask":
        return kb.ask(args["subject"], args["predicate"], args.get("as_of"),
                      bool(args.get("via_object")))
    if name == "tks_ingest":
        res = kb.ingest_doc(args["text"], args["source"], args["date"],
                            doc_type=args.get("doc_type", "STT_SUMMARY"))
        res["prompt_chars"] = len(res.pop("prompt"))
        return res
    if name == "tks_apply":
        return kb.apply_response(args["doc_id"], args["response"])
    if name == "tks_pending":
        return {"items": kb.pending()}
    if name == "tks_resolve":
        return kb.resolve_clarification(args["surface"], args["action"])
    if name == "tks_correct":
        return kb.correct(args["claim_key"], args["reason"])
    if name == "tks_harvest":
        return {"surfaces": kb.harvest()}
    if name == "tks_stats":
        return kb.stats()
    raise ValueError(f"unknown tool {name!r}")


def main():
    db = corpus = None
    argv = sys.argv[1:]
    for i, a in enumerate(argv):
        if a == "--db":
            db = argv[i + 1]
        if a == "--corpus":
            corpus = argv[i + 1]
    from .api import TKS
    kb = TKS.open(db=db, corpus=corpus)
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            msg = json.loads(line)
        except json.JSONDecodeError:
            continue
        resp = handle(msg, kb)
        if resp is not None:
            sys.stdout.write(json.dumps(resp) + "\n")
            sys.stdout.flush()


if __name__ == "__main__":
    main()
