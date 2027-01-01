#!/usr/bin/env python3
"""Fake source adapter for the TotalRecall e2e and adapter-conformance tests. Speaks `tks-source/1` exactly.

    fake_adapter.py [--variant NAME] [--corpus FILE] <hello|list|fetch> [flags as the daily run passes them]

It serves the synthetic corpus (../corpus/corpus.json) by day: a version of an item exists once the clock has reached its `last`.
The clock is `TKS_FIXED_NOW` (what the e2e harness pins for `tks daily`; RFC 3339 or epoch seconds), else `E2E_NOW`. Without a
clock it answers `error usage` (exit 3): an e2e run must pin the clock.

Sources it serves (hello): mail (email, until), tickets (ticket), chat (slack, per_channel), meetings (meeting_summary).
Its own settings may live under the top-level key `e2e_fake` of `<config>/pull_sources.json`: `{"corpus": PATH, "variant": NAME}`
(the command-line flags win). It never writes into --config.

Every misbehaving variant (VARIANTS below) changes exactly one thing, so one conformance test pins one rule. Python 3.9, stdlib only.
"""
from __future__ import annotations

import json
import os
import signal
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

PROTOCOL = "tks-source/1"
HERE = Path(__file__).resolve().parent
DEFAULT_CORPUS = HERE.parent / "corpus" / "corpus.json"
SOURCES = {
    "mail": {"kinds": ["email"], "marks": "window", "until": True},
    "tickets": {"kinds": ["ticket"], "marks": "window", "until": False},
    "chat": {"kinds": ["slack"], "marks": "per_channel", "until": False},
    "meetings": {"kinds": ["meeting_summary"], "marks": "window", "until": False},
}

# name -> (request it affects, what it does). TEST-PLAN.md section C maps each to a test and the expected run outcome.
VARIANTS = {
    "good": ("-", "the reference behaviour"),
    "malformed_line": ("list", "prints a line that is not JSON between two candidates"),
    "non_object_line": ("list", "prints a JSON array line"),
    "unknown_type": ("list", "prints {\"type\": \"candidates\", ...}"),
    "missing_type": ("list", "prints a candidate object without `type`"),
    "non_utf8": ("list", "prints a line with a byte that is not UTF-8"),
    "wrong_version": ("hello", "protocol tks-source/2"),
    "minor_version": ("hello", "protocol tks-source/1.1 (ADP-3: exact match required)"),
    "no_protocol": ("hello", "hello without protocol"),
    "hello_missing_source": ("hello", "hello lists no entry for the requested source"),
    "hello_wrong_kinds": ("hello", "hello serves the source as `ticket` only (AP-4)"),
    "hello_bad_marks": ("hello", "marks = \"daily\""),
    "hello_twice": ("hello", "prints two hello messages"),
    "timeout_hello": ("hello", "sleeps 6 s (config hello_timeout_seconds = 2)"),
    "timeout_list": ("list", "sleeps 12 s before answering (config timeout_seconds = 3)"),
    "timeout_fetch": ("fetch", "sleeps 12 s before answering (config timeout_seconds = 3)"),
    "overflow": ("list", "prints 65 MiB of log lines (cap 64 MiB; ADP-11)"),
    "exit_nonzero_valid": ("list", "prints a complete valid listing, then exits 5"),
    "exit_refused_stderr": ("list", "prints nothing, `credentials expired` on stderr, exit 2"),
    "exit_usage": ("list", "exit 3 with a reason on stderr"),
    "signal": ("list", "kills itself with SIGKILL after printing a valid listing"),
    "grandchild": ("list", "starts a child that keeps stdout open for 20 s, prints a valid listing, exits 0 (ADP-12)"),
    "missing_last": ("list", "one candidate without `last`"),
    "null_last": ("list", "one candidate with `last: null` (valid)"),
    "bad_last": ("list", "one candidate with last `2030/03/04 09:00` (ADP-6: a protocol error, the one parser `to_utc_iso` does not read it)"),
    "offset_last": ("list", "candidates with `-08:00` offsets instead of Z (valid; must match decided after UTC conversion)"),
    "missing_key": ("list", "one candidate without `key`"),
    "multiline_key": ("list", "one candidate whose key holds a line feed"),
    "dup_key": ("list", "the first candidate printed twice (ADP-7: a protocol error since D16)"),
    "summary_bad_types": ("list", "a summary whose `truncated` is the string \"false\" and whose `dropped` count is a string (D16)"),
    "missing_summary": ("list", "candidates and no summary"),
    "two_summaries": ("list", "two summary lines"),
    "candidate_after_summary": ("list", "a candidate after the summary"),
    "log_after_summary": ("list", "log lines before and after the summary (valid)"),
    "blank_lines": ("list", "whitespace-only lines between messages (valid)"),
    "no_trailing_newline": ("list", "the last line has no line feed (valid)"),
    "truncated": ("list", "lists the 2 oldest candidates and says truncated: true (tla finding #3/#7)"),
    "cap_ignores_decided": ("list", "caps at 2 WITHOUT leaving out decided items first (tla finding #8, starvation)"),
    "unknown_error_code": ("list", "{\"type\": \"error\", \"code\": \"nope\"}"),
    "error_code_missing": ("list", "{\"type\": \"error\"} without code"),
    "item_code_on_list": ("list", "error `excluded` on list (ADP-10: refuses the source)"),
    "error_then_valid": ("list", "an error `refused` line, then a valid listing, exit 0 (the error wins)"),
    "wrong_kind": ("fetch", "meta.kind `ticket` for every document (ADP-5)"),
    "external_key_differs": ("fetch", "meta.external_key differs from the requested key (ADP-5, allowed)"),
    "fetch_two_documents": ("fetch", "two document lines"),
    "fetch_no_document": ("fetch", "only a log line, exit 0"),
    "fetch_email_body_text": ("fetch", "email meta with body_text and no messages (ADP-1)"),
    "fetch_body_html_mail": ("fetch", "email with messages AND a top-level body_html holding other text (ADP-2: ignored)"),
    "fetch_meta_not_object": ("fetch", "meta is a string"),
    "fetch_refused": ("fetch", "error `refused`, exit 2"),
    "fetch_failed": ("fetch", "error `failed`, exit 1"),
    "fetch_excluded": ("fetch", "error `excluded`, exit 4"),
    "automation_judge": ("hello", "declares `automation: judge`: with `--automation judge` an automated item is listed and sent as a document with `meta.automated` (D47)"),
}


# ------------------------------------------------------------------------------------------------ small helpers
def out(obj) -> None:
    sys.stdout.write(json.dumps(obj, ensure_ascii=False, sort_keys=True) + "\n")


def raw(text: str) -> None:
    sys.stdout.write(text)


def die(code: str, message: str, exit_code: int) -> None:
    out({"type": "error", "code": code, "message": message})
    sys.stdout.flush()
    sys.exit(exit_code)


def secs(iso: str) -> float:
    s = iso.strip()
    if len(s) == 10:
        s += "T00:00:00Z"
    s = s.replace("Z", "+00:00")
    if " " in s and "T" not in s:
        s = s.replace(" ", "T", 1)
    d = datetime.fromisoformat(s)
    if d.tzinfo is None:
        d = d.replace(tzinfo=timezone.utc)
    return d.timestamp()


def z(ts: float) -> str:
    return datetime.fromtimestamp(ts, timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def chat_ts(iso: str) -> str:
    return f"{int(secs(iso))}.000100"


def now_secs() -> float | None:
    for var in ("TKS_FIXED_NOW", "E2E_NOW"):
        v = os.environ.get(var, "").strip()
        if not v:
            continue
        try:
            return float(v)
        except ValueError:
            return secs(v)
    return None


def parse_args(argv: list) -> tuple:
    opts, i, cmd, flags = {}, 0, None, {}
    while i < len(argv):
        a = argv[i]
        if cmd is None and a in ("hello", "list", "fetch"):
            cmd = a
        elif a.startswith("--") and i + 1 < len(argv):
            (flags if cmd else opts)[a] = argv[i + 1]
            i += 1
        i += 1
    return cmd, opts, flags


def read_json(path: str | None, default):
    if not path:
        return default
    try:
        with open(path, encoding="utf-8") as fh:
            v = json.load(fh)
        return v if isinstance(v, type(default)) else default
    except (OSError, ValueError):
        return default


# ------------------------------------------------------------------------------------------------ corpus
def load_corpus(path: Path) -> list:
    with open(path, encoding="utf-8") as fh:
        return json.load(fh)["items"]


def current(items: list, source: str, now: float) -> dict:
    """key -> the newest version of the source's item that exists at `now`."""
    best: dict = {}
    for it in items:
        if it["src"] != source or secs(it["last"]) > now:
            continue
        k = it["key"]
        if k not in best or it["rev"] > best[k]["rev"]:
            best[k] = it
    return best


def candidate_of(it: dict) -> dict:
    meta = it["meta"]
    c = {"type": "candidate", "key": it["key"], "last": it["last"], "title": meta.get("subject", "")}
    msgs = meta.get("messages") or []
    if msgs:
        senders = []
        for m in msgs:
            if m["sender"] not in senders:
                senders.append(m["sender"])
        c["senders"] = senders
        c["preview"] = msgs[-1]["text"][:80]
    elif meta.get("requester"):
        c["senders"] = [meta["requester"]]
    if it["src"] == "tickets":
        c["status"] = "resolved" if any("Resolving" in e.get("text", "") for e in meta.get("entries", [])) else "open"
    if it.get("channel"):
        c["channel"] = it["channel"]
    return c


def listing(items: list, flags: dict, now: float, cap_without_decided: int | None = None) -> tuple:
    """-> (candidates, summary) for `list`, the reference behaviour."""
    source = flags.get("--source", "")
    since = flags.get("--since")
    until = flags.get("--until")
    decided = read_json(flags.get("--decided"), {})
    known = read_json(flags.get("--known"), {})
    marks = read_json(flags.get("--marks"), {})
    per_channel = SOURCES.get(source, {}).get("marks") == "per_channel"
    # D47: without `--automation judge` the adapter drops automated items itself (a bot's chat message at listing, the rest at fetch)
    judge = flags.get("--automation") == "judge"
    lo = secs(since) if since else 0.0
    hi = min(now, secs(until)) if until else now
    dropped: dict = {}
    cands = []
    for k, it in sorted(current(items, source, hi).items(), key=lambda kv: (kv[1]["last"], kv[0])):
        t = secs(it["last"])
        if per_channel and it.get("channel") in marks:
            try:
                if t <= float(marks[it["channel"]]):
                    continue
            except ValueError:
                pass
        elif t < lo:
            continue
        if it["meta"].get("automated") and it.get("list_drop_automated") and not judge:
            dropped["automated_sender"] = dropped.get("automated_sender", 0) + 1
            continue
        if cap_without_decided is None and decided.get(k) == z(t):
            dropped["decided_before"] = dropped.get("decided_before", 0) + 1
            continue
        kn = known.get(k)
        if isinstance(kn, dict) and isinstance(kn.get("modified"), str) and it["last"][:10] < kn["modified"][:10]:
            dropped["known_unchanged"] = dropped.get("known_unchanged", 0) + 1
            continue
        cands.append(candidate_of(it))
    summary = {"type": "summary", "dropped": dropped, "truncated": False, "served_by": "fake_adapter"}
    if cap_without_decided is not None and len(cands) > cap_without_decided:
        cands = cands[:cap_without_decided]
        summary["truncated"] = True
    if per_channel:
        ch: dict = {}
        for c in cands:
            ts = chat_ts(c["last"])
            if c.get("channel") and (c["channel"] not in ch or float(ts) > float(ch[c["channel"]])):
                ch[c["channel"]] = ts
        summary["channels"] = ch
        summary["held"] = []
    return cands, summary


# ------------------------------------------------------------------------------------------------ requests
def do_hello(variant: str, flags: dict) -> int:
    if variant == "timeout_hello":
        time.sleep(6)
    proto = {"wrong_version": "tks-source/2", "minor_version": "tks-source/1.1"}.get(variant, PROTOCOL)
    srcs = []
    for n, cap in SOURCES.items():
        e = {"name": n, "kinds": list(cap["kinds"]), "marks": cap["marks"], "until": cap["until"]}
        if variant == "hello_wrong_kinds" and n == "mail":
            e["kinds"] = ["ticket"]
        if variant == "hello_bad_marks" and n == "mail":
            e["marks"] = "daily"
        if variant == "hello_missing_source" and n == "mail":
            continue
        if variant == "automation_judge":
            e["automation"] = "judge"
        srcs.append(e)
    h = {"type": "hello", "protocol": proto, "adapter": "fake_adapter", "version": "1.0.0", "sources": srcs}
    if variant == "no_protocol":
        del h["protocol"]
    out(h)
    if variant == "hello_twice":
        out(h)
    return 0


def do_list(variant: str, flags: dict, items: list, now: float) -> int:
    if variant == "timeout_list":
        time.sleep(12)
    if variant == "exit_refused_stderr":
        sys.stderr.write("fake_adapter: credentials expired\n")
        return 2
    if variant == "exit_usage":
        sys.stderr.write("fake_adapter: --since is required\n")
        return 3
    if variant == "item_code_on_list":
        die("excluded", "the whole source matches an exclusion", 4)
    if variant == "unknown_error_code":
        out({"type": "error", "code": "nope", "message": "an unknown code"})
        return 1
    if variant == "error_code_missing":
        out({"type": "error", "message": "no code"})
        return 1
    if variant == "error_then_valid":
        out({"type": "error", "code": "refused", "message": "server busy"})
    if variant == "overflow":
        line = json.dumps({"type": "log", "message": "x" * 1022}) + "\n"   # 1,048 bytes with the line feed
        chunk = line * 1024
        for _ in range(66):                                                  # ~69 MB > 67,108,864
            sys.stdout.write(chunk)
        sys.stdout.flush()
    cap = 2 if variant in ("truncated", "cap_ignores_decided") else None
    cands, summary = listing(items, flags, now, cap_without_decided=cap if variant == "cap_ignores_decided" else None)
    if variant == "truncated" and len(cands) > 2:
        cands, summary["truncated"] = cands[:2], True
    if variant == "offset_last":
        for c in cands:
            c["last"] = datetime.fromtimestamp(secs(c["last"]), timezone.utc).astimezone(
                timezone(__import__("datetime").timedelta(hours=-8))).isoformat()
    if cands:
        first = cands[0]
        if variant == "missing_last":
            first.pop("last")
        elif variant == "null_last":
            first["last"] = None
        elif variant == "bad_last":
            first["last"] = first["last"][:4] + "/" + first["last"][5:7] + "/" + first["last"][8:10] + " " + first["last"][11:16]
        elif variant == "missing_key":
            first.pop("key")
        elif variant == "multiline_key":
            first["key"] = first["key"] + "\nx"
        elif variant == "missing_type":
            first.pop("type")
    if variant == "grandchild":
        subprocess.Popen(["sleep", "20"], stdout=sys.stdout, stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL)
    if variant == "log_after_summary":
        out({"type": "log", "message": f"listing {flags.get('--source')} since {flags.get('--since')}"})
    for i, c in enumerate(cands):
        out(c)
        if variant == "blank_lines":
            raw("   \n\n")
        if i == 0 and variant == "malformed_line":
            raw("{\"type\": \"candidate\", \"key\": \"broken\"\n")
        if i == 0 and variant == "non_object_line":
            raw("[1, 2, 3]\n")
        if i == 0 and variant == "unknown_type":
            out({"type": "candidates", "key": "x", "last": None})
        if i == 0 and variant == "non_utf8":
            sys.stdout.flush()
            sys.stdout.buffer.write(b'{"type": "log", "message": "caf\xff"}\n')
            sys.stdout.buffer.flush()
        if i == 0 and variant == "dup_key":
            out(c)
    if not cands and variant in ("malformed_line", "non_object_line", "unknown_type", "non_utf8", "dup_key"):
        raw("{\"type\": \"candidate\", \"key\": \"broken\"\n") if variant == "malformed_line" else None
        raw("[1, 2, 3]\n") if variant == "non_object_line" else None
        out({"type": "candidates", "key": "x", "last": None}) if variant == "unknown_type" else None
    if variant == "summary_bad_types":
        summary["truncated"] = "false"
        summary["dropped"] = {k: str(n) for k, n in summary.get("dropped", {}).items()} or {"automated_sender": "1"}
    if variant != "missing_summary":
        if variant == "no_trailing_newline":
            raw(json.dumps(summary, sort_keys=True))
        else:
            out(summary)
    if variant == "two_summaries":
        out(summary)
    if variant == "candidate_after_summary":
        out({"type": "candidate", "key": "late-1", "last": z(now)})
    if variant == "log_after_summary":
        out({"type": "log", "message": f"{len(cands)} candidates"})
    sys.stdout.flush()
    if variant == "signal":
        os.kill(os.getpid(), signal.SIGKILL)
    return 5 if variant == "exit_nonzero_valid" else 0


def do_fetch(variant: str, flags: dict, items: list, now: float, source: str) -> int:
    if variant == "timeout_fetch":
        time.sleep(12)
    key = flags.get("--key", "")
    it = current(items, source, now).get(key)
    if it is None:
        die("failed", f"no item {key!r} in source {source!r}", 1)
    if variant == "fetch_refused":
        die("refused", "server error", 2)
    if variant == "fetch_failed":
        die("failed", "unexpected answer from the source", 1)
    if variant == "fetch_excluded":
        die("excluded", "the key matches an exclusion", 4)
    if it.get("fetch_error"):
        fe = it["fetch_error"]
        die(fe["code"], fe["message"], fe["exit"])
    if it["meta"].get("automated") and flags.get("--automation") != "judge":
        die("automated", "the item holds only automated activity", 7)
    meta = json.loads(json.dumps(it["meta"]))
    body = None
    if variant == "wrong_kind":
        meta["kind"] = "ticket"
        meta.setdefault("description", "\n".join(m["text"] for m in meta.get("messages", [])) or "x")
    elif variant == "external_key_differs":
        meta["external_key"] = key + "-other"
    elif variant == "fetch_email_body_text" and meta["kind"] == "email":
        meta["body_text"] = "\n\n".join(m["text"] for m in meta.pop("messages"))
    elif variant == "fetch_body_html_mail" and meta["kind"] == "email":
        body = "<p>This HTML body must not appear in the stored document.</p>"
    elif variant == "fetch_meta_not_object":
        meta = "not an object"
    if variant == "fetch_no_document":
        out({"type": "log", "message": "nothing to send"})
        return 0
    out({"type": "document", "meta": meta, "body_html": body})
    if variant == "fetch_two_documents":
        out({"type": "document", "meta": meta, "body_html": body})
    return 0


def main(argv: list) -> int:
    cmd, opts, flags = parse_args(argv)
    cfg = read_json(os.path.join(flags["--config"], "pull_sources.json"), {}).get("e2e_fake", {}) if flags.get("--config") else {}
    cfg = cfg if isinstance(cfg, dict) else {}
    variant = opts.get("--variant") or cfg.get("variant") or "good"
    if variant not in VARIANTS:
        die("usage", f"unknown variant {variant!r}", 3)
    if cmd is None:
        die("usage", "expected hello, list or fetch", 3)
    if cmd == "hello":
        return do_hello(variant, flags)
    now = now_secs()
    if now is None:
        die("usage", "no clock: set TKS_FIXED_NOW (or E2E_NOW)", 3)
    source = flags.get("--source", "")
    if source not in SOURCES:
        die("refused", f"source {source!r} is not served by this adapter", 2)
    items = load_corpus(Path(opts.get("--corpus") or cfg.get("corpus") or DEFAULT_CORPUS))
    if cmd == "list":
        return do_list(variant, flags, items, now)
    return do_fetch(variant, flags, items, now, source)


if __name__ == "__main__":
    try:
        code = main(sys.argv[1:])
        sys.stdout.flush()
        sys.exit(code)
    except BrokenPipeError:
        sys.exit(1)
