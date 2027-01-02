#!/usr/bin/env python3
"""The e2e harness: run the scripted daily runs of the fixtures against a built `tks` on a fresh empty workspace, and check the
assertions of fixtures/expected/expected.json after each run.

    python3 tests/e2e/check_e2e.py --tks PATH/TO/tks [--workspace DIR] [--runs R01-R15] [--json OUT]

Steps per run: fixtures/tools/run_e2e.py (clock pinned with TKS_FIXED_NOW, fake source adapter, fake model as a `command`
transport). After each run the assertions whose `after` is that run or `every` are checked; `final` ones after the last run.

Matching rule (fixtures/TEST-PLAN.md "How a test runs"): each `expect` phrase must occur, case-insensitively, in the tool's text
answer or its JSON; each `never` phrase must not, read the same way (an item key names the documents made from it, a band phrase
one row of that band). Tools:
  tks_*      an MCP call (`tks mcp --tools full`, the assertion's `ask` as arguments)
  store      `grep_workspace` / `grep_run_dir`: the phrase must not occur in any file of the workspace / of the runs' directories and
             the candidate listings printed so far
  take       phrases `<key> <outcome>` against the run's `take` outputs (the key and the outcome in one result row)
  digest     the run's `finish` output and the digest it writes
  model      `misses: true`: the fake model's misses.jsonl is empty
Assertions whose expectation is a rule rather than a phrase (marks, decided items, the digest's shape, the fake model's calls, the
review answer and its undo, front matter, a second finish, the undecided-mark variant) have a scripted check (CUSTOM). After the
last run, `e2e_fix_undo_keeps_later_write` (MUST, D06), `e2e_concurrent_puts_manifest` (D05, D12), `e2e_search_index_aba` (MUST, D13),
`e2e_two_drains_one_answer` (D08) and
`e2e_redo_one_accepted_answer` (D34), `e2e_finish_postpass_with_unanswerable_steps` (MUST, D55/D56),
`e2e_undone_fix_stays_undone` (MUST, D58) and
`e2e_registry_torn_tail` (MUST, D04) run on copies of the workspace, and `e2e_policy_write_keeps_every_key`
(MUST, D07/D31), `e2e_ingest_symlink_loop` (MUST, D22), `e2e_config_dir_with_corpus_subdir` (MUST, D33; `--only-config-dir` runs
only it) and `e2e_mcp_answers_every_request_line` (MUST, D28; `--only-mcp-lines`
runs only it) and `e2e_concurrent_adds_distinct_ids` (MUST, D48; `--only-add-ids` runs only it) on a fresh one, and the run-lock checks (MUST, D09-D11:
`e2e_lock_stale_takeover_single_holder`, `e2e_begin_same_second_releases_lock`, `e2e_resume_or_new_after_lock`,
`e2e_long_extraction_keeps_lock`) each on a fresh workspace of their own (`--only-run-lock` runs only those). Before the first run's first `candidates --since`, `e2e_daily_since_out_of_range_refused`
(MUST, D44) sends that command out-of-range `--since` values: each exits 2 with the D17 refusal (never 101, a panic). Any
other assertion whose phrases are prose or whose arguments name a placeholder is reported as `manual` (none today). Exit 1 when a MUST assertion fails; SHOULD failures are
listed with their notes.
"""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
FX = HERE / "fixtures"
spec = importlib.util.spec_from_file_location("run_e2e", FX / "tools" / "run_e2e.py")
R = importlib.util.module_from_spec(spec)
spec.loader.exec_module(R)


def prose(p: str) -> bool:
    return bool(re.search(r" = | is empty|calls \(|at most \d|unchanged when|by both paths|a warning or|the review line|the --- lines|"
                          r"nothing new since|attempt \d|every one refused", p)) or len(p.split()) > 7


BAND = re.compile(r"(.+?)(?: \(([^)]+)\))?: ([a-z_]+(?: or [a-z_]+)*)(?: \((\d{4}-\d{2}-\d{2})\))?")
# assertions that need an earlier stateful step the harness does not script yet (the review answer and its undo)
STATEFUL: set = set()


def doc_ids_by_key(ws: Path) -> dict:
    """item key (the manifest's `source`) -> the document ids made from it"""
    try:
        man = json.loads((ws / "corpus" / "manifest.json").read_text())
    except (OSError, ValueError):
        return {}
    out: dict = {}
    for doc, e in man.items():
        if isinstance(e, dict) and e.get("source"):
            out.setdefault(e["source"], []).append(doc)
            base = str(e["source"]).rsplit("/", 1)[-1]      # a drop-folder or hand-added file: by its file name too
            if base != e["source"]:
                out.setdefault(base, []).append(doc)
    return out


class Mcp:
    def __init__(self, tks: str, ws: Path, env: dict, extra: tuple = ()):
        self.p = subprocess.Popen([tks, "mcp", "--workspace", str(ws), "--tools", "full", *extra], stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, env=env)
        self.n = 0
        self.call_raw("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "e2e", "version": "1"}})
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
        self.p.stdin.flush()

    def call_raw(self, method: str, params: dict) -> dict:
        self.n += 1
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params}) + "\n")
        self.p.stdin.flush()
        while True:
            line = self.p.stdout.readline()
            if not line:
                return {"error": {"message": "the MCP server closed its output"}}
            m = json.loads(line)
            if m.get("id") == self.n:
                return m

    def tool(self, name: str, args: dict) -> str:
        m = self.call_raw("tools/call", {"name": name, "arguments": args})
        if "error" in m:
            return "ERROR " + json.dumps(m["error"])
        r = m.get("result", {})
        text = "\n".join(c.get("text", "") for c in r.get("content", []))
        return text + "\n" + json.dumps(r.get("structuredContent", {}), ensure_ascii=False)

    def close(self):
        self.p.stdin.close()
        self.p.wait(timeout=30)


def grep_tree(root: Path, needle: str) -> list:
    hits = []
    for p in root.rglob("*"):
        if p.is_file():
            try:
                if needle.encode() in p.read_bytes():
                    hits.append(str(p.relative_to(root)))
            except OSError:
                pass
    return hits


def out_json(ctx: dict, run: str, name: str):
    """the parsed stdout of a step of a run (`*-<name>.out`), or None"""
    for f in sorted((ctx["out"] / run).glob(f"*-{name}.out")):
        try:
            return json.loads(f.read_text() or "null")
        except ValueError:
            return None
    return None


def doc_of(ctx: dict, key: str) -> str | None:
    ids = doc_ids_by_key(ctx["ws"]).get(key) or []
    return ids[0] if ids else None


def calls(ctx: dict, entry: str, stage: str) -> list:
    f = ctx["state"] / "calls.jsonl"
    rows = [json.loads(ln) for ln in f.read_text().splitlines() if ln.strip()] if f.exists() else []
    return [r for r in rows if r.get("entry") == entry and r.get("stage") == stage]


def tool_json(ctx: dict, name: str, args: dict) -> dict:
    m = ctx["mcp"].call_raw("tools/call", {"name": name, "arguments": args})
    if "error" in m:
        return {"error": m["error"]}
    return m.get("result", {}).get("structuredContent") or {}


def c_tk5(a, ctx):
    """decided items are never offered again: no candidate of this run was taken by an earlier run with the same `last`"""
    bad = []
    for src in R.SOURCES:
        c = out_json(ctx, ctx["run"], f"candidates-{src}") or {}
        for cand in c.get("candidates", []):
            if (src, cand.get("key"), cand.get("last")) in ctx["taken"]:
                bad.append(f"{src}/{cand.get('key')}")
        if c and not isinstance(c.get("dropped", {}).get("decided_before", 0), int):
            bad.append(f"{src}: dropped.decided_before is not a count")
    return ("fail", f"offered again: {bad}") if bad else ("pass", "")


def c_mk1(a, ctx):
    """window sources: last_pull = the run's start; chat: every listed channel's mark = its newest listed message time"""
    st = json.loads((ctx["ws"] / "config" / "pull_state.json").read_text())["sources"]
    bad = []
    for src in ("mail", "tickets", "meetings"):
        if st.get(src, {}).get("last_pull") != ctx["now"]:
            bad.append(f"{src} last_pull {st.get(src, {}).get('last_pull')} != {ctx['now']}")
    c = out_json(ctx, ctx["run"], "candidates-chat") or {}
    held = set(c.get("held") or [])
    for ch, ts in (c.get("channels") or {}).items():
        if ch not in held and st.get("chat", {}).get("channels", {}).get(ch) != ts:
            bad.append(f"chat {ch} mark {st.get('chat', {}).get('channels', {}).get(ch)} != listed {ts}")
    return ("fail", "; ".join(bad)) if bad else ("pass", "")


def c_misses(a, ctx):
    m = ctx["state"] / "misses.jsonl"
    n = len(m.read_text().splitlines()) if m.exists() else 0
    return ("pass", "") if n == 0 else ("fail", f"{n} misses")


def c_dg5(a, ctx):
    """at most 5 numbered Act on rows; the review line is the digest's last line"""
    d = (out_json(ctx, ctx["run"], "finish") or {}).get("digest") or {}
    lines = d.get("lines") or []
    if not lines:
        return "fail", "no digest lines"
    act = []
    if "Act on:" in lines:
        for ln in lines[lines.index("Act on:") + 1:]:
            if not re.match(r"\d+\. ", ln):
                break
            act.append(ln)
    bad = []
    if len(act) > 5:
        bad.append(f"{len(act)} Act on rows")
    if not lines[-1].startswith("Review"):
        bad.append(f"last line is {lines[-1][:60]!r}")
    return ("fail", "; ".join(bad)) if bad else ("pass", "")


def c_dd1(a, ctx):
    doc = doc_of(ctx, "quarry-cutover.md")
    if not doc:
        return "fail", "no document of quarry-cutover.md"
    return phrase_check(a, ctx["mcp"].tool("tks_doc_diff", {"doc_id": doc, "from_rev": 1, "to_rev": 2}), ctx)


def c_commitments_of(key):
    def f(a, ctx):
        doc = doc_of(ctx, key)
        if not doc:
            return "fail", f"no document of {key}"
        if a["expect"] == ["0 rows"]:
            r = tool_json(ctx, "tks_commitments", {"doc": doc})
            n = len(r.get("commitments", r.get("rows", [])) or [])
            return ("pass", "") if n == 0 else ("fail", f"{n} rows for {doc}")
        return phrase_check(a, ctx["mcp"].tool("tks_commitments", {"doc": doc}), ctx)
    return f


def c_md1(a, ctx):
    c = calls(ctx, "lt-105@r1", "pass2")
    att = sorted(x.get("attempt") for x in c)
    return ("pass", "") if att[:2] == [0, 1] and len(c) == 2 else ("fail", f"pass2 attempts {att}")


def c_md3(a, ctx):
    c = calls(ctx, "m-007@r1", "pass2")
    return ("pass", "") if len(c) == 3 else ("fail", f"{len(c)} pass2 calls (want max_item_tries = 3)")


def c_md5(a, ctx):
    c = calls(ctx, "random/t1@r1", "pass2")
    doc = doc_of(ctx, "random/t1")
    n = len((tool_json(ctx, "tks_commitments", {"doc": doc}) or {}).get("commitments") or []) if doc else -1
    return ("pass", "") if c and n == 0 else ("fail", f"{len(c)} pass2 calls, {n} rows")


def c_rv2(a, ctx):
    """answer the pack: TQ -> alias of Tess Quill, Pellworth -> a new Team"""
    r = tool_json(ctx, "tks_review_next", {"kind": "any"})
    want = {"TQ": "alias:person:tess-quill", "Pellworth": "new:Team"}
    answers, index = [], []
    for e in r.get("index", []):
        if e.get("head") in want:
            ch = next((c["label"] for c in e["choices"] if c["answer"] == want[e["head"]]), None)
            if ch:
                answers.append({"id": e["id"], "choice": ch})
                index.append(e)
    if not any(e["head"] == "TQ" for e in index):
        return "fail", f"pack has {[e.get('head') for e in r.get('index', [])]}"
    text = ctx["mcp"].tool("tks_review_answer", {"index": index, "answers": answers, "idempotency_key": "e2e-rv2-0001"})
    ok = "error" not in text[:6].lower() and all(x not in text for x in ("refused", "INVALID"))
    if not ok:
        return "fail", text[:300]
    if {e["head"] for e in index} != set(want):     # each question of the pack answered with its wanted choice
        return "fail", f"pack has {[e.get('head') for e in r.get('index', [])]}; answered {sorted(e['head'] for e in index)}"
    return "pass", ""


def c_rv5(a, ctx):
    r = tool_json(ctx, "tks_events", {"limit": 200})
    ev = [e for e in r.get("events", []) if e.get("surface") == "TQ" and not e.get("reverted")]
    if not ev:
        return "fail", "no TQ event"
    return phrase_check(a, ctx["mcp"].tool("tks_undo", {"event_id": ev[0]["event_id"], "idempotency_key": "e2e-rv5-0001"}), ctx)


def c_fm(which):
    def f(a, ctx):
        doc_id = doc_of(ctx, which)
        mine = [{"doc_id": doc_id}] if doc_id else []
        if which == "vendor-notes.md":
            err = "\n".join(f.read_text() for f in sorted((ctx["out"] / ctx["run"]).glob("*-manual-vendor-notes.md.*")))
            return ("pass", "") if "owner: rowan" in err else ("fail", "the add output names no `owner: rowan` line")
        if not mine:
            return "fail", f"no stored {which}"
        d = mine[0]
        doc = tool_json(ctx, "tks_document", {"doc_id": d["doc_id"], "include_text": True})
        if "error" in doc:
            return "fail", f"tks_document: {doc['error']}"
        dd = doc.get("document", doc)
        bad = []
        if a["id"] == "E-FM-1":
            if str(dd.get("title") or d.get("title")) != "Offsite notes":
                bad.append(f"title {dd.get('title') or d.get('title')!r}")
            if "draft" not in (dd.get("flags") or d.get("flags") or []):
                bad.append(f"flags {dd.get('flags') or d.get('flags')}")
            if re.search(r"(?m)^---\s*$", str(doc.get("text", ""))):
                bad.append("the --- lines are in the text")
        else:  # E-FM-2: the same file through `ingest` in a second workspace: the same date, title, flags and fidelity (D21)
            ws2 = ctx["ws"].parent / "fm2-ws"
            if not ws2.exists():
                subprocess.run([ctx["tks"], "agent", "init", str(ws2)], env=ctx["env"], capture_output=True, stdin=subprocess.DEVNULL, timeout=300)
                subprocess.run([ctx["tks"], "agent", "--workspace", str(ws2), "ingest", str(FX / "corpus/manual/offsite-notes.md"),
                                "--date", "2030-03-18"], env=ctx["env"], capture_output=True, stdin=subprocess.DEVNULL, timeout=600)
            man = json.loads((ws2 / "corpus" / "manifest.json").read_text() or "{}") if (ws2 / "corpus" / "manifest.json").exists() else {}
            ents = [e for e in man.values() if isinstance(e, dict)]
            if len(ents) != 1:
                bad.append(f"the ingest workspace holds {len(ents)} documents, want 1")
            for e in ents[:1]:
                # the manifest entry carries date, title and flags (not the fidelity: the class test compares that)
                for k in ("date", "title", "flags"):
                    va, vi = dd.get(k), e.get(k)
                    if k == "flags":
                        va, vi = sorted(va or []), sorted(vi or [])
                    if va != vi:
                        bad.append(f"{k}: add {va!r}, ingest {vi!r}")
        return ("fail", "; ".join(bad)) if bad else ("pass", "")
    return f


def c_dg6(a, ctx):
    """begin + finish again on the same clock after the last run: the second digest says nothing changed since the first"""
    g = ["--workspace", str(ctx["ws"]), "--backup-dest", str(ctx["ws"].parent / "e2e-backups-again"),
         "--review-dir", str(ctx["ws"].parent / "e2e-review-again")]
    # the checker's own writable MCP server holds the workspace lock, and a daily run refuses beside it (exit 3); `finish` would
    # then answer the finished R15 run's digest again. Stop it for the two commands, as a user stops theirs for the daily run.
    ctx["mcp"].close()
    try:
        for sub in ("begin", "finish"):
            p = subprocess.run([ctx["tks"], "daily", *g, sub], env=ctx["env"], capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=1800)
            if sub == "begin" and p.returncode != 0:
                return "fail", f"second begin exit {p.returncode}: {p.stdout[:200]} {p.stderr[-200:]}"
    finally:
        ctx["mcp"] = Mcp(ctx["tks"], ctx["ws"], ctx["env"])
    try:
        lines = json.loads(p.stdout)["digest"]["lines"]
    except (ValueError, KeyError, TypeError):
        return "fail", f"no digest: {p.stdout[:200]} {p.stderr[-200:]}"
    first = lines[0] if lines else ""
    return ("pass", "") if re.search(r"(?<!\d)0 to act on|nothing (new|changed)", first) else ("fail", f"first line {first!r}")


def c_mk2(a, ctx):
    """C-MARK-UNDECIDED: R01, then R02 taking only m-002 of the mail listing (m-011 neither taken nor dropped): the mail mark stays"""
    ws2 = ctx["ws"].parent / "mk2-ws"
    if ws2.exists():
        return "pass" if ctx.get("mk2") else "fail", ctx.get("mk2_detail", "")
    runs = [r for r in json.loads((FX / "runs.json").read_text())["runs"] if r["run"] in ("R01", "R02")]
    before = None
    for rid, name, argv, env_ in R.plan(runs, ws2, ctx["tks"]):
        env = {**os.environ, **env_}
        if argv == "setup_config":
            R.setup_config(ws2)
            continue
        if isinstance(argv, tuple):
            if argv[0] == "stage":
                for fname, rel in argv[1].items():
                    shutil.copy(FX / rel, ws2 / "inbox" / "design" / fname)
                continue
            keys = ["m-002"] if (rid, argv[1]) == ("R02", "mail") else ctx["listed2"].get((rid, argv[1]), [])
            if not keys:
                continue
            argv = [ctx["tks"], "daily", "--workspace", str(ws2), "take", "--source", argv[1], *[x for k in keys for x in ("--key", k)]]
        if rid == "R02" and name == "begin":
            before = json.loads((ws2 / "config" / "pull_state.json").read_text())["sources"]["mail"]["last_pull"]
        p = subprocess.run(argv, env=env, capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=1800)
        if name.startswith("candidates-"):
            try:
                ctx["listed2"][(rid, name.split("-", 1)[1])] = [c["key"] for c in json.loads(p.stdout).get("candidates", [])]
            except ValueError:
                pass
    after = json.loads((ws2 / "config" / "pull_state.json").read_text())["sources"]["mail"]["last_pull"]
    ctx["mk2"], ctx["mk2_detail"] = after == before, f"mail last_pull {before} -> {after}"
    return ("pass", "") if after == before else ("fail", ctx["mk2_detail"])


# the newest Quarry target date each run knows (m-001 r1 in R01, its r2 slip in R04, its r3 slip in R08)
QUARRY_NEWEST = (("R01", "2030-03-15"), ("R04", "2030-03-29"), ("R08", "2030-04-12"))
CURRENT_VALUE = re.compile(r"(?m)^\s*value (\d{4}-\d{2}-\d{2}) stated \S+ \[current\]")


def current_values(text: str) -> set:
    """the values a recall answer slot marks `[current]` (`value D stated S [current] ...` rows)"""
    return set(CURRENT_VALUE.findall(text))


def c_ma7(a, ctx):
    """E-MA-7: the runbook ask and its chat copy are one row (copies collapse): exactly one row names the runbook due 2030-03-13"""
    text = ctx["mcp"].tool(a["tool"], a["ask"])
    res = phrase_check(a, text, ctx)
    if res[0] != "pass":
        return res
    rows = [ln for ln in text.lower().splitlines() if ln.startswith("- [") and "rollback runbook" in ln and "2030-03-13" in ln]
    return ("pass", "") if len(rows) == 1 else ("fail", f"{len(rows)} rows name the runbook due 2030-03-13: {rows[:3]}")


def c_inv8(a, ctx):
    """E-INV-8: the answer slot of the Quarry target date names exactly one current value, the newest one the run knows"""
    want = [d for rid, d in QUARRY_NEWEST if rid <= ctx["run"]][-1]
    text = ctx["mcp"].tool("tks_recall", a["ask"])
    cur = current_values(text)
    if cur != {want}:
        return "fail", f"current values {sorted(cur)}, want [{want!r}]: {text[:300]!r}"
    return "pass", ""


# e2e_ingest_redacts_credentials (fix-plan D03, WSC-15): a synthetic meeting invite whose bridge URL, label and one-tap dial string
# carry passcodes, ingested with corpus/manual/ into a fresh workspace and also sent through MCP tks_add_document
SEC1_TEXT = ("Subject: Quarry cutover bridge\n\nJoin: https://meet.example.com/j/88120034?pwd=Qy7Hb2VvPq9Ze\n"
             "Meeting passcode: 30412257\nOne tap: +1 555 0142,,88120034#,,,,*771209#\n"
             "Tess Quill will run the cutover on 2030-03-20.\n")
SEC1_SECRETS = ["Qy7Hb2VvPq9Ze", "30412257", "771209"]


def c_sec1(a, ctx):
    """D03: no credential of the invite is stored by `tks agent ingest` nor by MCP tks_add_document; the rest of the text is"""
    ws3 = ctx["ws"].parent / "sec1-ws"
    inbox = ctx["ws"].parent / "sec1-inbox"
    if not ws3.exists():
        shutil.copytree(FX / "corpus" / "manual", inbox)
        (inbox / "quarry-bridge.md").write_text(SEC1_TEXT, encoding="utf-8")
        subprocess.run([ctx["tks"], "agent", "init", str(ws3)], env=ctx["env"], capture_output=True, stdin=subprocess.DEVNULL, timeout=300)
        p = subprocess.run([ctx["tks"], "agent", "--workspace", str(ws3), "ingest", str(inbox), "--date", "2030-03-18"],
                           env=ctx["env"], capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=600)
        ctx["sec1_ingest"] = (p.returncode, p.stderr[-300:])
        m = Mcp(ctx["tks"], ws3, ctx["env"])
        ctx["sec1_mcp"] = m.tool("tks_add_document", {"external_key": "mcp/quarry-bridge", "text": SEC1_TEXT, "date": "2030-03-18",
                                                      "fidelity": "STT_SUMMARY"})[:300]
        m.close()
    bad = []
    rc, err = ctx.get("sec1_ingest", (0, ""))
    if rc != 0:
        bad.append(f"ingest exit {rc}: {err}")
    if ctx.get("sec1_mcp", "").startswith("ERROR"):
        bad.append(f"tks_add_document: {ctx['sec1_mcp']}")
    for s_ in SEC1_SECRETS:
        hits = grep_tree(ws3, s_)
        if hits:
            bad.append(f"{s_[:3]}... stored in {hits}")
    try:
        man = json.loads((ws3 / "corpus" / "manifest.json").read_text())
    except (OSError, ValueError):
        man = {}
    if len(man) < 4:
        bad.append(f"{len(man)} documents in the manifest (3 ingested files + 1 MCP document expected)")
    if not grep_tree(ws3 / "corpus", "88120034") or not grep_tree(ws3 / "corpus", "Tess Quill will run the cutover"):
        bad.append("the meeting id or the rest of the invite was not kept")
    return ("fail", "; ".join(bad)) if bad else ("pass", "")


CUSTOM = {"E-TK-5": c_tk5, "E-MK-1": c_mk1, "E-MD-6": c_misses, "E-DG-5": c_dg5, "E-DD-1": c_dd1,
          "E-MD-1": c_md1, "E-MD-2": c_commitments_of("lt-105"), "E-MD-3": c_md3, "E-MD-4": c_commitments_of("m-007"),
          "E-MD-5": c_md5, "E-RV-2": c_rv2, "E-RV-5": c_rv5, "E-FM-1": c_fm("offsite-notes.md"),
          "E-FM-2": c_fm("offsite-notes.md"), "E-FM-3": c_fm("vendor-notes.md"), "E-DG-6": c_dg6, "E-MK-2": c_mk2,
          "E-SEC-1": c_sec1, "E-INV-8": c_inv8, "E-MA-7": c_ma7}


BAD_SINCE = ["2026-13-45", "2026-02-30T00:00:00Z", "2030-00-10", "2029-02-29", "2031-04-31T08:00:00Z",
             "2030-06-15T24:00:00Z", "2030-06-15T23:60:00Z", "2030-06-15T23:59:60Z"]


def c_since_out_of_range(argv: list, env: dict) -> tuple:
    """D44: `tks daily candidates --since <out-of-range month, day or time>` exits 2 with the D17 refusal, never 101 (a panic);
    run before the real listing, so a value the base accepts cannot change what the run lists"""
    i = argv.index("--since")
    bad = []
    for v in BAD_SINCE:
        p = subprocess.run([*argv[:i + 1], v, *argv[i + 2:]], env=env, capture_output=True, text=True, timeout=300,
                           stdin=subprocess.DEVNULL)
        said = p.stdout + p.stderr
        if p.returncode != 2 or "is not a date or an ISO time" not in said or v not in said:
            bad.append(f"{v}: exit {p.returncode} {(p.stdout + p.stderr).strip()[-120:]!r}")
    return ("fail", "; ".join(bad)[:600]) if bad else ("pass", "")


def c_ingest_symlink_loop(tks: str, env: dict, tmp: Path) -> tuple:
    """e2e_ingest_symlink_loop (D22, WSC-28): `tks agent ingest` of a folder holding the two manual documents, a link back to the
    folder, a link to itself one level down, a second link back from below (2^depth paths when links are followed), a hidden folder
    and a picture, into a fresh workspace. MUST: the command ends within 120 s with exit 0, stores each document once, and its JSON
    lists every other entry in `skips` with its reason (`symlink_loop` x3, `hidden`, `suffix`), each counted in `skipped`."""
    d = tmp / "loop-ingest"
    if d.exists():
        shutil.rmtree(d)
    tree = d / "notes"
    (tree / "sub").mkdir(parents=True)
    for n in ("offsite-notes.md", "vendor-notes.md"):
        shutil.copy(FX / "corpus" / "manual" / n, (tree if n.startswith("off") else tree / "sub") / n)
    os.symlink("..", tree / "sub" / "back")
    os.symlink(".", tree / "sub" / "here")
    os.symlink("..", tree / "sub" / "back2")
    (tree / ".cache").mkdir()
    (tree / ".cache" / "old.md").write_text("cached\n")
    (tree / "chart.png").write_bytes(b"\x89PNG")
    want = {"sub/back": "symlink_loop", "sub/back2": "symlink_loop", "sub/here": "symlink_loop", ".cache": "hidden",
            "chart.png": "suffix"}
    w = d / "ws"
    p = subprocess.run([tks, "agent", "init", str(w)], env=env, capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=300)
    if p.returncode != 0:
        return "fail", f"tks agent init: exit {p.returncode}: {p.stderr.strip()[-200:]}"
    try:
        p = subprocess.run([tks, "agent", "--workspace", str(w), "--json", "ingest", str(tree), "--date", "2030-03-18"], env=env,
                           capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=120)
    except subprocess.TimeoutExpired:
        shutil.rmtree(d, ignore_errors=True)
        return "fail", "tks agent ingest did not end within 120 s (the walk follows the link cycle)"
    try:
        if p.returncode != 0:
            return "fail", f"tks agent ingest: exit {p.returncode}: {p.stderr.strip()[-300:]}"
        try:
            r = json.loads(p.stdout)
        except ValueError:
            return "fail", f"no JSON result: {p.stdout[:200]!r}"
        bad = []
        if r.get("created") != 2 or r.get("files") != 2:
            bad.append(f"files {r.get('files')}, created {r.get('created')}, want 2 and 2")
        got = {}
        for sk in r.get("skips") or []:
            rel = os.path.relpath(sk.get("path", ""), tree)
            got[rel] = sk.get("reason")
        for k, v in want.items():
            if got.get(k) != v:
                bad.append(f"{k}: skip {got.get(k)!r}, want {v}")
        extra = sorted(set(got) - set(want))
        if extra:
            bad.append(f"unexpected skips {extra}")
        sk = r.get("skipped") or {}
        if sk.get("symlink_loop") != 3 or sk.get("hidden") != 1 or sk.get("suffix") != 1:
            bad.append(f"skipped {sk}")
        detail = f"files {r.get('files')}, created {r.get('created')}, skips {sorted(got.items())}"
        return ("fail", f"{detail}; {bad[:4]}") if bad else ("pass", detail)
    finally:
        shutil.rmtree(d, ignore_errors=True)


def c_mcp_answers_every_request_line(tks: str, env: dict, tmp: Path) -> tuple:
    """e2e_mcp_answers_every_request_line (D28, MCP-16/17/23): a real `tks mcp` on a fresh workspace is fed, one line each, text that
    does not parse, a line that is not UTF-8, a number, a string, a batch array, an object without `method`, a line one byte over the
    2 MiB input limit and one of 6 MiB, and a notification, each followed by a `ping`; then a `tools/list`. MUST: every line but the
    notification gets its answer in order (-32700, -32600 with id null, -32600 with the request's id, TOO_LARGE as -32000), every
    ping and the tools/list are answered, all within 60 s (a server that skips a line leaves the client waiting: timed out)."""
    d = tmp / "mcp-lines"
    if d.exists():
        shutil.rmtree(d)
    d.mkdir(parents=True)
    w = d / "ws"
    p = subprocess.run([tks, "agent", "init", str(w)], env=env, capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=300)
    if p.returncode != 0:
        return "fail", f"tks agent init: exit {p.returncode}: {p.stderr.strip()[-200:]}"
    limit = 2 * 1024 * 1024
    pad_head = '{"jsonrpc":"2.0","id":"big","method":"ping","params":{"pad":"'
    lines = [  # (bytes, want: None = no answer, else (id, code or "result"))
        (b'{"jsonrpc": "2.0", "id": 1, "method": "ping"', (None, -32700)),
        (b"\xff\xfe not text", (None, -32700)),
        (b"2030", (None, -32600)),
        (b'"tools/list"', (None, -32600)),
        (b'[{"jsonrpc": "2.0", "id": 2, "method": "ping"}]', (None, -32600)),
        (b'{"jsonrpc": "2.0", "id": 3}', (3, -32600)),
        ((pad_head + "x" * (limit + 1 - len(pad_head) - 3) + '"}}').encode(), (None, -32000)),
        (b"[" * (3 * limit), (None, -32000)),
        (b'{"jsonrpc": "2.0", "method": "notifications/initialized"}', None),
    ]
    feed = bytearray()
    want = []
    for n, (line, w_) in enumerate(lines):
        feed += line + b"\n"
        if w_ is not None:
            want.append(w_)
        feed += json.dumps({"jsonrpc": "2.0", "id": f"p{n}", "method": "ping"}).encode() + b"\n"
        want.append((f"p{n}", "result"))
    feed += json.dumps({"jsonrpc": "2.0", "id": "list", "method": "tools/list"}).encode() + b"\n"
    want.append(("list", "result"))
    try:
        p = subprocess.run([tks, "mcp", "--workspace", str(w), "--tools", "daily"], input=bytes(feed), env=env, capture_output=True,
                           timeout=60)
    except subprocess.TimeoutExpired as e:
        out = (e.stdout or b"").decode(errors="replace").splitlines()
        shutil.rmtree(d, ignore_errors=True)
        return "fail", f"tks mcp did not answer every line within 60 s ({len(out)} answers of {len(want)})"
    shutil.rmtree(d, ignore_errors=True)
    got = []
    for ln in p.stdout.decode(errors="replace").splitlines():
        try:
            got.append(json.loads(ln))
        except ValueError:
            return "fail", f"an answer line is not JSON: {ln[:200]!r}"
    bad = []
    for i, (wid, code) in enumerate(want):
        g = got[i] if i < len(got) else None
        if g is None:
            bad.append(f"#{i} no answer (want id {wid!r} {code})")
            continue
        ok = g.get("id") == wid and ("result" in g if code == "result" else g.get("error", {}).get("code") == code)
        if code == -32000:
            ok = ok and g["error"].get("data", {}).get("code") == "TOO_LARGE"
        if ok and wid == "list":
            ok = len(g["result"].get("tools", [])) > 0
        if not ok:
            bad.append(f"#{i} got {json.dumps(g)[:160]} want id {wid!r} {code}")
    if len(got) > len(want):
        bad.append(f"{len(got) - len(want)} answers too many (a notification was answered?)")
    if p.returncode != 0:
        bad.append(f"exit {p.returncode}: {p.stderr.decode(errors='replace').strip()[-200:]}")
    if bad:
        return "fail", f"{len(bad)} of {len(want)} answers wrong: " + "; ".join(bad[:6])
    return "pass", f"{len(want)} answers in order for {len(lines)} bad or edge lines, each ping and the tools/list"


def c_config_dir_with_corpus_subdir(tks: str, env: dict, tmp: Path) -> tuple:
    """e2e_config_dir_with_corpus_subdir (D33): a fresh `tks init` workspace (`corpus_dir` = `corpus`, the default) with a seeded
    service whose aliases are invented one-word names. MUST: (1) an `alias_guard.json` only in `<root>/config` is read
    (`alias_guard check` calls its `extra_words` alias unspecific); (2) one only in `<corpus>/config`, the fallback, is read; (3) with
    one in each place the root's is read and stderr has the warning naming the file; (4) an `entity_anchors.json` only in
    `<corpus>/config` is read (`anchors plan` finds its service name, trimmed, in a document). The holiday calendar's directory is
    checked by `class_workspace_config_has_one_directory` (only the daily's in-process `passes` opens a workspace with a root)."""
    d = tmp / "config-dir"
    if d.exists():
        shutil.rmtree(d)
    d.mkdir(parents=True)
    seedf = d / "seed.json"
    seedf.write_text(json.dumps({"services": {"service:quarnel": {"type": "Service", "name": "Quarnel Works",
                                                                   "aliases": ["ferrisk", "quillet", "marrowind"]}}}))
    w = d / "ws"
    p = subprocess.run([tks, "init", str(w), "--seed", str(seedf)], env=env, capture_output=True, text=True, timeout=300,
                       stdin=subprocess.DEVNULL)
    if p.returncode != 0:
        return "fail", f"tks init: exit {p.returncode}: {p.stderr.strip()[-200:]}"
    corpus = w / json.loads((w / "workspace.json").read_text()).get("poc", {}).get("corpus_dir", "corpus")
    if corpus == w:
        return "fail", "the fresh workspace's corpus_dir is '.', not a subdirectory"
    rc, cc = w / "config", corpus / "config"
    rc.mkdir(exist_ok=True)
    cc.mkdir(exist_ok=True)

    def guard(words_root, words_corpus):
        for c, words in ((rc, words_root), (cc, words_corpus)):
            f_ = c / "alias_guard.json"
            if words is None:
                f_.unlink(missing_ok=True)
            else:
                f_.write_text(json.dumps({"word_files": [], "extra_words": words}))
        q = subprocess.run([tks, "alias_guard", "--workspace", str(w), "check"], env=env, capture_output=True, text=True,
                           timeout=300, stdin=subprocess.DEVNULL)
        flagged = sorted(a for a in ("ferrisk", "quillet", "marrowind")
                         if any(f"'{a}'" in ln and "common_word" in ln for ln in q.stdout.splitlines()))
        warned = any(ln.startswith("WARNING: alias_guard.json is in ") for ln in q.stderr.splitlines())
        return q.returncode, flagged, warned, q.stderr.strip()[-200:]

    bad = []
    for what, r_, c_, want, want_warn in (("root only", ["ferrisk"], None, ["ferrisk"], False),
                                           ("corpus only (fallback)", None, ["quillet"], ["quillet"], False),
                                           ("both places", ["ferrisk"], ["quillet"], ["ferrisk"], True)):
        code, got, warned, err = guard(r_, c_)
        if code != 0 or got != want or warned != want_warn:
            bad.append(f"alias_guard.json {what}: exit {code}, unspecific {got} (want {want}), warning {warned} "
                       f"(want {want_warn}) {err}")
    guard(None, None)
    # entity_anchors.json in the corpus only: the scan finds its name in an added document
    (cc / "entity_anchors.json").write_text(json.dumps({"service_names": [" Quarnel Relay "]}))
    doc = d / "relay.md"
    doc.write_text("---\ntitle: Relay cutover\ndate: 2030-04-02\nkind: meeting\nfidelity: STT_SUMMARY\n---\n\n"
                   "The Quarnel Relay cutover moves to the north rack on 2030-04-09.\n")
    a = subprocess.run([tks, "--workspace", str(w), "add", str(doc)], env=env, capture_output=True, text=True, timeout=300,
                       stdin=subprocess.DEVNULL)
    if a.returncode != 0:
        bad.append(f"tks add: exit {a.returncode}: {a.stderr.strip()[-200:]}")
    planf = d / "plan.json"
    pl = subprocess.run([tks, "--workspace", str(w), "anchors", "plan", "--out", str(planf)], env=env, capture_output=True,
                        text=True, timeout=300, stdin=subprocess.DEVNULL)
    names = [a.get("name") for a in json.loads(planf.read_text()).get("entities", [])] if planf.is_file() else []
    if pl.returncode != 0 or "Quarnel Relay" not in names:
        bad.append(f"entity_anchors.json in the corpus only: anchors plan exit {pl.returncode}, provisional names {names[:5]}: "
                   f"{pl.stderr.strip()[-200:]}")
    shutil.rmtree(d, ignore_errors=True)
    if bad:
        return "fail", "; ".join(bad)
    return "pass", "root first, the corpus as the fallback, a warning when both hold the file (alias guard, anchors)"


def c_policy_write_keeps_every_key(tks: str, env: dict, tmp: Path) -> tuple:
    """e2e_policy_write_keeps_every_key (D07, D31): `tks init DIR --policies FILE` writes the policies of a live-shaped file (the
    `poc` keys precheck, derive, idempotency_days, leases, owner, owner_roles, passes, sources_auto, sources_auto_max; threads)
    plus keys this build does not model at several depths; every key comes back in workspace.json, the unmodelled ones verbatim,
    and `precheck policy` reads the stored precheck values. A file with a wrong-typed value is refused and writes nothing."""
    pol = {"poc": {"derive": True, "idempotency_days": 7, "leases": "off", "owner": "person:rowan-vale", "owner_roles": ["team lead"],
                   "passes": {"relations": 1}, "sources_auto": True, "sources_auto_max": None,
                   "precheck": {"enabled": True, "choices": True, "proposals": False, "prefill": True, "auto_resolve": False,
                                "promote": False, "items": 40},
                   "entities": {"anchors": "provisional", "later_kind": "barge"}, "quay_mode": "tidal"},
           "threads": {"status_lines": True}, "recall": {"lantern": [1, 2]}, "harbour": {"since": "2030-06-01"}}
    verbatim = ["/poc/precheck", "/poc/entities", "/poc/quay_mode", "/recall/lantern", "/harbour"]
    d = tmp / "policy-ws"
    if d.exists():
        shutil.rmtree(d)
    d.mkdir()
    f = d / "policies.json"
    f.write_text(json.dumps(pol))
    w = d / "ws"
    p = subprocess.run([tks, "init", str(w), "--policies", str(f)], env=env, capture_output=True, text=True, timeout=300,
                       stdin=subprocess.DEVNULL)
    if p.returncode != 0:
        return "fail", f"tks init --policies: exit {p.returncode}: {p.stderr.strip()[-200:]}"
    disk = json.loads((w / "workspace.json").read_text()).get("policies", {})

    def paths(v, pre=""):
        out = {}
        if isinstance(v, dict):
            for k, x in v.items():
                out[f"{pre}/{k}"] = x
                out.update(paths(x, f"{pre}/{k}"))
        return out
    want, got = paths(pol), paths(disk)
    lost = [k for k in want if k not in got]
    changed = [k for k in verbatim if got.get(k) != want[k]]
    if lost or changed:
        return "fail", f"keys lost by the policy write {lost}; not verbatim {changed}"
    q = subprocess.run([tks, "--workspace", str(w), "precheck", "policy"], env=env, capture_output=True, text=True, timeout=300,
                       stdin=subprocess.DEVNULL)
    try:
        shown = json.loads(q.stdout)
    except ValueError:
        return "fail", f"precheck policy: exit {q.returncode}: {q.stderr.strip()[-200:]}"
    if shown.get("items") != 40 or shown.get("choices") is not True or shown.get("prefill") is not True:
        return "fail", f"precheck policy does not read the stored precheck: {shown}"
    f.write_text(json.dumps({"poc": {"precheck": {"enabled": "yes"}}}))
    w2 = d / "ws2"
    r = subprocess.run([tks, "init", str(w2), "--policies", str(f)], env=env, capture_output=True, text=True, timeout=300,
                       stdin=subprocess.DEVNULL)
    if r.returncode == 0 or (w2 / "workspace.json").exists():
        return "fail", f"a wrong-typed policy was written (exit {r.returncode})"
    return "pass", ""


def c_fix_undo_keeps_later_write(ws: Path, tks: str, env: dict, tmp: Path) -> tuple:
    """e2e_fix_undo_keeps_later_write (D06, TLA UndoComposition LaterWriteKept): on a copy of the workspace after the last run,
    `commitments fix apply` moves the due date of two rows, a later review answer (an apply of `source: review`) moves one of them
    again, then `commitments fix undo` of the first apply: the row the review answer changed keeps the review's date and is
    reported skipped; the other row gets its date back."""
    import sqlite3
    w = tmp / "undo-ws"
    if w.exists():
        shutil.rmtree(w)
    shutil.copytree(ws, w, symlinks=True)
    loc = json.loads((w / "workspace.json").read_text()).get("location", {}).get("path", "tks.db")
    db = sqlite3.connect(f"file:{w / loc}?mode=ro", uri=True)

    def due(rid: str):
        return db.execute("SELECT due FROM commitments WHERE rec_id=?", (rid,)).fetchone()[0]

    ids = [r[0] for r in db.execute("SELECT rec_id FROM commitments ORDER BY rec_id LIMIT 2")]
    if len(ids) < 2:
        return "fail", f"fewer than 2 commitment rows in the workspace ({len(ids)})"
    a, b = ids
    was = {r: due(r) for r in ids}

    def apply(name: str, corr: dict) -> subprocess.CompletedProcess:
        (tmp / f"{name}.plan.json").write_text(json.dumps({"corrections": corr}))
        return subprocess.run([tks, "--workspace", str(w), "commitments", "fix", "apply", "--plan", str(tmp / f"{name}.plan.json"),
                               "--undo-file", str(tmp / f"{name}.undo.json")], env=env, capture_output=True, text=True,
                              stdin=subprocess.DEVNULL, timeout=600)

    for f in tmp.glob("undo-*.undo.json"):
        f.unlink()
    p1 = apply("undo-fix", {r: {"old": {"due": was[r]}, "set": {"due": d}, "rules": ["due_resolve"], "evidence": [], "source": "rule"}
                            for r, d in ((a, "2031-02-03"), (b, "2031-02-04"))})
    p2 = apply("undo-review", {a: {"old": {"due": "2031-02-03"}, "set": {"due": "2031-03-15"}, "rules": [], "evidence": [],
                                   "source": "review"}})
    if p1.returncode or p2.returncode:
        return "fail", f"apply exit {p1.returncode}/{p2.returncode}: {(p1.stderr + p2.stderr)[-300:]}"
    u = subprocess.run([tks, "--workspace", str(w), "commitments", "fix", "undo", str(tmp / "undo-fix.undo.json")], env=env,
                       capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=600)
    got = {r: due(r) for r in ids}
    db.close()
    bad = []
    if u.returncode:
        bad.append(f"undo exit {u.returncode}: {u.stderr[-200:]}")
    if got[a] != "2031-03-15":
        bad.append(f"{a}: the review answer's due 2031-03-15 was overwritten with {got[a]!r}")
    if got[b] != was[b]:
        bad.append(f"{b}: due {got[b]!r}, not restored to {was[b]!r}")
    if a not in u.stdout or "skipped" not in u.stdout:
        bad.append(f"the undo does not report {a} skipped: {u.stdout[:200]!r}")
    return ("fail", "; ".join(bad)) if bad else ("pass", u.stdout.strip()[:300])


def manifest_db_disagreements(w: Path) -> tuple:
    """(documents, disagreements) of a workspace: every database document has one manifest entry and the reverse; each entry's
    revision and listed revisions (number, text hash) are the database's (D05). Counts and ids only."""
    import sqlite3
    loc = json.loads((w / "workspace.json").read_text()).get("location", {}).get("path", "tks.db")
    db = sqlite3.connect(f"file:{w / loc}?mode=ro", uri=True)
    docs = {d: c for d, c in db.execute("SELECT doc_id, current_revision FROM documents")}
    revs: dict = {}
    for d, r, sha in db.execute("SELECT doc_id, revision, text_sha256 FROM document_revisions"):
        revs.setdefault(d, {})[r] = sha
    db.close()
    try:
        man = json.loads((w / "corpus" / "manifest.json").read_text())
    except (OSError, ValueError) as e:
        return len(docs), [f"manifest unreadable: {e}"]
    bad = [f"{d}: manifest entry without a database row" for d in man if d not in docs]
    for d, cur in docs.items():
        e = man.get(d)
        if not isinstance(e, dict):
            bad.append(f"{d}: no manifest entry (revision {cur})")
            continue
        if int(e.get("revision") or 1) != cur:
            bad.append(f"{d}: manifest revision {e.get('revision')}, database {cur}")
        listed = {int(x["revision"]): x.get("text_sha256") for x in e.get("revisions") or [] if isinstance(x, dict)}
        if listed and listed != revs.get(d, {}):
            bad.append(f"{d}: manifest revisions {sorted(listed)} differ from the database's {sorted(revs.get(d, {}))}")
        if not listed and len(revs.get(d, {})) > 1:
            bad.append(f"{d}: {len(revs[d])} revisions stored, none listed")
    return len(docs), bad


QUARRY_DATES = ("2030-03-15", "2030-03-29", "2030-04-12")


class ReaderDuringWrites(threading.Thread):
    """e2e_reader_during_writes (D14, TLA WalOpen PostValidate / UnitOnRo; E-INV-8): a read-only `tks mcp` started once the
    database exists asks `tks_recall` "Quarry target date" every 200 ms while the daily runs write. Each answer is kept with the
    run that was writing then."""

    def __init__(self, tks: str, ws: Path, env: dict):
        super().__init__(daemon=True)
        self.tks, self.ws, self.env = tks, ws, env
        self.stop = threading.Event()
        self.run_id = "R00"
        self.answers: list = []   # (run, text)

    @staticmethod
    def ask(mcp: Mcp) -> str:
        m = mcp.call_raw("tools/call", {"name": "tks_recall", "arguments": {"question": "What is the Quarry target date?"}})
        r = m.get("result") or {}
        text = "\n".join(c.get("text", "") for c in r.get("content", []))
        if "error" in m or r.get("isError"):
            text = "ERROR " + json.dumps(m.get("error")) + " " + text
        return text

    def run(self):
        # the long-lived reader of the test plan, and beside it a short-lived one per round (a fresh read-only open: the open
        # that uses `immutable=1` whenever no writer is live, which makes the D14 window show more often)
        mcp = None
        while not self.stop.is_set():
            try:
                loc = json.loads((self.ws / "workspace.json").read_text()).get("location", {}).get("path", "tks.db")
                ready = (self.ws / loc).exists()
            except (OSError, ValueError):
                ready = False
            if ready:
                try:
                    if mcp is None or mcp.p.poll() is not None:
                        mcp = Mcp(self.tks, self.ws, self.env, ("--read-only",))
                    self.answers.append((self.run_id, self.ask(mcp)))
                    fresh = Mcp(self.tks, self.ws, self.env, ("--read-only",))
                    self.answers.append((self.run_id, self.ask(fresh)))
                    fresh.close()
                except (OSError, ValueError, BrokenPipeError, subprocess.TimeoutExpired) as e:
                    self.answers.append((self.run_id, f"ERROR harness {e!r}"))
                    mcp = None
            self.stop.wait(0.2)
        if mcp is not None and mcp.p.poll() is None:
            mcp.close()

    def verdict(self) -> tuple:
        bad, newest, n_ok = [], None, 0
        for rid, text in self.answers:
            if text.startswith("ERROR"):
                if "WORKSPACE_LOCKED" in text or '"retryable": true' in text:
                    continue          # a retryable busy is allowed
                bad.append(f"{rid}: error {text[:160]!r}")
                continue
            n_ok += 1
            if len(current_values(text)) > 1:     # the answer slot's `[current]` rows (E-INV-8)
                bad.append(f"{rid}: two current values {sorted(current_values(text))}")
            seen = [d for d in QUARRY_DATES if d in text]
            if seen:
                top = max(seen)
                if newest and top < newest:
                    bad.append(f"{rid}: {top} after {newest} was seen")
                newest = max(newest or top, top)
        detail = f"{len(self.answers)} answers ({n_ok} without error) during the runs; newest target date seen {newest}"
        if n_ok < 20:
            bad.append("fewer than 20 answers")
        return ("fail", f"{detail}; {len(bad)} bad: {bad[:4]}") if bad else ("pass", detail)


PUT_KINDS = ["meeting", "mail", "ticket", "design", "note"]
PUT_NAMES = ["Odile Brack", "Fenn Garrow", "Ines Vadde", "Ravi Lund", "Juno Alba", "Pia Selm", "Ola Penn", "Wren Tamsin"]


class CatalogueReader(threading.Thread):
    """The #12 part of e2e_concurrent_puts_manifest (D12, TLA IncrementalIngest CatalogFromDb): an MCP server (`extra`: its
    options) answers `tks_documents` in a loop while the adds run; right after each answer the database's `documents` rows are read.
    The database only moves forward, so an item whose revision is above the one read after the answer is a revision the catalogue
    showed before it was committed."""

    def __init__(self, tks: str, ws: Path, env: dict, extra: tuple):
        super().__init__(daemon=True)
        self.tks, self.ws, self.env, self.extra = tks, ws, env, extra
        self.stop = threading.Event()
        self.reads = 0
        self.bad: list = []

    def run(self):
        import sqlite3
        loc = json.loads((self.ws / "workspace.json").read_text()).get("location", {}).get("path", "tks.db")
        mcp = Mcp(self.tks, self.ws, self.env, self.extra)
        try:
            while not self.stop.is_set():
                m = mcp.call_raw("tools/call", {"name": "tks_documents", "arguments": {"limit": 200}})
                items = ((m.get("result") or {}).get("structuredContent") or {}).get("items")
                db = sqlite3.connect(f"file:{self.ws / loc}?mode=ro", uri=True)
                try:
                    cur = dict(db.execute("SELECT doc_id, current_revision FROM documents"))
                finally:
                    db.close()
                if not isinstance(items, list):
                    text = json.dumps(m)[:160]
                    if "WORKSPACE_LOCKED" not in text and "retryable" not in text:
                        self.bad.append(f"no items: {text}")
                    continue
                self.reads += 1
                for it in items:
                    d, rev = it.get("doc_id"), it.get("revision") or 1
                    # a new document is listed from its manifest entry (D12 covers a document's next revision): no row yet is not
                    # a failure
                    if d in cur and rev > cur[d]:
                        self.bad.append(f"{d}: listed at revision {rev}, the database holds {cur[d]}")
        except (OSError, ValueError, BrokenPipeError) as e:
            self.bad.append(f"reader {self.extra}: {e!r}")
        finally:
            if mcp.p.poll() is None:
                mcp.close()


def c_concurrent_puts_manifest(ws: Path, tks: str, env: dict, tmp: Path, rounds: int = 6, width: int = 6,
                               min_reads: int = 200, max_rounds: int = 20) -> tuple:
    """e2e_concurrent_puts_manifest (D05, TLA IncrementalIngest PutLock; D12, CatalogFromDb): on a copy of the workspace after
    the last run, `rounds` rounds of `width` `tks agent add` processes started at once (new documents of every kind, and from round
    2 on revisions of documents of the round before): every add succeeds, and afterwards every document has its manifest entry and
    every entry agrees with the database (TEST-PLAN: two adds at once; more of them make the race show on every run of an unfixed
    build). Meanwhile two read-only `tks mcp` readers (a writable server would own the workspace) list the documents in a loop
    ([`CatalogueReader`]): no answer shows a revision the database does not hold (#12, MUST; more rounds until `min_reads` answers
    were checked)."""
    w = tmp / "puts-ws"
    if w.exists():
        shutil.rmtree(w)
    shutil.copytree(ws, w, symlinks=True)
    env = {**env, "E2E_WORKSPACE": str(w), "TKS_WORKSPACE": str(w)}   # the copy's own config expands to the copy
    src = tmp / "puts-src"
    src.mkdir(exist_ok=True)
    failed, adds = [], 0
    readers = [CatalogueReader(tks, w, env, ("--read-only",)) for _ in range(2)]
    for rd in readers:
        rd.start()
    r = -1
    while r + 1 < rounds or (sum(rd.reads for rd in readers) < min_reads and r + 1 < max_rounds):
        r += 1
        procs = []
        for i in range(width):
            kind = PUT_KINDS[(r + i) % len(PUT_KINDS)]
            who, other = PUT_NAMES[(r + i) % len(PUT_NAMES)], PUT_NAMES[(r + 3 * i + 1) % len(PUT_NAMES)]
            revise = r > 0 and i % 2 == 0
            key = f"e2e-puts/r{r - 1 if revise else r}-{i}"
            f = src / f"r{r}-{i}.md"
            f.write_text(f"# Hollin batch {r}-{i}\n\n{who} will send the Hollin {kind} notes to {other} by 2030-05-{10 + r:02d}.\n"
                         f"Revision {r}: the Hollin {i} queue moves to stage {r + 2}.\n")
            # one date per add of a round: `add` numbers a new document id per kind and date (`<prefix>-<date>-NN`), and two adds
            # of one kind and date at once race for the same number (D48, fixed: e2e_concurrent_adds_distinct_ids; not the manifest's)
            argv = [tks, "agent", "--workspace", str(w), "add", str(f), "--kind", kind, "--date", f"2030-{4 + i:02d}-{10 + r:02d}",
                    "--external-key", key, "--json"]
            procs.append((key, subprocess.Popen(argv, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                                                stdin=subprocess.DEVNULL)))
        for key, p in procs:
            out, err = p.communicate(timeout=600)
            adds += 1
            if p.returncode:
                failed.append(f"{key}: exit {p.returncode} {err.strip()[-160:]}")
    for rd in readers:
        rd.stop.set()
    for rd in readers:
        rd.join(timeout=120)
    n, bad = manifest_db_disagreements(w)
    shutil.rmtree(w, ignore_errors=True)
    reads = sum(rd.reads for rd in readers)
    ahead = [b for rd in readers for b in rd.bad]
    detail = f"{adds} adds in {r + 1} rounds of {width}; {n} documents; {reads} catalogue reads, {len(ahead)} ahead of the database"
    if failed or bad or ahead:
        return "fail", f"{detail}; failed adds {failed[:3]}; {len(bad)} disagreements: {bad[:4]}; ahead: {ahead[:4]}"
    return "pass", detail



ADD_KINDS = ("mail", "ticket", "meeting", "design", "note", "slack", "transcript")
ADD_PREFIX = {"meeting": "ms", "transcript": "tr", "mail": "em", "ticket": "tk", "design": "dd", "note": "nt", "slack": "sl"}


def c_concurrent_adds_distinct_ids(tks: str, env: dict, tmp: Path, trials: int = 7, width: int = 8) -> tuple:
    """e2e_concurrent_adds_distinct_ids (D48): a fresh `tks init` workspace; `trials` rounds of `width` `tks agent add` processes
    started at once, every one a new document (its own external key and text) of ONE kind and ONE date per round (each round
    another kind and date). `add` numbers a new document `<prefix>-<date>-NN`; MUST: every add exits 0, the ids the adds answer are
    distinct, and afterwards the database holds every document under the id its add answered, with its key (and nothing else)
    and every manifest entry agrees with the database. The ids of a round are then exactly NN 01..width. Counts and ids only."""
    d = tmp / "add-ids"
    if d.exists():
        shutil.rmtree(d)
    d.mkdir(parents=True)
    w = d / "ws"
    p = subprocess.run([tks, "init", str(w)], env=env, capture_output=True, text=True, timeout=300, stdin=subprocess.DEVNULL)
    if p.returncode != 0:
        return "fail", f"tks init: exit {p.returncode}: {p.stderr.strip()[-200:]}"
    env = {k: v for k, v in env.items() if k not in ("E2E_WORKSPACE", "TKS_WORKSPACE")}
    src = d / "src"
    src.mkdir()
    failed, dup, wrong, want = [], [], [], {}
    names = ("Ilsa Brenwick", "Tomas Orrery", "Kaveh Lindqvist", "Perrin Sallow", "Odile Marchetti", "Yusuf Tarrant")
    for t in range(trials):
        kind, date = ADD_KINDS[t % len(ADD_KINDS)], f"{2029 + t % 3}-{t % 12 + 1:02d}-{10 + t:02d}"
        procs = []
        for i in range(width):
            key = f"e2e-add-ids/t{t}-{i}"
            f = src / f"t{t}-{i}.md"
            f.write_text(f"# Veldt intake {t}-{i}\n\n{names[(t + i) % len(names)]} sends the Veldt {kind} notes {i} by {date}.\n")
            argv = [tks, "agent", "--workspace", str(w), "add", str(f), "--kind", kind, "--date", date, "--external-key", key,
                    "--json"]
            procs.append((key, subprocess.Popen(argv, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                                                stdin=subprocess.DEVNULL)))
        got = {}
        for key, pr in procs:
            out, err = pr.communicate(timeout=600)
            if pr.returncode:
                failed.append(f"{key}: exit {pr.returncode} {err.strip()[-160:]}")
                continue
            try:
                got[key] = json.loads(out)["doc_id"]
            except (ValueError, KeyError, TypeError):
                failed.append(f"{key}: no doc_id in {out.strip()[-120:]!r}")
        ids = sorted(got.values())
        if len(set(ids)) != len(ids):
            dup.append(f"round {t}: {ids}")
        base = f"{ADD_PREFIX[kind]}-{date.replace('-', '')}"
        if not failed and ids != [f"{base}-{n:02d}" for n in range(1, width + 1)]:
            wrong.append(f"round {t}: {ids}")
        want.update(got)
    db = ws_db(w)
    stored = {k: dd for dd, k in db.execute("SELECT doc_id, external_key FROM documents")}
    db.close()
    lost = [f"{k} (answered {v}, stored {stored.get(k)})" for k, v in want.items() if stored.get(k) != v]
    n, bad = manifest_db_disagreements(w)
    shutil.rmtree(d, ignore_errors=True)
    detail = (f"{trials} rounds of {width} adds of one kind and date; {len(want)} answered ids, {n} documents stored; "
              f"{len(failed)} failed adds, {len(dup)} rounds with a repeated id, {len(lost)} not stored as answered")
    if failed or dup or wrong or lost or bad or n != trials * width:
        return "fail", f"{detail}; failed {failed[:3]}; repeated {dup[:2]}; ids {wrong[:2]}; lost {lost[:3]}; manifest {bad[:3]}"
    return "pass", detail


def c_search_index_aba(ws: Path, tks: str, env: dict, tmp: Path, trials: int = 4, cycles: int = 8, secs: float = 0.6) -> tuple:
    """e2e_search_index_aba (D13, TLA CacheCoherence counters / post-check; #16): on a copy of the workspace after the last run, a
    writer changes a commitment's text and changes it back, again and again (a write and its undo, as a fix apply and its undo),
    while a `tks mcp` reader asks `tks_search` in a loop, so index builds run across the write and its undo. Each time the writer
    stops (`cycles` times per trial; the database is then as before), the long-lived reader answers `tks_search` exactly as before
    the first write, and at the end of each trial so does a new `tks mcp` process: the index of the middle state is never kept under
    the stamp of the state before it. MUST, in each of `trials` trials (a read-write and a read-only reader in turn)."""
    import sqlite3
    w = tmp / "aba-ws"
    if w.exists():
        shutil.rmtree(w)
    shutil.copytree(ws, w, symlinks=True)
    loc = json.loads((w / "workspace.json").read_text()).get("location", {}).get("path", "tks.db")
    dbp = w / loc
    db = sqlite3.connect(f"file:{dbp}?mode=ro", uri=True)
    row = db.execute("SELECT rec_id, text FROM commitments WHERE length(text) > 20 ORDER BY rec_id LIMIT 1").fetchone()
    db.close()
    if not row:
        shutil.rmtree(w, ignore_errors=True)
        return "fail", "no commitment row in the workspace"
    rid, text = row
    words = [t for t in re.findall(r"[A-Za-z]{5,}", text)][:2]
    queries = [" ".join(words) or text[:20], "zephyrine handover"]
    middle = f"Zephyrine handover: {text}"

    def answers(mcp: Mcp) -> list:
        return [mcp.tool("tks_search", {"text": q, "limit": 20}) for q in queries]

    first = Mcp(tks, w, env)
    base = answers(first)
    first.close()
    bad, searches, flips = [], 0, [0]

    def compare(who: str, got: list, t: int, c: int) -> None:
        for q, a, b in zip(queries, base, got):
            if a != b:
                bad.append(f"trial {t + 1} cycle {c + 1}: {who} answers {q!r} otherwise ({len(b)} vs {len(a)} characters; middle "
                           f"word found: {'zephyrine' in b.lower()})")

    for t in range(trials):
        reader = Mcp(tks, w, env, ("--read-only",) if t % 2 else ())
        for c in range(cycles):
            stop = threading.Event()

            def writer():
                con = sqlite3.connect(str(dbp), timeout=30)
                try:
                    while not stop.is_set():
                        con.execute("UPDATE commitments SET text=? WHERE rec_id=?", (middle, rid))
                        con.commit()
                        time.sleep(0.003)
                        con.execute("UPDATE commitments SET text=? WHERE rec_id=?", (text, rid))
                        con.commit()
                        flips[0] += 1
                        time.sleep(0.003)
                finally:
                    con.close()

            th = threading.Thread(target=writer, daemon=True)
            th.start()
            end = time.time() + secs
            while time.time() < end:
                reader.tool("tks_search", {"text": queries[searches % 2], "limit": 20})
                searches += 1
            stop.set()
            th.join(timeout=60)
            compare("the long-lived reader", answers(reader), t, c)
        reader.close()
        fresh = Mcp(tks, w, env)
        compare("a new process", answers(fresh), t, cycles - 1)
        fresh.close()
    shutil.rmtree(w, ignore_errors=True)
    detail = (f"{trials} trials of {cycles} write+undo phases ({searches} searches, {flips[0]} write+undo); commitment {rid}; "
              f"queries {queries}")
    return ("fail", f"{detail}; {len(bad)} differences: {bad[:4]}") if bad else ("pass", detail)


class L1:
    """`tks l1 serve` over a workspace, its clock pinned to `now` (a worker of the work queue)."""

    def __init__(self, tks: str, root: Path, now: str, env: dict):
        self.p = subprocess.Popen([tks, "l1", "serve", "--root", str(root), "--now", now, "--no-keys"], stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, env=env)

    def call(self, op: str, args: dict) -> dict:
        self.p.stdin.write(json.dumps({"op": op, "args": args}) + "\n")
        self.p.stdin.flush()
        line = self.p.stdout.readline()
        return json.loads(line) if line else {"error": {"code": "EOF"}}

    def close(self) -> None:
        try:
            self.p.stdin.close()
            self.p.wait(timeout=60)
        except (OSError, subprocess.TimeoutExpired):
            self.p.kill()


def ws_db(w: Path):
    import sqlite3
    loc = json.loads((w / "workspace.json").read_text()).get("location", {}).get("path", "tks.db")
    return sqlite3.connect(f"file:{w / loc}?mode=ro", uri=True)


def pass2_answers(w: Path) -> dict:
    """doc -> [(chunk, work_item_id, accepted answer text)] of the accepted pass-2 answers of the document's CURRENT revision (the
    newest work item of each chunk: an item id names the revision's text), chunks in order"""
    db = ws_db(w)
    newest: dict = {}
    for wid, doc, inputs, resp in db.execute(
            "SELECT w.work_item_id, w.doc_id, w.inputs, r.response FROM work_items w JOIN work_item_responses r "
            "ON r.work_item_id=w.work_item_id AND r.accepted=1 WHERE w.kind='extract_chunk' ORDER BY w.created_at, w.rowid"):
        i = json.loads(inputs)
        if i.get("stage") == "pass2" and i.get("chunk"):
            newest[(doc, i["chunk"])] = (wid, resp)
    db.close()
    out: dict = {}
    for (doc, chunk), (wid, resp) in sorted(newest.items()):
        out.setdefault(doc, []).append((chunk, wid, resp))
    return out


def redo_step(tks: str, w: Path, env: dict, doc: str, step: str) -> subprocess.CompletedProcess:
    return subprocess.run([tks, "passes", "redo", doc, "--step", step], env={**env, "TKS_WORKSPACE": str(w)}, cwd=w,
                          capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=600)


def later(now: str, seconds: int) -> str:
    t = datetime.strptime(now, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc).timestamp() + seconds
    return datetime.fromtimestamp(t, tz=timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def c_two_drains_one_answer(ws: Path, tks: str, env: dict, tmp: Path, now: str, docs_max: int = 8) -> tuple:
    """e2e_two_drains_one_answer (D08, TLA WorkQueue SubmitUnderLock; D34): on a copy of the workspace after the last run, the pass-2
    steps of several documents are reopened (`tks passes redo`, each chunk) and two workers drain them at once through `tks l1
    serve`: X on the run's clock, Y two hours later, so every lease X holds has lapsed in Y's view and Y takes it over while X answers
    (the lease of a slow worker lapsing between its check and its write, finding #10). Both submit the step's earlier accepted answer.
    MUST: every step of the documents is answered again; every work item ends with exactly one accepted response (no step accepted
    twice by the two workers, and the answer the redo moved out is no longer accepted)."""
    w = tmp / "drains-ws"
    if w.exists():
        shutil.rmtree(w)
    shutil.copytree(ws, w, symlinks=True)
    env = {**env, "E2E_WORKSPACE": str(w), "TKS_WORKSPACE": str(w)}
    answers = {d: v for d, v in pass2_answers(w).items() if v}
    docs = sorted(answers, key=lambda d: (-len(answers[d]), d))[:docs_max]
    if len(docs) < 2:
        shutil.rmtree(w, ignore_errors=True)
        return "fail", f"fewer than 2 documents with accepted pass-2 answers ({len(docs)})"
    by_item = {wid: resp for d in docs for _c, wid, resp in answers[d]}
    bad = []
    for d in docs:
        for c, _wid, _r in reversed(answers[d]):
            p = redo_step(tks, w, env, d, f"pass2:{c}")
            if p.returncode:
                bad.append(f"redo {d} pass2:{c}: exit {p.returncode} {(p.stdout + p.stderr).strip()[-160:]}")
    stats = {"X": [0, 0, 0], "Y": [0, 0, 0]}   # accepted, refused, other errors

    def racer(name: str, clock: str) -> None:
        c = L1(tks, w, clock, env)
        idle = 0
        try:
            for _ in range(400):
                r = c.call("tasks.next", {"worker": f"e2e-drain-{name}", "doc_ids": docs, "max_items": 1, "lease_seconds": 30})
                items = (r.get("ok") or {}).get("items") or []
                if not items:
                    idle += 1
                    if idle > 40:
                        return
                    threading.Event().wait(0.02)
                    continue
                idle = 0
                it = items[0]
                ans = by_item.get(it["work_item_id"])
                if ans is None:
                    c.call("tasks.release", {"work_item_id": it["work_item_id"], "lease_id": it["lease"]["lease_id"], "reason": "error"})
                    continue
                s = c.call("tasks.submit", {"work_item_id": it["work_item_id"], "lease_id": it["lease"]["lease_id"], "response": ans})
                if (s.get("ok") or {}).get("accepted") is True:
                    stats[name][0] += 1
                elif (s.get("error") or {}).get("code") in ("LEASE_EXPIRED", "WORK_ITEM_STATE", "LEASE_MISMATCH", "WORKSPACE_LOCKED"):
                    stats[name][1] += 1
                else:
                    stats[name][2] += 1
                    if stats[name][2] <= 2:
                        bad.append(f"{name}: unexpected answer {json.dumps(s)[:200]}")
        finally:
            c.close()

    ts = [threading.Thread(target=racer, args=("X", now)), threading.Thread(target=racer, args=("Y", later(now, 7200)))]
    for t in ts:
        t.start()
    for t in ts:
        t.join(timeout=1200)
    db = ws_db(w)
    q = ",".join("?" * len(docs))
    rows = db.execute(
        f"SELECT w.work_item_id, w.doc_id, w.inputs, SUM(r.accepted=1), SUM(r.accepted=1 AND r.worker_id LIKE 'e2e-drain-%') "
        f"FROM work_items w JOIN work_item_responses r ON r.work_item_id=w.work_item_id WHERE w.doc_id IN ({q}) "
        f"AND w.kind='extract_chunk' GROUP BY w.work_item_id", docs).fetchall()
    pending = db.execute(f"SELECT COUNT(*) FROM work_items WHERE doc_id IN ({q}) AND state NOT IN ('submitted')", docs).fetchone()[0]
    db.close()
    shutil.rmtree(w, ignore_errors=True)
    redone = [r for r in rows if r[0] in by_item]
    twice = [f"{r[1]} {json.loads(r[2]).get('chunk')}: {r[4]} accepted from the two workers" for r in redone if (r[4] or 0) > 1]
    stale = [f"{r[1]} {json.loads(r[2]).get('chunk')}: {r[3]} accepted responses" for r in redone if (r[3] or 0) != 1]
    unanswered = [f"{r[1]} {json.loads(r[2]).get('chunk')}" for r in redone if (r[4] or 0) == 0]
    detail = (f"{len(docs)} documents, {len(by_item)} steps reopened; X accepted/refused/other {stats['X']}, Y {stats['Y']}; "
              f"{len(twice)} steps accepted twice by the two workers, {len(stale)} items without exactly one accepted response, "
              f"{len(unanswered)} not answered again, {pending} items not submitted")
    if pending:
        bad.append(f"{pending} work items of the documents are not `submitted` after both workers stopped")
    if twice or stale or unanswered or bad:
        return "fail", f"{detail}; {(twice + stale + unanswered + bad)[:4]}"
    return "pass", detail


def c_redo_one_accepted_answer(ws: Path, tks: str, env: dict, tmp: Path, now: str) -> tuple:
    """e2e_redo_one_accepted_answer (D34, TLA WorkQueue Supersede / SingleAccepted): on a copy of the workspace after the last run, a
    pass-2 step whose answer has records and facts or unresolved mentions is reopened (`tks passes redo`) and answered again with its
    records only, then the document is reconciled (`tasks.reconcile`). MUST: the item has exactly one accepted response, the new one;
    the earlier response is not accepted and carries the issue `superseded` naming the redo file and the new response; nothing the
    earlier answer alone stated stays applied (its staged facts closed, its unresolved mentions gone)."""
    w = tmp / "redo-ws"
    if w.exists():
        shutil.rmtree(w)
    shutil.copytree(ws, w, symlinks=True)
    env = {**env, "E2E_WORKSPACE": str(w), "TKS_WORKSPACE": str(w)}
    pick = None
    for d, v in sorted(pass2_answers(w).items()):
        for c, wid, resp in v:
            a = json.loads(resp)
            if a.get("records") and (a.get("facts") or a.get("unresolved_mentions")):
                pick = (d, c, wid, a)
                break
        if pick:
            break
    if not pick:
        shutil.rmtree(w, ignore_errors=True)
        return "fail", "no accepted pass-2 answer with records and facts or unresolved mentions in the workspace"
    doc, chunk, wid, old = pick
    p = redo_step(tks, w, env, doc, f"pass2:{chunk}")
    if p.returncode:
        shutil.rmtree(w, ignore_errors=True)
        return "fail", f"redo exit {p.returncode}: {(p.stdout + p.stderr)[-200:]}"
    new = {**old, "facts": [], "unresolved_mentions": []}
    c = L1(tks, w, later(now, 3600), env)
    bad = []
    try:
        r = c.call("tasks.next", {"worker": "e2e-redo", "doc_id": doc, "max_items": 1})
        items = (r.get("ok") or {}).get("items") or []
        if not items or items[0]["work_item_id"] != wid:
            bad.append(f"the reopened step was not served as the same work item: {json.dumps(r)[:200]}")
        else:
            s = c.call("tasks.submit", {"work_item_id": wid, "lease_id": items[0]["lease"]["lease_id"], "response": new})
            if (s.get("ok") or {}).get("accepted") is not True:
                bad.append(f"the new answer was not accepted: {json.dumps(s)[:300]}")
        rc = c.call("tasks.reconcile", {"doc_ids": [doc]})
        if "error" in rc:
            bad.append(f"reconcile: {json.dumps(rc)[:200]}")
    finally:
        c.close()
    db = ws_db(w)
    rows = db.execute("SELECT response_id, worker_id, accepted, issues FROM work_item_responses WHERE work_item_id=? ORDER BY attempt",
                      (wid,)).fetchall()
    acc = [r for r in rows if r[2] == 1]
    if len(acc) != 1 or acc[0][1] != "e2e-redo":
        bad.append(f"{doc} pass2:{chunk}: {len(acc)} accepted responses ({[r[1] for r in acc]}), expected the new one alone")
    earlier = [r for r in rows if r[1] != "e2e-redo"]
    for r in earlier:
        iss = [i for i in json.loads(r[3] or "[]") if isinstance(i, dict) and i.get("code") == "superseded"]
        if r[2] != 0 or not iss or (acc and acc[0][0] not in iss[0].get("message", "")) or "redo/" not in iss[0].get("message", ""):
            bad.append(f"earlier response {r[0]}: accepted {r[2]}, superseded issue {iss[:1]}")
    # what the document's other current answers still state (they may repeat a mention or a fact of the old answer)
    others = [json.loads(x[0]) for x in db.execute(
        "SELECT r.response FROM work_item_responses r JOIN work_items w ON w.work_item_id=r.work_item_id "
        "WHERE w.doc_id=? AND r.accepted=1 AND r.work_item_id<>?", (doc, wid))]
    still_m = {m for a in others for m in (a.get("unresolved_mentions") or []) if isinstance(m, str)}
    still_q = {(f.get("subject"), f.get("predicate")) for a in others for f in (a.get("facts") or []) if isinstance(f, dict)}
    gone_m = {m for m in old.get("unresolved_mentions") or [] if isinstance(m, str)} - still_m
    gone_q = {(f.get("subject"), f.get("predicate")) for f in old.get("facts") or [] if isinstance(f, dict)} - still_q
    um = {x[0] for x in db.execute("SELECT surface FROM unresolved_mentions WHERE doc=?", (doc,))}
    sq = {(x[0], x[1]) for x in db.execute("SELECT subject_surface, predicate FROM staged_facts WHERE doc_id=? AND status='open'",
                                            (doc,))}
    db.close()
    if um & gone_m:
        bad.append(f"unresolved mentions only the superseded answer stated are still applied: {sorted(um & gone_m)[:3]}")
    if sq & gone_q:
        bad.append(f"open staged facts only the superseded answer stated: {len(sq & gone_q)}")
    shutil.rmtree(w, ignore_errors=True)
    detail = (f"{doc} pass2:{chunk} ({wid}): {len(rows)} responses, {len(acc)} accepted; the old answer's "
              f"{len(old.get('facts') or [])} facts, {len(old.get('unresolved_mentions') or [])} mentions dropped")
    return ("fail", f"{detail}; {bad[:4]}") if bad else ("pass", detail)


def no_transport_config(w: Path) -> Path:
    """A copy of the workspace's agent config without its [transport] table (mode 0600): the drain of `tks daily finish` in a
    workspace whose model steps are answered elsewhere"""
    out, skip = [], False
    for ln in (w / "tks-agent.toml").read_text().splitlines():
        if ln.strip().startswith("["):
            skip = ln.strip() == "[transport]"
        if not skip:
            out.append(ln)
    p = w / "tks-agent-no-transport.toml"
    p.write_text("\n".join(out) + "\n")
    os.chmod(p, 0o600)
    return p


def c_finish_postpass_with_unanswerable_steps(ws: Path, tks: str, env: dict, tmp: Path, now: str) -> tuple:
    """e2e_finish_postpass_with_unanswerable_steps (D55, D56; TLA WorkQueue RedoRequeues): on a copy of the workspace after the last
    run, the fix corrections an earlier run applied to document Y are undone; document X is redone (`tks agent redo`) and a drain
    without a transport releases its reopened steps (needs attention); Y is redone and answered again by the daily's drain. A daily run (begin, drain, finish) whose finish has no transport:
    its reconcile exits 3 only because of X. MUST: Y's work items are back in the queue after its redo (`requeued`); the finish runs
    the post-pass for Y (the fix rules apply corrections again, the anchors), leaves X out (`postpass.left_out`) and names it in its failure line; then
    `tks daily postpass` on the finished run answers with its schema, runs for Y, leaves X out, and its second call plans 0
    corrections. The fix corrections the finish applied are undone before the first catch-up; since D58 a person's undo sticks, so
    that call plans 0 of them too and reports them in `fixes.undone_kept`. (The earlier run's corrections on Y are undone first and
    their D58 marks dropped, as an undo before D58 left the sidecar, so the finish has corrections to apply.)"""
    w = tmp / "postpass-ws"
    if w.exists():
        shutil.rmtree(w)
    shutil.copytree(ws, w, symlinks=True)
    bad: list = []
    try:
        env = {**env, "E2E_WORKSPACE": str(w), "TKS_WORKSPACE": str(w), "E2E_STATE": str(w / "e2e-state")}
        docs = sorted(pass2_answers(w))
        # Y: a complete document of an earlier run whose finish applied fix corrections; those corrections are undone first, so
        # the post-pass of the new run has corrections to apply
        y, undos = None, []
        for st in sorted((w / "out" / "daily-runs").glob("*/state.json")):
            files = sorted(st.parent.glob("postpass/cfix-undo*.json"))
            done = [dd for dd in ((json.loads(st.read_text()).get("finish") or {}).get("complete") or []) if dd in docs]
            if files and done:
                y, undos = done[0], files
                break
        if y is None or len(docs) < 2:
            return "fail", f"{len(docs)} documents with pass-2 answers and no earlier run with fix corrections on one of them"
        x = next(d for d in docs if d != y)
        for f in sorted(undos, key=lambda f: f.stat().st_mtime, reverse=True):
            q = subprocess.run([tks, "--workspace", str(w), "commitments", "fix", "undo", str(f)], env=env, cwd=w,
                               capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=600)
            if q.returncode:
                return "fail", f"commitments fix undo {f.name} of {y}'s run: exit {q.returncode}: {(q.stdout + q.stderr)[-160:]}"
        # D58: a person's undo now sticks (the sidecar's `undone` marks); drop the marks, as an undo by a binary before D58 left the
        # sidecar, so the finish has corrections to apply
        sp = next((w / "out").glob("*/commitment_fixes.json"), None)
        if sp is not None:
            sc = json.loads(sp.read_text())
            if sc.pop("undone", None) is not None:
                sp.write_text(json.dumps(sc, indent=1))
        cfg, nocfg = w / "tks-agent.toml", no_transport_config(w)
        d = tmp / "postpass-run"
        if d.exists():
            shutil.rmtree(d)
        d.mkdir(parents=True)
        g = [tks, "daily", "--workspace", str(w), "--config", str(nocfg), "--backup-dest", str(d / "bk"),
             "--review-dir", str(d / "review"), "--keep", "2"]

        def agent(conf: Path, *args: str, at: int) -> subprocess.CompletedProcess:
            return subprocess.run([tks, "agent", "--config", str(conf), *args], env={**env, "TKS_FIXED_NOW": later(now, at)},
                                  cwd=w, capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=1800)

        def daily(cmd: list, at: int) -> tuple:
            return daily_run(g, cmd, {**env, "TKS_FIXED_NOW": later(now, at)}, timeout=1800)

        # X: redone, then a drain without a transport releases its reopened steps: they wait for a person
        p = agent(cfg, "--json", "redo", "--docs", x, "--stage", "pass2", at=3600)
        if p.returncode:
            return "fail", f"redo {x}: exit {p.returncode}: {(p.stdout + p.stderr)[-200:]}"
        p = agent(nocfg, "--json", "run", "--docs", x, at=3700)
        if p.returncode not in (0, 3):
            return "fail", f"run --docs {x} without a transport: exit {p.returncode}: {(p.stdout + p.stderr)[-200:]}"
        # Y: redone; its reopened steps must be back in the queue (D56), so the daily's drain answers them
        p = agent(cfg, "--json", "redo", "--docs", y, "--stage", "pass2", at=3800)
        if p.returncode:
            return "fail", f"redo {y}: exit {p.returncode}: {(p.stdout + p.stderr)[-200:]}"
        ry = R_json(p.stdout)
        if not (ry.get("requeued") or 0) > 0:
            bad.append(f"redo {y}: requeued {ry.get('requeued')!r}, expected its reopened steps' items back in the queue (D56)")
        c, out = daily(["begin"], 4000)
        if c != 0:
            return "fail", f"begin: exit {c}: {json.dumps(out)[:200]}"
        rid = out.get("run_id")
        p = agent(cfg, "drain", at=4100)
        for s in R.SOURCES:
            daily(["source", "--source", s, "--status", "skipped"], 4200)
        cf, fin = daily(["finish", "--no-recall-check"], 4300)
        post = fin.get("postpass") or {}
        fx = post.get("fixes")
        fails = " | ".join(str(f) for f in (fin.get("digest") or {}).get("failures") or [])
        if cf != 0:
            bad.append(f"finish: exit {cf}: {json.dumps(fin)[:200]}")
        if not isinstance(fx, dict) or "error" in fx or not (fx.get("corrections") or 0) > 0:
            bad.append(f"finish: the fix rules applied nothing to {y}: postpass.fixes {json.dumps(fx)[:160]} (reconcile "
                       f"{json.dumps(fin.get('ran'))})")
        if post.get("left_out") != [x]:
            bad.append(f"finish: postpass.left_out {post.get('left_out')!r}, expected [{x!r}]")
        # D57: X waits for a person and the digest's "Needs you" line names it, so no D55 failure line names it a second time
        needs = [ln for ln in (fin.get("digest") or {}).get("lines") or [] if ln.startswith("Needs you: ")]
        if "the drain cannot do" in fails:
            bad.append(f"finish: the D55 failure line repeats the Needs you line (D57): {fails[:200]}")
        if not needs or x not in needs[0] or "the post-pass ran for the other" not in needs[0]:
            bad.append(f"finish: the Needs you line does not name {x} with the post-pass note: {needs or fails[:200]}")
        fixed = fx.get("corrections", 0) if isinstance(fx, dict) else 0
        # the corrections the finish applied are undone, so the first catch-up has work to do
        undone = 0
        for f in (fx.get("undo_files") or [])[::-1] if isinstance(fx, dict) else []:
            q = subprocess.run([tks, "--workspace", str(w), "commitments", "fix", "undo", f], env=env, cwd=w, capture_output=True,
                               text=True, stdin=subprocess.DEVNULL, timeout=600)
            if q.returncode:
                bad.append(f"commitments fix undo {Path(f).name}: exit {q.returncode}: {(q.stdout + q.stderr)[-160:]}")
            undone += 1
        answers = []
        for i in (1, 2):
            c, pp = daily(["postpass", "--run", str(rid)], 4400 + i * 100)
            answers.append(pp)
            if c != 0:
                bad.append(f"postpass call {i}: exit {c}: {json.dumps(pp)[:200]}")
                continue
            sb = schema_issues("cli/daily_postpass.schema.json", pp)
            if sb:
                bad.append(f"postpass call {i}: not its schema: {sb[:2]}")
            if pp.get("docs") != 1 or pp.get("left_out") != [x]:
                bad.append(f"postpass call {i}: docs {pp.get('docs')!r}, left_out {pp.get('left_out')!r}; expected 1 and [{x!r}]")
        got = [((a.get("fixes") or {}).get("corrections") if isinstance(a.get("fixes"), dict) else None) for a in answers]
        # D58: the person's undo of the finish's corrections sticks, so neither call applies them again
        if len(got) == 2 and (got[0] != 0 or got[1] != 0):
            bad.append(f"postpass corrections {got}, expected [0, 0] (the finish applied {fixed}, {undone} undo file(s) undone; "
                       f"D58: an undone correction is not applied again)")
        kept = (answers[0].get("fixes") or {}).get("undone_kept") if answers and isinstance(answers[0].get("fixes"), dict) else None
        if undone and fixed and not (kept or 0) > 0:
            bad.append(f"postpass call 1 does not report the rows a person undid: fixes {json.dumps(answers[0].get('fixes'))[:160]}")
        detail = (f"X {x}, Y {y}: Y's redo requeued {ry.get('requeued')}; finish exit {cf}, fixes {fixed}, left out "
                  f"{post.get('left_out')}; postpass corrections {got}")
        return ("fail", f"{detail}; {bad[:4]}") if bad else ("pass", detail)
    finally:
        shutil.rmtree(w, ignore_errors=True)
        shutil.rmtree(tmp / "postpass-run", ignore_errors=True)


def c_undone_fix_stays_undone(ws: Path, tks: str, env: dict, tmp: Path, now: str) -> tuple:
    """e2e_undone_fix_stays_undone (D58; TLA UndoComposition StickyUndo, `m_sg3`): on a copy of the workspace after the last run, a
    person undoes the commitment fixes of the newest finished run that applied some (`commitments fix undo --run RUN`). MUST: the
    next `tks daily postpass --run RUN` plans and applies 0 corrections and leaves the rows as the undo left them (the `fix status`
    digest is unchanged), reports the rows it left out (`fixes.undone_kept`), and `commitments fix plan --json` counts them in
    `undone_kept`. Before D58 the post-pass applied the undone corrections again."""
    w = tmp / "undone-fix-ws"
    if w.exists():
        shutil.rmtree(w)
    shutil.copytree(ws, w, symlinks=True)
    d = tmp / "undone-fix-run"
    try:
        env = {**env, "E2E_WORKSPACE": str(w), "TKS_WORKSPACE": str(w), "E2E_STATE": str(w / "e2e-state")}
        run = None
        for st in sorted((w / "out" / "daily-runs").glob("*/state.json"), reverse=True):
            done = (json.loads(st.read_text()).get("finish") or {}).get("complete") or []
            if sorted(st.parent.glob("postpass/cfix-undo*.json")) and done:
                run = st.parent
                break
        if run is None:
            return "fail", "no finished run applied fix corrections"

        def tks_ws(*args: str) -> subprocess.CompletedProcess:
            return subprocess.run([tks, "--workspace", str(w), "commitments", "fix", *args], env=env, cwd=w,
                                  capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=600)

        def digest() -> object:
            q = tks_ws("status")
            return R_json(q.stdout).get("digest") if q.returncode == 0 else f"exit {q.returncode}"

        q = tks_ws("undo", "--run", str(run))
        if q.returncode:
            return "fail", f"fix undo --run {run.name}: exit {q.returncode}: {(q.stdout + q.stderr)[-200:]}"
        restored = sum((x.get("result") or {}).get("restored") or 0 for x in R_json(q.stdout).get("undone") or [])
        if restored == 0:
            return "fail", f"fix undo --run {run.name} restored no row: {q.stdout[-200:]}"
        undone = digest()
        if d.exists():
            shutil.rmtree(d)
        d.mkdir(parents=True)
        g = [tks, "daily", "--workspace", str(w), "--config", str(no_transport_config(w)), "--backup-dest", str(d / "bk"),
             "--review-dir", str(d / "review"), "--keep", "2"]
        c, pp = daily_run(g, ["postpass", "--run", run.name], {**env, "TKS_FIXED_NOW": later(now, 5400)}, timeout=1800)
        bad: list = []
        fx = pp.get("fixes")
        if c != 0:
            bad.append(f"postpass: exit {c}: {json.dumps(pp)[:200]}")
        elif not isinstance(fx, dict) or "error" in fx or fx.get("corrections") != 0:
            bad.append(f"postpass re-applied what the person undid: fixes {json.dumps(fx)[:200]}")
        elif not (fx.get("undone_kept") or 0) > 0:
            bad.append(f"postpass does not report the rows it left out: fixes {json.dumps(fx)[:200]}")
        if digest() != undone:
            bad.append("the rows changed after the undo (the post-pass wrote them again)")
        p = tks_ws("plan", "--json")
        pj = R_json(p.stdout)
        if p.returncode or not (pj.get("undone_kept") or 0) > 0 or pj.get("corrections") != 0:
            bad.append(f"fix plan --json: exit {p.returncode}: {p.stdout[-200:]}")
        detail = (f"run {run.name}: undo restored {restored} row(s); postpass exit {c}, fixes {json.dumps(fx)[:120]}; "
                  f"fix plan undone_kept {pj.get('undone_kept')}")
        return ("fail", f"{detail}; {bad[:3]}") if bad else ("pass", detail)
    finally:
        shutil.rmtree(w, ignore_errors=True)
        shutil.rmtree(d, ignore_errors=True)


def R_json(text: str) -> dict:
    """the JSON object a command printed (the whole output, else its last line that parses), or {}"""
    try:
        return json.loads(text)
    except ValueError:
        for ln in reversed(text.splitlines()):
            try:
                return json.loads(ln)
            except ValueError:
                continue
    return {}


def schema_issues(name: str, inst) -> list:
    """the issues of `inst` against spec/schemas/<name> (the stdlib validator of spec/validate_files.py)"""
    spec_dir = HERE.parent.parent / "spec"
    sys.path.insert(0, str(spec_dir))
    sys.path.insert(0, str(spec_dir / "tools"))
    import validate_files as vf  # noqa: E402 - the spec's own loader
    reg = vf.RelRegistry(vf.SCHEMAS)
    return [f"{p}: {m}" for p, m in vf.validate(inst, reg.load(name), reg, name)]


def c_registry_torn_tail(ws: Path, tks: str, env: dict, tmp: Path, now: str) -> tuple:
    """e2e_registry_torn_tail (D04, TLA Registry RepairTornTail / CommittedLinesKept): on a copy of the workspace after the last run,
    the registry log is cut in the middle of its last line (a crash during an append leaves a line without its newline), then a
    writing command (`facts.dismiss` through `tks l1 serve`) appends. MUST: every line before the cut survives byte for byte, every
    line of the log parses as a JSON object, the log ends in a newline, the dismissal is its own line, one side file
    `registry_log.jsonl.torn-<UTC>` holds exactly the cut fragment, and the command's stderr names that side file."""
    w = tmp / "torn-ws"
    if w.exists():
        shutil.rmtree(w)
    shutil.copytree(ws, w, symlinks=True)
    try:
        log = w / "corpus" / "registry_log.jsonl"
        if not log.exists():
            return "fail", "the workspace has no corpus/registry_log.jsonl after the last run"
        raw = log.read_bytes()
        lines = raw.splitlines(keepends=True)
        if len(lines) < 2:
            return "fail", f"the registry log has {len(lines)} lines, need 2 or more"
        committed = b"".join(lines[:-1])
        frag = lines[-1].rstrip(b"\n")[: max(1, len(lines[-1]) // 2)]
        log.write_bytes(committed + frag)
        db = ws_db(w)
        row = db.execute("SELECT claim_key FROM facts WHERE claim_key IS NOT NULL AND claim_key<>'' ORDER BY claim_key LIMIT 1").fetchone()
        db.close()
        if not row:
            return "fail", "no fact with a claim key in the workspace"
        claim = row[0]
        err_path = tmp / "torn-l1.stderr"
        with open(err_path, "w") as ef:
            p = subprocess.Popen([tks, "l1", "serve", "--root", str(w), "--now", later(now, 7200), "--no-keys"],
                                 stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=ef, text=True,
                                 env={**env, "E2E_WORKSPACE": str(w), "TKS_WORKSPACE": str(w)})
            try:
                p.stdin.write(json.dumps({"op": "facts.dismiss", "args": {"claim_key": claim, "reason": "e2e torn tail"}}) + "\n")
                p.stdin.flush()
                out = p.stdout.readline()
                p.stdin.close()
                p.wait(timeout=120)
            except (OSError, subprocess.TimeoutExpired):
                p.kill()
                out = ""
        err = err_path.read_text(errors="replace")
        bad = []
        r = json.loads(out) if out.strip() else {"error": {"code": "EOF"}}
        if "error" in r:
            bad.append(f"facts.dismiss: {json.dumps(r)[:200]}")
        now_raw = log.read_bytes()
        if not now_raw.startswith(committed):
            bad.append("a committed line before the cut changed or was lost")
        if not now_raw.endswith(b"\n"):
            bad.append("the log does not end in a newline")
        unread = []
        evs = []
        for i, ln in enumerate(now_raw.splitlines(), 1):
            try:
                v = json.loads(ln)
                if not isinstance(v, dict):
                    raise ValueError("not an object")
                evs.append(v)
            except ValueError:
                unread.append(i)
        if unread:
            bad.append(f"{len(unread)} line(s) of the log do not parse: {unread[:5]} (the fragment is still in the log, alone or joined to the next line)")
        if len(now_raw.splitlines()) <= len(lines) - 1:
            bad.append("no new line after the committed ones")
        if not any(e.get("status") == "junk" and e.get("claim_key") == claim for e in evs):
            bad.append(f"the dismissal of {claim} is not a readable line of the log")
        sides = sorted(log.parent.glob("registry_log.jsonl.torn-*"))
        if len(sides) != 1:
            bad.append(f"{len(sides)} side files registry_log.jsonl.torn-*, expected 1")
        elif sides[0].read_bytes() != frag:
            bad.append(f"the side file {sides[0].name} holds {sides[0].read_bytes()[:60]!r}, not the fragment {frag[:60]!r}")
        elif sides[0].name not in err:
            bad.append(f"stderr does not name the side file {sides[0].name}: {err[-300:]!r}")
        detail = (f"{len(lines) - 1} committed lines kept, fragment {len(frag)} B moved to "
                  f"{sides[0].name if sides else '-'}; {len(evs)} readable lines")
        return ("fail", f"{detail}; {bad[:4]}") if bad else ("pass", detail)
    finally:
        shutil.rmtree(w, ignore_errors=True)


# ------------------------------------------------------------------ the daily run lock (WP12: D09, D10, D11)
LOCK_BARRIER = ("import os, sys, time\nt = float(sys.argv[1])\nwhile time.time() < t:\n    pass\n"
                "os.execv(sys.argv[2], sys.argv[2:])\n")


def lock_ws(tks: str, env: dict, tmp: Path, name: str) -> tuple:
    """A fresh workspace with the fixtures' configuration for a run-lock check: -> (workspace, env, the `tks daily` prefix). Every
    file it writes stays under tmp/name."""
    d = tmp / name
    if d.exists():
        shutil.rmtree(d)
    d.mkdir(parents=True)
    w = d / "ws"
    e = {k: v for k, v in env.items() if k != "TKS_FIXED_NOW"}
    e.update({"TKS_WORKSPACE": str(w), "E2E_WORKSPACE": str(w), "E2E_FIXTURES": str(FX), "E2E_STATE": str(w / "e2e-state")})
    p = subprocess.run([tks, "agent", "init", str(w), "--seed", str(FX / "config" / "seed.json")], env=e, capture_output=True,
                       text=True, stdin=subprocess.DEVNULL, timeout=300)
    if p.returncode != 0:
        raise RuntimeError(f"tks agent init: exit {p.returncode}: {p.stderr.strip()[-200:]}")
    R.setup_config(w)
    g = [tks, "daily", "--workspace", str(w), "--backup-dest", str(d / "bk"), "--review-dir", str(d / "review"), "--keep", "2"]
    return w, e, g


def daily_run(g: list, cmd: list, env: dict, timeout: int = 600) -> tuple:
    """-> (exit code, the printed JSON object or {})"""
    p = subprocess.run(g + cmd, env=env, capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=timeout)
    try:
        return p.returncode, json.loads(p.stdout)
    except ValueError:
        return p.returncode, {"stdout": p.stdout[-300:], "stderr": p.stderr[-300:]}


def lock_of(w: Path) -> dict:
    try:
        return json.loads((w / "out" / ".daily.lock").read_text())
    except (OSError, ValueError):
        return {}


def age_lock(w: Path, hours: float) -> None:
    t = datetime.now(timezone.utc).timestamp() - hours * 3600
    os.utime(w / "out" / ".daily.lock", (t, t))


def lock_age_h(w: Path) -> float:
    try:
        return (datetime.now(timezone.utc).timestamp() - (w / "out" / ".daily.lock").stat().st_mtime) / 3600
    except OSError:
        return -1.0


def open_runs(w: Path, root: Path | None = None) -> dict:
    """run id -> resumed, of every run whose state.json says open (under the run root, by default the workspace's)"""
    out = {}
    for st in sorted((root or w / "out" / "daily-runs").glob("*/state.json")):
        try:
            s = json.loads(st.read_text())
        except (OSError, ValueError):
            continue
        if s.get("status") == "open":
            out[s.get("run_id")] = s.get("resumed", 0)
    return out


def race(argvs: list, env: dict, delay: float = 1.0) -> list:
    """Start every argv at one instant (a start barrier, then exec); -> their exit codes, in order"""
    at = str(datetime.now(timezone.utc).timestamp() + delay)
    ps = [subprocess.Popen([sys.executable, "-c", LOCK_BARRIER, at, *a], env=env, stdout=subprocess.DEVNULL,
                           stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL) for a in argvs]
    return [p.wait(timeout=600) for p in ps]


def c_lock_stale_takeover_single_holder(tks: str, env: dict, tmp: Path) -> tuple:
    """e2e_lock_stale_takeover_single_holder (D09 #1, #5; TLA DailyRun AtomicTakeover / SingleSession): a begun run whose session
    died (its lock 4 h old, older than `--lock-max-age-hours 3`); 2, 3 or 4 `tks daily begin`s start at one instant. MUST, in every
    one of 45 trials: exactly one exits 0 and the others exit 3 (locked); the lock names the run and the run is resumed exactly once
    per trial; it is the only open run. Every other trial the dead session's lock record is large (a slow read before the remove)."""
    w, e, g = lock_ws(tks, env, tmp, "lock-takeover")
    try:
        c, out = daily_run(g, ["begin"], e)
        if c != 0:
            return "fail", f"the first begin: exit {c}: {json.dumps(out)[:200]}"
        rid = out.get("run_id")
        bad = []
        trials = 45
        for t in range(trials):
            n = 2 + t % 3
            before = open_runs(w).get(rid, 0)
            rec = {"run_id": rid, "pid": 999999999, "host": "tamsin-01", "at": "2030-03-22T20:30:00Z"}
            if t % 2:
                rec["note"] = "x" * 4_000_000
            (w / "out" / ".daily.lock").write_text(json.dumps(rec))
            age_lock(w, 4)
            codes = race([g + ["begin", "--lock-max-age-hours", "3"]] * n, e)
            runs_now = open_runs(w)
            if sorted(codes) != [0] + [3] * (n - 1):
                bad.append(f"trial {t} (n={n}): exit codes {codes}")
            elif lock_of(w).get("run_id") != rid or runs_now != {rid: before + 1}:
                bad.append(f"trial {t} (n={n}): lock names {lock_of(w).get('run_id')}, open runs {runs_now} (resumed was {before})")
        detail = f"{trials - len(bad)} of {trials} trials had a single holder"
        return ("fail", f"{detail}; {bad[:4]}") if bad else ("pass", detail)
    finally:
        shutil.rmtree(tmp / "lock-takeover", ignore_errors=True)


def c_begin_same_second_releases_lock(tks: str, env: dict, tmp: Path) -> tuple:
    """e2e_begin_same_second_releases_lock (D10 #3, D42; TLA DailyRun ReleaseOnPrepFail / NoOrphanLock): under a pinned clock a run
    is begun and finished; the run id the next begin of that second takes (`<stamp>-2`, D42) is then already a name in the run root
    (a dangling link: another begin of the same second took the name between this begin's choice and its mkdir). MUST: that begin
    fails (exit 2) and leaves no run lock; a third begin is not `locked`; once the name is free a begin starts `<stamp>-2`."""
    w, e, g = lock_ws(tks, env, tmp, "lock-same-second")
    try:
        e = {**e, "TKS_FIXED_NOW": "2030-03-22T23:30:00Z"}
        c, out = daily_run(g, ["begin"], e)
        if c != 0:
            return "fail", f"the first begin: exit {c}: {json.dumps(out)[:200]}"
        rid = out.get("run_id")
        for src in R.SOURCES:
            daily_run(g, ["source", "--source", src, "--status", "skipped", "--reason", "e2e same second"], e)
        c, out = daily_run(g, ["finish", "--no-recall-check"], e)
        st = json.loads((w / "out" / "daily-runs" / rid / "state.json").read_text())
        if st.get("status") != "finished":
            return "fail", f"finish: exit {c}, run {rid} is {st.get('status')}: {json.dumps(out)[:200]}"
        taken = w / "out" / "daily-runs" / f"{rid}-2"
        os.symlink(w / "gone-2030", taken)
        bad = []
        c2, out2 = daily_run(g, ["begin"], e)
        if c2 == 0:
            bad.append(f"the begin onto a taken name succeeded: {json.dumps(out2)[:160]}")
        if (w / "out" / ".daily.lock").exists():
            bad.append(f"the failed begin (exit {c2}: {json.dumps(out2)[:160]}) left a lock naming {lock_of(w).get('run_id')}")
        c3, out3 = daily_run(g, ["begin"], e)
        if c3 == 3:
            bad.append(f"a third begin is locked: {json.dumps(out3)[:160]}")
        if c3 == 0:
            bad.append(f"a third begin onto the taken name succeeded: {json.dumps(out3)[:160]}")
        taken.unlink()
        if not (w / "out" / ".daily.lock").exists():
            c4, out4 = daily_run(g, ["begin"], e)
            if c4 != 0 or out4.get("run_id") != f"{rid}-2":
                bad.append(f"the begin once the name is free: exit {c4}: {json.dumps(out4)[:160]}")
        detail = f"run {rid} finished; begin onto the taken name {rid}-2: exit {c2}; third begin: exit {c3}"
        return ("fail", f"{detail}; {bad[:4]}") if bad else ("pass", detail)
    finally:
        shutil.rmtree(tmp / "lock-same-second", ignore_errors=True)


def c_resume_or_new_after_lock(tks: str, env: dict, tmp: Path) -> tuple:
    """e2e_resume_or_new_after_lock (D09 #2; TLA DailyRun ChooseUnderLock / OneOpenRun): session A begins a new run; while A's begin
    prepares (its run directory exists, its state not yet), session B begins; as soon as A's run is open, A aborts it (`abort --run`:
    the lock goes, the run stays open, as when a person stops a session). The run root (outside the workspace) holds 1,500 earlier
    finished runs, so B's scan of the runs outlasts A's preparation. MUST, in each of 3 trials: one open run only (B is `locked`, or resumes A's run;
    never a second new run)."""
    w, e, g = lock_ws(tks, env, tmp, "lock-choose")
    try:
        # the run root outside the workspace (`--run-root`), so A's backup does not copy the earlier runs and only the scans grow
        root = tmp / "lock-choose" / "runs"
        g = [*g, "--run-root", str(root)]
        root.mkdir(parents=True, exist_ok=True)
        pad = {f"item-{i}": {"source": "mail", "key": f"mail:{i}", "outcome": "skipped", "note": "y" * 40} for i in range(120)}
        for i in range(1500):
            rid = f"20290101T{i // 3600:02d}{i // 60 % 60:02d}{i % 60:02d}Z"
            (root / rid).mkdir()
            (root / rid / "state.json").write_text(json.dumps({"run_id": rid, "status": "finished", "items": pad}))
        bad = []
        notes = []
        for t in range(3):
            for r in list(open_runs(w, root)):
                st = root / r / "state.json"
                s = json.loads(st.read_text())
                s["status"] = "finished"
                st.write_text(json.dumps(s))
            (w / "out" / ".daily.lock").unlink(missing_ok=True)
            known = {p.name for p in root.iterdir()}
            a = subprocess.Popen(g + ["begin"], env=e, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True,
                                 stdin=subprocess.DEVNULL)
            new = None
            deadline = datetime.now(timezone.utc).timestamp() + 300
            while new is None and a.poll() is None and datetime.now(timezone.utc).timestamp() < deadline:
                fresh = [p for p in root.iterdir() if p.name not in known]
                new = fresh[0] if fresh else None
            if new is None or (new / "state.json").exists():
                a.wait(timeout=600)
                notes.append(f"trial {t}: A's run dir not seen while it prepared")
                continue
            b = subprocess.Popen(g + ["begin"], env=e, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True,
                                 stdin=subprocess.DEVNULL)
            a_out, _ = a.communicate(timeout=600)
            ca, oa = daily_run(g, ["--run", new.name, "abort", "--reason", "e2e stop"], e)
            b_out, _ = b.communicate(timeout=600)
            runs_now = open_runs(w, root)
            notes.append(f"trial {t}: A {a.returncode} ({new.name}), abort {ca}, B {b.returncode}, open {sorted(runs_now)}")
            if len(runs_now) != 1:
                bad.append(f"trial {t}: {len(runs_now)} open runs {sorted(runs_now)} (A {a.returncode}, B {b.returncode})")
        detail = "; ".join(notes)
        if len(notes) and all("not seen" in n for n in notes):
            return "fail", f"harness: no trial ran ({detail})"
        return ("fail", f"{bad[:3]} | {detail}") if bad else ("pass", detail)
    finally:
        shutil.rmtree(tmp / "lock-choose", ignore_errors=True)


def c_long_extraction_keeps_lock(tks: str, env: dict, tmp: Path) -> tuple:
    """e2e_long_extraction_keeps_lock (D11 #4; TLA DailyRun StaleOnlyIfDead, `assume_longphase`): a begun run with a manual document
    to extract; its lock last touched by a daily step 4 h ago. (a) `tks agent drain --daily-run <run>` with a model that takes 4 s a
    call runs; after its first round a second session's `begin` must be `locked` (exit 3) and the lock still names the run. (b) The
    lock aged again, `tks agent next --as <the run's extractor>`; then a second `begin` is `locked` too. MUST both."""
    w, e, g = lock_ws(tks, env, tmp, "lock-extract")
    try:
        c, out = daily_run(g, ["begin"], e)
        if c != 0:
            return "fail", f"begin: exit {c}: {json.dumps(out)[:200]}"
        rid, ext = out.get("run_id"), out.get("answerers", {}).get("extractor")
        cfg = w / "tks-agent.toml"
        slow = w.parent / "tks-agent-slow.toml"
        text = cfg.read_text()
        text = re.sub(r'(?m)^argv = .*$', 'argv = ["sh", "-c", "sleep 4; exit 1"]', text, count=1)
        slow.write_text(text)
        os.chmod(slow, 0o600)
        p = subprocess.run([tks, "agent", "--config", str(cfg), "add", str(FX / "corpus" / "manual" / "offsite-notes.md"), "--date",
                            "2030-03-18"], env=e, capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=600)
        if p.returncode != 0:
            return "fail", f"tks agent add: exit {p.returncode}: {p.stderr.strip()[-200:]}"
        bad = []
        age_lock(w, 4)
        d = subprocess.Popen([tks, "agent", "--config", str(slow), "drain", "--daily-run", rid, "--max-wall", "20"], env=e,
                             stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True, stdin=subprocess.DEVNULL)
        deadline = datetime.now(timezone.utc).timestamp() + 15
        while d.poll() is None and lock_age_h(w) > 1 and datetime.now(timezone.utc).timestamp() < deadline:
            pass
        alive = d.poll() is None
        c2, out2 = daily_run(g, ["begin"], e)
        _, derr = d.communicate(timeout=600)
        if c2 != 3 or lock_of(w).get("run_id") != rid:
            bad.append(f"(a) drain {'alive' if alive else f'ended {d.returncode}'}: the second begin exits {c2} "
                       f"({json.dumps(out2)[:120]}), lock names {lock_of(w).get('run_id')}; drain stderr {derr.strip()[-120:]!r}")
        c, _ = daily_run(g, ["pending"], e)
        age_lock(w, 4)
        p = subprocess.run([tks, "agent", "--config", str(cfg), "next", "--as", ext, "--role", "extract"], env=e, capture_output=True,
                           text=True, stdin=subprocess.DEVNULL, timeout=600)
        c3, out3 = daily_run(g, ["begin"], e)
        if c3 != 3 or lock_of(w).get("run_id") != rid:
            bad.append(f"(b) next --as {ext}: exit {p.returncode}; the second begin exits {c3} ({json.dumps(out3)[:120]})")
        detail = f"run {rid}: (a) drain then begin exit {c2}; (b) next then begin exit {c3}"
        return ("fail", f"{detail}; {bad[:2]}") if bad else ("pass", detail)
    finally:
        shutil.rmtree(tmp / "lock-extract", ignore_errors=True)


RUN_LOCK_CHECKS = (
    ("e2e_lock_stale_takeover_single_holder", c_lock_stale_takeover_single_holder,
     "a stale run lock is taken over by exactly one begin (D09)"),
    ("e2e_begin_same_second_releases_lock", c_begin_same_second_releases_lock,
     "a begin whose run directory name is taken releases the lock (D10)"),
    ("e2e_resume_or_new_after_lock", c_resume_or_new_after_lock,
     "resume or new is chosen under the lock: one open run (D09)"),
    ("e2e_long_extraction_keeps_lock", c_long_extraction_keeps_lock,
     "the extraction commands keep the run lock fresh (D11)"),
)


def run_lock_checks(tks: str, env: dict, tmp: Path, run: str) -> list:
    out = []
    for cid, fn, note in RUN_LOCK_CHECKS:
        try:
            v, det = fn(tks, env, tmp)
        except Exception as e:  # noqa: BLE001 - a broken check is a failure of the harness
            v, det = "fail", f"harness error {e!r}"
        out.append({"run": run, "id": cid, "level": "MUST", "verdict": v, "detail": det, "note": note})
    return out


def check(a: dict, ctx: dict) -> tuple:
    """-> (verdict pass|fail|manual, detail)"""
    if a["id"] in CUSTOM:
        return CUSTOM[a["id"]](a, ctx)
    phrases = a["expect"] + a["never"]
    if any(prose(p) for p in a["expect"]) or "<" in json.dumps(a["ask"]):
        return "manual", "prose or placeholder"
    if a["id"] in STATEFUL:
        return "manual", "needs the scripted review answer"
    tool = a["tool"]
    if tool == "tks_review_next":
        # a review phrase `<name> (` names a QUESTION: match it against each question's head (`- c0: TQ (unknown type, ...`), not
        # the choice labels (`Alias of Pellworth (0.69)` on another question once Pellworth is an entity) or the JSON part
        raw = ctx["mcp"].tool(tool, a["ask"])
        text = "\n".join(m.group(1) + " (" for m in re.finditer(r"(?m)^- c\d+: (.*?) \(", raw))
        res = phrase_check(a, text, ctx)
        return res if res[0] == "pass" else ("fail", f"{res[1]} | questions: {text[:300]!r}")
    if tool.startswith("tks_"):
        text = ctx["mcp"].tool(tool, a["ask"])
    elif tool == "store":
        if "grep_workspace" in a["ask"]:
            hits = grep_tree(ctx["ws"], a["ask"]["grep_workspace"])
        elif "grep_run_dir" in a["ask"]:
            # the runs' directories, and every candidate listing printed so far (what the agent is shown, E-INV-9 / D02)
            hits = grep_tree(ctx["ws"] / "out", a["ask"]["grep_run_dir"])
            hits += [str(p.relative_to(ctx["out"])) for p in sorted(ctx["out"].glob("*/*-candidates-*.out"))
                     if a["ask"]["grep_run_dir"].encode() in p.read_bytes()]
        else:
            return "manual", "store check without a grep"
        return ("fail", f"found in {hits[:5]}") if hits else ("pass", "")
    elif tool == "take":
        rows, files, items = [], [], []
        for f in sorted((ctx["out"] / ctx["run"]).glob("*-take-*.out")):
            try:
                doc = json.loads(f.read_text() or "{}")
            except ValueError:
                continue
            for r in doc.get("results", doc.get("taken", doc.get("items", []))) if isinstance(doc, dict) else []:
                rows.append(json.dumps(r, ensure_ascii=False))
                if isinstance(r, dict):
                    items.append(r)
            files.append(f.read_text())
        keys = doc_ids_by_key(ctx["ws"]).keys() | {k for r in rows for k in re.findall(r'"key": "([^"]+)"', r)}
        for p in a["expect"]:
            key, _, outcome = p.partition(" ")
            if key not in keys:      # not `<key> <outcome>`: a phrase of a take answer (a reason)
                if not any(p.lower() in r.lower() for r in rows + files):
                    return "fail", f"no take answer with {p!r}"
            # the key and the outcome in ONE result row (a whole take answer holds every row's key and outcome)
            elif not any(r.get("key") == key and str(r.get("outcome", "")).lower() == outcome.lower() for r in items):
                return "fail", f"no take row with {p!r}: {[(r.get('key'), r.get('outcome')) for r in items][:12]}"
        return "pass", ""
    elif tool == "digest":
        parts = [f.read_text() for f in sorted((ctx["out"] / ctx["run"]).glob("*-finish.out"))]
        for d in (ctx["ws"] / "out").rglob("digest*"):
            if d.is_file() and ctx["run_now_day"] in str(d):
                parts.append(d.read_text(errors="replace"))
        text = "\n".join(parts)
    elif tool == "model":
        if a["ask"].get("misses"):
            m = ctx["state"] / "misses.jsonl"
            n = len(m.read_text().splitlines()) if m.exists() else 0
            return ("pass", "") if n == 0 else ("fail", f"{n} misses")
        return "manual", "model call check"
    else:
        return "manual", f"tool {tool}"
    return phrase_check(a, text, ctx)


def phrase_check(a: dict, text: str, ctx: dict) -> tuple:
    low = text.lower()
    keys = doc_ids_by_key(ctx["ws"])

    def found(p: str) -> bool:
        if p.lower() in low:
            return True
        if p in keys:          # an item key: the documents made from it
            return any(d.lower() in low for d in keys[p])
        m = BAND.fullmatch(p)  # `<what> (<who>): <band> [or <band>] (<date>)`: one row of that band and due date names it
        if m:
            what, who, date = m.group(1).lower(), (m.group(2) or "").lower(), (m.group(4) or "").lower()
            bands = m.group(3).lower().split(" or ")
            return any(what in ln and who in ln and date in ln and any(f"[{b}]" in ln for b in bands) for ln in low.splitlines())
        return False

    missing = [p for p in a["expect"] if not found(p)]
    # a never phrase is read like an expect phrase: an item key names its documents, a band phrase one row of that band
    present = [p for p in a["never"] if found(p)]
    if missing or present:
        return "fail", f"missing {missing} present {present}: {text[:300]!r}"
    return "pass", ""


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--tks", required=True)
    ap.add_argument("--workspace")
    ap.add_argument("--runs", default="R01-R15")
    ap.add_argument("--json")
    ap.add_argument("--only-run-lock", action="store_true", help="run only the run-lock checks (WP12) on fresh workspaces")
    ap.add_argument("--only-mcp-lines", action="store_true", help="run only e2e_mcp_answers_every_request_line (WP16)")
    ap.add_argument("--only-config-dir", action="store_true", help="run only e2e_config_dir_with_corpus_subdir (WP17)")
    ap.add_argument("--only-add-ids", action="store_true", help="run only e2e_concurrent_adds_distinct_ids (WP20)")
    a = ap.parse_args()
    tmp = Path(tempfile.mkdtemp(prefix="tks-e2e-"))
    if a.only_mcp_lines:
        print(f"e2e temp dir {tmp}")
        v, det = c_mcp_answers_every_request_line(a.tks, dict(os.environ), tmp)
        print(f"MUST {v.upper()} e2e_mcp_answers_every_request_line: {det}")
        shutil.rmtree(tmp, ignore_errors=True)
        return 1 if v == "fail" else 0
    if a.only_config_dir:
        print(f"e2e temp dir {tmp}")
        v, det = c_config_dir_with_corpus_subdir(a.tks, dict(os.environ), tmp)
        print(f"MUST {v.upper()} e2e_config_dir_with_corpus_subdir: {det}")
        shutil.rmtree(tmp, ignore_errors=True)
        return 1 if v == "fail" else 0
    if a.only_add_ids:
        print(f"e2e temp dir {tmp}")
        v, det = c_concurrent_adds_distinct_ids(a.tks, dict(os.environ), tmp)
        print(f"MUST {v.upper()} e2e_concurrent_adds_distinct_ids: {det}")
        shutil.rmtree(tmp, ignore_errors=True)
        return 1 if v == "fail" else 0
    if a.only_run_lock:
        print(f"e2e temp dir {tmp}")
        res = run_lock_checks(a.tks, dict(os.environ), tmp, "R00")
        for r in res:
            print(f"{r['level']} {r['verdict'].upper()} {r['id']}: {r['detail'][:600]}")
        if a.json:
            Path(a.json).write_text(json.dumps({"results": res}, indent=1))
        shutil.rmtree(tmp, ignore_errors=True)
        return 1 if any(r["verdict"] == "fail" for r in res) else 0
    ws = Path(a.workspace) if a.workspace else tmp / "ws"
    out = tmp / "out"
    runs = json.loads((FX / "runs.json").read_text())["runs"]
    lo, _, hi = a.runs.partition("-")
    runs = [r for r in runs if lo <= r["run"] <= (hi or lo)]
    assertions = json.loads((FX / "expected" / "expected.json").read_text())["assertions"]
    steps = R.plan(runs, ws, a.tks)
    listed: dict = {}
    results = []
    state = ws / "e2e-state"
    by_run: dict = {}
    taken: set = set()
    listed2: dict = {}
    since_probe = None
    for s in steps:
        by_run.setdefault(s[0], []).append(s)
    # e2e_reader_during_writes: R01-R08 under a read-only reader (the clock of R08, so no document is in the reader's future)
    reader_runs = [r["run"] for r in runs if "R01" <= r["run"] <= "R08"]
    reader = None
    if reader_runs:
        last_env = next((e for rid_, _n, _a, e in reversed(steps) if rid_ == reader_runs[-1]), {})
        reader = ReaderDuringWrites(a.tks, ws, {**os.environ, **last_env})
        reader.start()
    for rid in sorted(by_run):
        if reader is not None:
            reader.run_id = rid
        env = None
        for n, (rid_, name, argv, env_) in enumerate(by_run[rid]):
            env = {**os.environ, **env_}
            d = out / rid
            d.mkdir(parents=True, exist_ok=True)
            if argv == "setup_config":
                R.setup_config(ws)
                continue
            if isinstance(argv, tuple) and argv[0] == "stage":
                for fname, rel in argv[1].items():
                    shutil.copy(FX / rel, ws / "inbox" / "design" / fname)
                # a drop-folder file is new as of the run's clock (the folder lists by modification time)
                t = datetime.strptime(env["TKS_FIXED_NOW"], "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc).timestamp()
                os.utime(ws / "inbox" / "design" / fname, (t, t))
                continue
            if since_probe is None and isinstance(argv, list) and name.startswith("candidates-") and "--since" in argv:
                since_probe = c_since_out_of_range(argv, env)
                results.append({"run": rid, "id": "e2e_daily_since_out_of_range_refused", "level": "MUST",
                                "verdict": since_probe[0], "detail": since_probe[1],
                                "note": "an out-of-range --since is refused with exit 2, never a panic (D44)"})
            if isinstance(argv, tuple) and argv[0] == "take":
                keys = listed.get((rid, argv[1]), [])
                if not keys:
                    continue
                argv = [a.tks, "daily", "--workspace", str(ws), "take", "--source", argv[1], *[x for k in keys for x in ("--key", k)]]
            try:
                p = subprocess.run(argv, env=env, capture_output=True, text=True, timeout=1800, stdin=subprocess.DEVNULL)
            except subprocess.TimeoutExpired as e:  # a hung step is reported and the run goes on (its checks then fail)
                p = subprocess.CompletedProcess(argv, 124, (e.stdout or b"").decode(errors="replace") if isinstance(e.stdout, bytes)
                                                else (e.stdout or ""), "timed out after 1800 s")
            (d / f"{n:03d}-{name}.out").write_text(p.stdout)
            (d / f"{n:03d}-{name}.err").write_text(p.stderr)
            if name.startswith("candidates-"):
                try:
                    doc = json.loads(p.stdout)
                    cands = doc.get("candidates") or doc.get("listing", {}).get("candidates") or []
                    listed[(rid, name.split("-", 1)[1])] = [c["key"] for c in cands if isinstance(c, dict) and "key" in c]
                except ValueError:
                    listed[(rid, name.split("-", 1)[1])] = []
            if p.returncode != 0:
                print(f"{rid} {name}: exit {p.returncode}: {p.stderr.strip()[-200:]}")
        if reader is not None and rid == reader_runs[-1]:
            reader.stop.set()
            reader.join(timeout=120)
            v, det = reader.verdict()
            results.append({"run": rid, "id": "e2e_reader_during_writes", "level": "MUST", "verdict": v, "detail": det,
                            "note": "a read-only reader never answers from two database versions (D14, E-INV-8)"})
            reader = None
        if rid == "R00":
            continue
        last = rid == runs[-1]["run"]
        due = [x for x in assertions if x["after"] in (rid, "every") or (last and x["after"] == "final")]
        mcp = Mcp(a.tks, ws, env)
        now = next(r["now"] for r in runs if r["run"] == rid)
        ctx = {"mcp": mcp, "ws": ws, "out": out, "run": rid, "state": state, "run_now_day": now[:10], "now": now,
               "tks": a.tks, "env": env, "taken": taken, "listed2": listed2}
        for x in due:
            try:
                v, det = check(x, ctx)
            except Exception as e:  # noqa: BLE001 - a broken check is a failure of the harness, reported per assertion
                v, det = "fail", f"harness error {e!r}"
            results.append({"run": rid, "id": x["id"], "level": x["level"], "verdict": v, "detail": det, "note": x["note"]})
        # what this run took, for the next runs' "never offered again" check (E-TK-5)
        for src in R.SOURCES:
            c = out_json(ctx, rid, f"candidates-{src}") or {}
            for cand in c.get("candidates", []):
                taken.add((src, cand.get("key"), cand.get("last")))
        ctx["mcp"].close()  # c_dg6 restarts the server
        # harness check: finish reports no failure of its own
        fin = [f.read_text() for f in sorted((out / rid).glob("*-finish.out"))]
        bad = [ln.strip() for t in fin for ln in t.splitlines() if "Failures:" in ln]
        results.append({"run": rid, "id": "H-BACKUP", "level": "MUST", "verdict": "fail" if bad else "pass",
                        "detail": "; ".join(bad)[:300], "note": "finish reports no failure"})
    if runs and runs[-1]["run"] != "R00":
        try:
            v, det = c_fix_undo_keeps_later_write(ws, a.tks, env or dict(os.environ), tmp)
        except Exception as e:  # noqa: BLE001 - a broken check is a failure of the harness
            v, det = "fail", f"harness error {e!r}"
        results.append({"run": runs[-1]["run"], "id": "e2e_fix_undo_keeps_later_write", "level": "MUST", "verdict": v,
                        "detail": det, "note": "an undo never overwrites a later write (D06)"})
        try:
            v, det = c_concurrent_puts_manifest(ws, a.tks, env or dict(os.environ), tmp)
        except Exception as e:  # noqa: BLE001 - a broken check is a failure of the harness
            v, det = "fail", f"harness error {e!r}"
        results.append({"run": runs[-1]["run"], "id": "e2e_concurrent_puts_manifest", "level": "MUST", "verdict": v,
                        "detail": det, "note": "two writers never lose a manifest entry (D05); the catalogue never runs ahead (D12)"})
        try:
            v, det = c_search_index_aba(ws, a.tks, env or dict(os.environ), tmp)
        except Exception as e:  # noqa: BLE001 - a broken check is a failure of the harness
            v, det = "fail", f"harness error {e!r}"
        results.append({"run": runs[-1]["run"], "id": "e2e_search_index_aba", "level": "MUST", "verdict": v, "detail": det,
                        "note": "an index built across a write and its undo is never kept (D13)"})
        last_now = runs[-1]["now"]
        for cid, fn, note in (("e2e_two_drains_one_answer", c_two_drains_one_answer,
                               "two workers draining one step at once leave one accepted answer (D08)"),
                              ("e2e_redo_one_accepted_answer", c_redo_one_accepted_answer,
                               "a redo answered again leaves one accepted answer and nothing of the old one applied (D34)"),
                              ("e2e_finish_postpass_with_unanswerable_steps", c_finish_postpass_with_unanswerable_steps,
                               "a finish with only unanswerable steps left still post-passes the rest; postpass catches up (D55, D56)"),
                              ("e2e_undone_fix_stays_undone", c_undone_fix_stays_undone,
                               "a person's undo of the post-pass fixes is not re-applied while the evidence is unchanged (D58)"),
                              ("e2e_registry_torn_tail", c_registry_torn_tail,
                               "an append after a torn registry log tail keeps every committed line (D04)")):
            try:
                v, det = fn(ws, a.tks, env or dict(os.environ), tmp, last_now)
            except Exception as e:  # noqa: BLE001 - a broken check is a failure of the harness
                v, det = "fail", f"harness error {e!r}"
            results.append({"run": runs[-1]["run"], "id": cid, "level": "MUST", "verdict": v, "detail": det, "note": note})
    try:
        v, det = c_ingest_symlink_loop(a.tks, env or dict(os.environ), tmp)
    except Exception as e:  # noqa: BLE001 - a broken check is a failure of the harness
        v, det = "fail", f"harness error {e!r}"
    results.append({"run": runs[-1]["run"] if runs else "R00", "id": "e2e_ingest_symlink_loop", "level": "MUST",
                    "verdict": v, "detail": det, "note": "the ingest walk ends on a link cycle and reports every skip (D22)"})
    try:
        v, det = c_policy_write_keeps_every_key(a.tks, env or dict(os.environ), tmp)
    except Exception as e:  # noqa: BLE001 - a broken check is a failure of the harness
        v, det = "fail", f"harness error {e!r}"
    results.append({"run": runs[-1]["run"] if runs else "R00", "id": "e2e_policy_write_keeps_every_key", "level": "MUST",
                    "verdict": v, "detail": det, "note": "a policy write keeps every key; a wrong type is refused (D07, D31)"})
    try:
        v, det = c_config_dir_with_corpus_subdir(a.tks, env or dict(os.environ), tmp)
    except Exception as e:  # noqa: BLE001 - a broken check is a failure of the harness
        v, det = "fail", f"harness error {e!r}"
    results.append({"run": runs[-1]["run"] if runs else "R00", "id": "e2e_config_dir_with_corpus_subdir", "level": "MUST",
                    "verdict": v, "detail": det, "note": "config is read from <root>/config, else <corpus>/config (D33)"})
    try:
        v, det = c_concurrent_adds_distinct_ids(a.tks, env or dict(os.environ), tmp)
    except Exception as e:  # noqa: BLE001 - a broken check is a failure of the harness
        v, det = "fail", f"harness error {e!r}"
    results.append({"run": runs[-1]["run"] if runs else "R00", "id": "e2e_concurrent_adds_distinct_ids", "level": "MUST",
                    "verdict": v, "detail": det, "note": "concurrent adds of one kind and date get distinct ids; each is stored (D48)"})
    try:
        v, det = c_mcp_answers_every_request_line(a.tks, env or dict(os.environ), tmp)
    except Exception as e:  # noqa: BLE001 - a broken check is a failure of the harness
        v, det = "fail", f"harness error {e!r}"
    results.append({"run": runs[-1]["run"] if runs else "R00", "id": "e2e_mcp_answers_every_request_line", "level": "MUST",
                    "verdict": v, "detail": det, "note": "tks mcp answers every request line; an oversized one is TOO_LARGE (D28)"})
    results += run_lock_checks(a.tks, env or dict(os.environ), tmp, runs[-1]["run"] if runs else "R00")
    known = json.loads((HERE / "known_failures.json").read_text())["known"]
    for r in results:
        if r["id"] in known:
            if r["verdict"] == "fail":
                r["verdict"], r["defect"] = "known", known[r["id"]]["defect"]
            elif r["verdict"] == "pass" and not any(x["id"] == r["id"] and x["verdict"] in ("fail", "known") for x in results):
                r["verdict"], r["detail"] = "fail", f"listed in known_failures.json ({known[r['id']]['defect']}) but passes: remove it"
    must_fail = [r for r in results if r["verdict"] == "fail" and r["level"] == "MUST"]
    should_fail = [r for r in results if r["verdict"] == "fail" and r["level"] == "SHOULD"]
    count = {v: sum(1 for r in results if r["verdict"] == v) for v in ("pass", "fail", "known", "manual")}
    for r in must_fail + should_fail:
        print(f"{r['level']} FAIL {r['run']} {r['id']}: {r['detail'][:300]}")
    print(f"e2e: {len(results)} checks; {count}; MUST failed {len(must_fail)}, SHOULD failed {len(should_fail)}; workspace {ws}")
    if a.json:
        Path(a.json).write_text(json.dumps({"results": results, "count": count}, indent=1))
    return 1 if must_fail else 0


if __name__ == "__main__":
    sys.exit(main())
