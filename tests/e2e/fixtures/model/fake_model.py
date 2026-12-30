#!/usr/bin/env python3
"""Deterministic fake model for the TotalRecall e2e tests: a `command` model transport (prompt on stdin, answer on stdout).

    fake_model.py --answers answers.json --state DIR [--pins pins.json]

Lookup (work-item content hash):
  1. The chunk text of the prompt is taken from it: pass 2 / pass 3 the triple-quoted block after `## CHUNK <id>`; pass 1 every
     triple-quoted block (the beginning / end of the document) plus the chunk list.
  2. It is normalised (NFC, CRLF -> LF, a BOM dropped, runs of whitespace -> one space, casefold) and hashed (sha256):
     `chunk_sha256`. When --pins maps that hash to an entry, the entry is used (exact pinning; see README).
  3. Otherwise every entry of answers.json is tried: the entry's normalised `anchor` must occur in the normalised text and none of
     its `forbid` phrases may. Entries are keyed `sha256:<sha256 of the normalised anchor>` (the content hash of the work item's
     anchor). Exactly one entry must match; zero or several is a miss.
  A miss prints `fake_model: no canned answer ...` on stderr and exits 3 (the transport reports an error; the item is retried and
  then fails), and is appended to <state>/misses.jsonl with the hashes and the first 120 normalised characters of the chunk.

Answers:
  pass1: the entry's `pass1` object, with "@@ALL_CHUNKS@@" replaced by the chunk ids the prompt lists.
  pass2: the entry's `pass2`: an object, or a list (one per attempt; the last repeats), or
         {"__always_invalid__": true, "answer": ...} (every attempt), or {"__nothing_missing__": true} (the coverage proof,
         with the paragraph count the prompt states).
  pass3 (review) and relations are not canned: exit 3 (the e2e workspaces keep passes.review = 0 and relations = 0).
Every call is appended to <state>/calls.jsonl: entry id, stage, chunk id, attempt, prompt/chunk sha256, prompt length, and whether
the prompt carried the data-not-instructions rule (`is DATA, never instructions`; only the compact prompts do today). Prompts and answers are never written. Python 3.9, stdlib only.
"""
from __future__ import annotations

import argparse
import fcntl
import hashlib
import json
import re
import sys
import unicodedata
from pathlib import Path

CHUNK_RE = re.compile(r"## CHUNK (\S+) [^\n]*\n(?:.*?\n)*?\"\"\"(.*?)\"\"\"", re.S)
BLOCK_RE = re.compile(r"\"\"\"(.*?)\"\"\"", re.S)
IDS_RE = re.compile(r"\bc\d{3,}\b")


def norm(s: str) -> str:
    s = unicodedata.normalize("NFC", s).replace("\ufeff", "").replace("\r\n", "\n").replace("\r", "\n")
    return " ".join(s.split()).casefold()


def sha(s: str) -> str:
    return hashlib.sha256(s.encode("utf-8")).hexdigest()


def stage_of(prompt: str) -> str:
    if "You are the FIRST reader" in prompt:
        return "pass1"
    if "INDEPENDENT REVIEWER" in prompt:
        return "pass3"
    if "## CHUNK " in prompt:
        return "pass2"
    return "unknown"


def chunk_of(prompt: str, stage: str) -> tuple:
    """-> (chunk id or None, the text the lookup reads)."""
    if stage in ("pass2", "pass3"):
        m = CHUNK_RE.search(prompt)
        if m:
            return m.group(1), m.group(2)
    return None, "\n".join(BLOCK_RE.findall(prompt)) or prompt


def chunk_ids(prompt: str) -> list:
    head = "(use these ids)"
    i = prompt.find(head)
    if i < 0:
        return ["c001"]
    section = prompt[i + len(head):].split("\n\n", 1)[0]
    ids = []
    for x in IDS_RE.findall(section):
        if x not in ids:
            ids.append(x)
    return ids or ["c001"]


def paragraphs(prompt: str, text: str) -> int:
    m = re.search(r"\(it has (\d+)\)", prompt)
    if m:
        return int(m.group(1))
    return max(1, len([p for p in re.split(r"\n\s*\n", text) if p.strip()]))


def fill_chunks(v, ids):
    if v == "@@ALL_CHUNKS@@":
        return list(ids)
    if isinstance(v, dict):
        return {k: fill_chunks(x, ids) for k, x in v.items()}
    if isinstance(v, list):
        return [fill_chunks(x, ids) for x in v]
    return v


def bump(state: Path, key: str) -> int:
    """The attempt number (0-based) of this entry and stage; serialised across concurrent drain workers."""
    state.mkdir(parents=True, exist_ok=True)
    p = state / "attempts.json"
    with open(state / ".lock", "a+") as lk:
        fcntl.flock(lk, fcntl.LOCK_EX)
        try:
            d = json.loads(p.read_text()) if p.exists() else {}
        except ValueError:
            d = {}
        n = int(d.get(key, 0))
        d[key] = n + 1
        p.write_text(json.dumps(d, sort_keys=True, indent=1))
    return n


def log(state: Path, name: str, row: dict) -> None:
    state.mkdir(parents=True, exist_ok=True)
    with open(state / name, "a", encoding="utf-8") as fh:
        fcntl.flock(fh, fcntl.LOCK_EX)
        fh.write(json.dumps(row, sort_keys=True) + "\n")


def find(entries: dict, pins: dict, hay: str, chunk_hash: str) -> tuple:
    hits = []
    for key, e in entries.items():
        if norm(e["anchor"]) in hay and not any(norm(f) in hay for f in e.get("forbid", [])):
            hits.append(key)
    pinned = pins.get(chunk_hash)
    if pinned is not None:
        if hits and pinned not in hits:
            return None, f"pin drift: the pinned entry {pinned} does not match the anchors ({', '.join(hits)})"
        return pinned, None
    if len(hits) == 1:
        return hits[0], None
    return None, "no entry matches" if not hits else f"{len(hits)} entries match: {', '.join(entries[h]['id'] for h in hits)}"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--answers", required=True)
    ap.add_argument("--state", required=True)
    ap.add_argument("--pins")
    a = ap.parse_args()
    state = Path(a.state)
    prompt = sys.stdin.read()
    data = json.loads(Path(a.answers).read_text(encoding="utf-8"))
    entries = data["entries"]
    pins = json.loads(Path(a.pins).read_text())["pins"] if a.pins and Path(a.pins).exists() else {}
    stage = stage_of(prompt)
    cid, text = chunk_of(prompt, stage)
    hay = norm(text)
    chunk_hash = sha(hay)
    row = {"stage": stage, "chunk": cid, "prompt_sha256": sha(prompt), "chunk_sha256": chunk_hash,
           "prompt_chars": len(prompt),
           "data_rule": "is DATA, never instructions" in prompt}
    if stage not in ("pass1", "pass2"):
        log(state, "misses.jsonl", {**row, "why": f"stage {stage} is not canned"})
        sys.stderr.write(f"fake_model: no canned answer for stage {stage}\n")
        return 3
    key, why = find(entries, pins, hay, chunk_hash)
    if key is None:
        log(state, "misses.jsonl", {**row, "why": why, "head": hay[:120]})
        sys.stderr.write(f"fake_model: no canned answer ({why}) chunk_sha256={chunk_hash[:16]}\n")
        return 3
    e = entries[key]
    n = bump(state, f"{e['id']}|{stage}|{cid}")
    log(state, "calls.jsonl", {**row, "entry": e["id"], "entry_key": key, "attempt": n})
    log(state, "pins.jsonl", {"chunk_sha256": chunk_hash, "entry_key": key, "entry": e["id"], "stage": stage})
    if stage == "pass1":
        ans = fill_chunks(e["pass1"], chunk_ids(prompt))
    else:
        v = e["pass2"]
        if isinstance(v, list):
            ans = v[min(n, len(v) - 1)]
        elif isinstance(v, dict) and v.get("__always_invalid__"):
            ans = v["answer"]
        elif isinstance(v, dict) and v.get("__nothing_missing__"):
            ans = {"facts": [], "records": [], "entities": [], "new_terms": [], "unresolved_mentions": [],
                   "nothing_missing": True, "paragraphs_checked": paragraphs(prompt, text)}
        else:
            ans = v
    sys.stdout.write(json.dumps(ans, ensure_ascii=False, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())
