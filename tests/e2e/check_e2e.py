#!/usr/bin/env python3
"""The e2e harness: run the scripted daily runs of the fixtures against a built `tks` on a fresh empty workspace, and check the
assertions of fixtures/expected/expected.json after each run.

    python3 tests/e2e/check_e2e.py --tks PATH/TO/tks [--workspace DIR] [--runs R01-R15] [--json OUT]

Steps per run: fixtures/tools/run_e2e.py (clock pinned with TKS_FIXED_NOW, fake source adapter, fake model as a `command`
transport). After each run the assertions whose `after` is that run or `every` are checked; `final` ones after the last run.

Matching rule (fixtures/TEST-PLAN.md "How a test runs"): each `expect` phrase must occur, case-insensitively, in the tool's text
answer or its JSON; each `never` phrase must not. Tools:
  tks_*      an MCP call (`tks mcp --tools full`, the assertion's `ask` as arguments)
  store      `grep_workspace` / `grep_run_dir`: the phrase must not occur in any file of the workspace / of the runs' directories
  take       phrases `<key> <outcome>` against the run's `take` outputs (the key and the outcome in one result row)
  digest     the run's `finish` output and the digest it writes
  model      `misses: true`: the fake model's misses.jsonl is empty
An assertion whose phrases are prose (a sentence that describes the check rather than quoting text) or whose arguments name a
placeholder (`<doc id of ...>`) is reported as `manual` and not counted. Exit 1 when a MUST assertion fails; SHOULD failures are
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
STATEFUL = {"E-RV-2", "E-RV-3", "E-RV-4", "E-RV-5"}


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
    return out


class Mcp:
    def __init__(self, tks: str, ws: Path, env: dict):
        self.p = subprocess.Popen([tks, "mcp", "--workspace", str(ws), "--tools", "full"], stdin=subprocess.PIPE,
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


def check(a: dict, ctx: dict) -> tuple:
    """-> (verdict pass|fail|manual, detail)"""
    phrases = a["expect"] + a["never"]
    if any(prose(p) for p in a["expect"]) or "<" in json.dumps(a["ask"]):
        return "manual", "prose or placeholder"
    if a["id"] in STATEFUL:
        return "manual", "needs the scripted review answer"
    tool = a["tool"]
    if tool.startswith("tks_"):
        text = ctx["mcp"].tool(tool, a["ask"])
    elif tool == "store":
        if "grep_workspace" in a["ask"]:
            hits = grep_tree(ctx["ws"], a["ask"]["grep_workspace"])
        elif "grep_run_dir" in a["ask"]:
            hits = grep_tree(ctx["ws"] / "out", a["ask"]["grep_run_dir"])
        else:
            return "manual", "store check without a grep"
        return ("fail", f"found in {hits[:5]}") if hits else ("pass", "")
    elif tool == "take":
        rows = []
        for f in sorted((ctx["out"] / ctx["run"]).glob("*-take-*.out")):
            try:
                doc = json.loads(f.read_text() or "{}")
            except ValueError:
                continue
            for r in doc.get("results", doc.get("taken", [])) if isinstance(doc, dict) else []:
                rows.append(json.dumps(r, ensure_ascii=False))
            rows.append(f.read_text())
        text = "\n".join(rows)
        keys = doc_ids_by_key(ctx["ws"]).keys() | {k for r in rows for k in re.findall(r'"key": "([^"]+)"', r)}
        for p in a["expect"]:
            key, _, outcome = p.partition(" ")
            if key not in keys:      # not `<key> <outcome>`: a phrase of a take answer (a reason)
                if not any(p.lower() in r.lower() for r in rows):
                    return "fail", f"no take answer with {p!r}"
            elif not any(f'"key": "{key}"'.lower() in r.lower() and outcome.lower() in r.lower() for r in rows):
                return "fail", f"no take row with {p!r}"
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
    present = [p for p in a["never"] if p.lower() in low]
    if missing or present:
        return "fail", f"missing {missing} present {present}: {text[:300]!r}"
    return "pass", ""


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--tks", required=True)
    ap.add_argument("--workspace")
    ap.add_argument("--runs", default="R01-R15")
    ap.add_argument("--json")
    a = ap.parse_args()
    tmp = Path(tempfile.mkdtemp(prefix="tks-e2e-"))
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
    for s in steps:
        by_run.setdefault(s[0], []).append(s)
    for rid in sorted(by_run):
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
            if isinstance(argv, tuple) and argv[0] == "take":
                keys = listed.get((rid, argv[1]), [])
                if not keys:
                    continue
                argv = [a.tks, "daily", "--workspace", str(ws), "take", "--source", argv[1], *[x for k in keys for x in ("--key", k)]]
            p = subprocess.run(argv, env=env, capture_output=True, text=True, timeout=1800, stdin=subprocess.DEVNULL)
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
        if rid == "R00":
            continue
        last = rid == runs[-1]["run"]
        due = [x for x in assertions if x["after"] in (rid, "every") or (last and x["after"] == "final")]
        mcp = Mcp(a.tks, ws, env)
        ctx = {"mcp": mcp, "ws": ws, "out": out, "run": rid, "state": state,
               "run_now_day": next(r["now"][:10] for r in runs if r["run"] == rid)}
        for x in due:
            try:
                v, det = check(x, ctx)
            except Exception as e:  # noqa: BLE001 - a broken check is a failure of the harness, reported per assertion
                v, det = "fail", f"harness error {e!r}"
            results.append({"run": rid, "id": x["id"], "level": x["level"], "verdict": v, "detail": det, "note": x["note"]})
        mcp.close()
        # harness check: finish reports no failure of its own
        fin = [f.read_text() for f in sorted((out / rid).glob("*-finish.out"))]
        bad = [ln.strip() for t in fin for ln in t.splitlines() if "Failures:" in ln]
        results.append({"run": rid, "id": "H-BACKUP", "level": "MUST", "verdict": "fail" if bad else "pass",
                        "detail": "; ".join(bad)[:300], "note": "finish reports no failure"})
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
