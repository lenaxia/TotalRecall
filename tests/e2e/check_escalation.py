#!/usr/bin/env python3
"""D47 e2e: the escalation world (`escalation/build_world.py`) over daily runs on day 1, 4, 5 and 8.

    python3 tests/e2e/check_escalation.py --tks rust/target/release/tks [--json OUT] [--keep]

Starts from an empty temporary workspace (printed; deleted at the end unless --keep), pins the clock per run, and runs the daily
procedure with every listed candidate taken (`tks daily begin`, `candidates`, `take`, `add`, `tks agent drain` with the fake model,
`source --status ok`, `finish`). MUST checks:

* `e2e_escalation_ask_from_day_1`: after day 1 (and again on day 4 and 5) the ticket's ask is open, due 2030-04-08, and
  `escalates` to "the skip-level manager" on 2030-04-08;
* `e2e_escalation_bot_dm_taken`: day 1's direct message of the review bot to the owner is written, not dropped;
* `e2e_digest_warns_before_escalation`: day 5's digest (lead 3 days) lists the ask first under "Act on" with
  `[escalates 2030-04-08 to the skip-level manager]` and its document;
* `e2e_escalated_by_the_manager`: after day 8 the ask is `escalated`, and the reporting documents include the manager's direct message;
* `e2e_asked_by_is_the_sender` (D46): the ticket's ask names the system that opened it as who asked, the manager's ask the manager;
* `e2e_resolved_ticket_closes_its_asks` (D51): after day 9, when the owner has resolved the ticket (its status), every ask of the
  ticket is `done` (closure basis `item_resolved`, `at` the resolution time, `status` Resolved) and day 9's digest lists none of them
  under "Act on".

Exit 1 when a MUST fails.
"""
from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
FX = HERE / "fixtures"
WORLD = HERE / "escalation"
sys.path.insert(0, str(HERE))
from check_e2e import Mcp, doc_ids_by_key  # noqa: E402

SOURCES = ("tickets", "mail", "chat")
RUNS = [("D1", "2030-04-01T23:30:00Z"), ("D4", "2030-04-04T23:30:00Z"), ("D5", "2030-04-05T23:30:00Z"), ("D8", "2030-04-08T23:30:00Z"),
        ("D9", "2030-04-09T23:30:00Z")]
RESOLVED_AT = "2030-04-09T16:45:00Z"
TICKET = "QT-40417"


def setup(ws: Path, tks: str, env: dict) -> None:
    subprocess.run([tks, "agent", "init", str(ws), "--seed", str(WORLD / "seed.json")], env=env, check=True,
                   capture_output=True, stdin=subprocess.DEVNULL, timeout=600)
    cfg = ws / "config"
    cfg.mkdir(parents=True, exist_ok=True)
    text = (WORLD / "pull_sources.template.json").read_text().replace("@@FIXTURES@@", str(FX)).replace("@@WORLD@@", str(WORLD))
    (cfg / "pull_sources.json").write_text(text)
    shutil.copy(FX / "config" / "excludes.toml", cfg / "excludes.toml")
    shutil.copy(FX / "config" / "pull_state.initial.json", cfg / "pull_state.json")
    (cfg / "site.json").write_text('{"version": 1}\n')
    agent = ws / "tks-agent.toml"
    agent.write_text(
        f'workspace = "{ws}"\n\n[transport]\ntype = "command"\n'
        f'argv = ["python3", "{FX}/model/fake_model.py", "--answers", "{WORLD}/answers.json", "--state", "{ws}/e2e-state"]\n'
        'prompt_via = "stdin"\ntimeout_seconds = 30\nlocal = true\n\n[drain]\nworkers = 1\nmax_item_tries = 3\n'
        'backoff_base_seconds = 0\nbackoff_max_seconds = 0\n')
    os.chmod(agent, 0o600)
    wsj = ws / "workspace.json"
    doc = json.loads(wsj.read_text())
    over = json.loads((WORLD / "policies.overlay.json").read_text())
    pol = doc.setdefault("policies", {})
    for k, v in over.items():
        if isinstance(v, dict):
            pol.setdefault(k, {}).update(v)
        else:
            pol[k] = v
    wsj.write_text(json.dumps(doc, indent=1, sort_keys=True) + "\n")


def run_day(rid: str, now: str, ws: Path, tks: str, env0: dict, out: Path, first: bool) -> dict:
    env = {**env0, "TKS_FIXED_NOW": now}
    g = [tks, "daily", "--workspace", str(ws), "--backup-dest", str(ws.parent / "e2e-backups"),
         "--review-dir", str(ws.parent / "e2e-review")]
    res: dict = {"take": {}}
    d = out / rid
    d.mkdir(parents=True, exist_ok=True)

    def step(name: str, argv: list) -> dict:
        p = subprocess.run(argv, env=env, capture_output=True, text=True, timeout=1800, stdin=subprocess.DEVNULL)
        (d / f"{name}.out").write_text(p.stdout)
        (d / f"{name}.err").write_text(p.stderr)
        if p.returncode != 0:
            print(f"{rid} {name}: exit {p.returncode}: {p.stderr.strip()[-200:]}")
        try:
            return json.loads(p.stdout or "null") or {}
        except ValueError:
            return {}

    step("begin", [*g, "begin"])
    for s in SOURCES:
        since = ["--since", "2030-03-31"] if first else []
        c = step(f"candidates-{s}", [*g, "candidates", "--source", s, *since])
        keys = [x["key"] for x in c.get("candidates", []) if isinstance(x, dict) and "key" in x]
        if keys:
            t = step(f"take-{s}", [*g, "take", "--source", s, *[a for k in keys for a in ("--key", k)]])
            for it in t.get("items", []):
                res["take"][it.get("key")] = it.get("outcome")
    step("add", [*g, "add"])
    step("drain", [tks, "agent", "--config", str(ws / "tks-agent.toml"), "drain"])
    for s in SOURCES:
        step(f"source-ok-{s}", [*g, "source", "--source", s, "--status", "ok"])
    # the closing backup is named by the second; `begin`'s backup in the same second refuses it (a real run never meets that)
    time.sleep(1.1)
    res["finish"] = step("finish", [*g, "finish", "--no-recall-check"])
    mcp = Mcp(tks, ws, env)
    m = mcp.call_raw("tools/call", {"name": "tks_my_asks", "arguments": {"include_done": True, "limit": 200}})
    mcp.close()
    res["asks"] = (m.get("result") or {}).get("structuredContent") or {}
    (d / "asks.json").write_text(json.dumps(res["asks"], indent=1))
    return res


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--tks", required=True)
    ap.add_argument("--json")
    ap.add_argument("--keep", action="store_true")
    a = ap.parse_args()
    tmp = Path(tempfile.mkdtemp(prefix="tks-e2e-d47-"))
    print(f"e2e escalation: temporary directory {tmp}")
    ws, out = tmp / "ws", tmp / "out"
    env = {**os.environ, "TKS_WORKSPACE": str(ws)}
    for k in ("TKS_SITE", "TKS_DB", "TKS_CORPUS", "TKS_OWNER"):
        env.pop(k, None)
    results = []

    def must(rid: str, cid: str, ok: bool, detail: str) -> None:
        results.append({"run": rid, "id": cid, "level": "MUST", "verdict": "pass" if ok else "fail", "detail": detail[:400]})

    try:
        setup(ws, a.tks, {**env, "TKS_FIXED_NOW": RUNS[0][1]})
        for i, (rid, now) in enumerate(RUNS):
            r = run_day(rid, now, ws, a.tks, env, out, i == 0)
            docs = doc_ids_by_key(ws)
            tdoc = (docs.get(TICKET) or [None])[0]
            asks = r["asks"].get("asks", []) if isinstance(r["asks"], dict) else []
            mine = [x for x in asks if (x.get("source") or {}).get("doc_id") == tdoc and x.get("status") == "open"]
            x = mine[0] if mine else {}
            escl = x.get("escalates") or {}
            if rid in ("D1", "D4", "D5"):
                must(rid, "e2e_escalation_ask_from_day_1",
                     bool(x) and x.get("due") == "2030-04-08" and escl.get("to") == "the skip-level manager" and escl.get("at") == "2030-04-08",
                     f"ticket doc {tdoc}; ask {json.dumps(x)[:300] if x else 'missing'}; take {r['take']}")
            if rid == "D1":
                must(rid, "e2e_escalation_bot_dm_taken", r["take"].get("bot/dm-1") == "written", f"take {r['take']}")
            if rid == "D5":
                text = ((r["finish"].get("digest") or {}).get("text")) or ""
                lines = text.splitlines()
                act = [ln for ln in lines if ln[:3].strip().rstrip(".").isdigit()]
                first = act[0] if act else ""
                must(rid, "e2e_digest_warns_before_escalation",
                     first.startswith("1. [escalates 2030-04-08 to the skip-level manager]") and bool(tdoc) and tdoc in first,
                     f"first Act-on line {first!r}; digest {text[:300]!r}")
            if rid == "D8":
                mdoc = (docs.get("mgr/dm") or [None])[0]
                ed = x.get("escalated") or {}
                must(rid, "e2e_escalated_by_the_manager", bool(mdoc) and mdoc in (ed.get("docs") or []) and ed.get("at") == "2030-04-08",
                     f"manager doc {mdoc}; ask {json.dumps(x)[:400] if x else 'missing'}")
                m = [y for y in asks if (y.get("source") or {}).get("doc_id") == mdoc]
                by = (m[0].get("asked_by") or "") if m else ""
                tby = x.get("asked_by") or ""
                must(rid, "e2e_asked_by_is_the_sender", "Pike" in by and tby == "Access Review System",
                     f"manager ask asked_by {by!r}; ticket ask asked_by {tby!r}")
            if rid == "D9":
                tasks = [y for y in asks if (y.get("source") or {}).get("doc_id") == tdoc]
                cl = [(y.get("band"), (y.get("closure") or {}).get("basis"), (y.get("closure") or {}).get("at"),
                       (y.get("closure") or {}).get("status")) for y in tasks]
                text = ((r["finish"].get("digest") or {}).get("text")) or ""
                act = [ln for ln in text.splitlines() if ln[:3].strip().rstrip(".").isdigit()]
                in_act = [ln for ln in act if tdoc and tdoc in ln]
                must(rid, "e2e_resolved_ticket_closes_its_asks",
                     bool(tasks) and all(c == ("done", "item_resolved", RESOLVED_AT, "Resolved") for c in cl) and not in_act,
                     f"ticket doc {tdoc}; asks (band, basis, at, status) {cl}; Act-on lines naming it {in_act}")
    except Exception as e:  # noqa: BLE001 - a broken run is a failure of the harness
        must("-", "harness", False, repr(e))
    fails = [r for r in results if r["verdict"] == "fail"]
    for r in fails:
        print(f"MUST FAIL {r['run']} {r['id']}: {r['detail']}")
    print(f"e2e escalation: {len(results)} checks; {len(results) - len(fails)} pass, {len(fails)} fail; temporary directory {tmp}")
    if a.json:
        Path(a.json).write_text(json.dumps({"results": results}, indent=1))
    if not a.keep:
        shutil.rmtree(tmp, ignore_errors=True)
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
