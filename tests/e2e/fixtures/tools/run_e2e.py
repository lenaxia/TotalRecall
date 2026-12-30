#!/usr/bin/env python3
"""Reference driver of the scripted e2e runs (for the e2e harness). NOT run by the fixtures' author: it prints the command
sequence by default; `--execute` runs it against a built `tks` binary on a fresh, empty workspace in a temporary directory.

    python3 tools/run_e2e.py [--runs R01-R15] [--workspace DIR]                    # print the plan (dry run, the default)
    python3 tools/run_e2e.py --execute --tks /path/to/tks --workspace /tmp/e2e-ws   # run it (needs the built binary)

Per run (runs.json): pin the clock (TKS_FIXED_NOW), stage the drop folder, `tks daily begin`, `candidates` + `take` for every
source (every listed key is taken), `tks daily add`, the manual adds (`tks agent add --date`), `tks agent drain` (the fake model
through config/tks-agent.toml), `tks daily source --status ok` per source, `tks daily finish`. Every command's stdout is kept in
<out>/<run>/<n>-<name>.json for the assertion checker (expected/expected.json); the fake model's calls/misses are in
<state>/calls.jsonl and <state>/misses.jsonl.
"""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import json
import os
import shlex
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCES = ("mail", "tickets", "chat", "meetings", "design")


def plan(runs: list, ws: Path, tks: str) -> list:
    """-> [(run id, name, argv or a python callable description, env)]"""
    steps = []
    fx, state = str(ROOT), str(ws / "e2e-state")
    base_env = {"TKS_WORKSPACE": str(ws), "E2E_WORKSPACE": str(ws), "E2E_FIXTURES": fx, "E2E_STATE": state}
    first = runs[0]["now"]
    # every file the run writes stays under the workspace's parent: the pre-run backup and the review pack included
    g = ["--workspace", str(ws), "--backup-dest", str(ws.parent / "e2e-backups"), "--review-dir", str(ws.parent / "e2e-review")]
    since0 = runs[0].get("since") or "2030-03-01"
    steps.append(("R00", "init", [tks, "agent", "init", str(ws), "--seed", f"{fx}/config/seed.json"], {**base_env, "TKS_FIXED_NOW": first}))
    steps.append(("R00", "configure", "setup_config", base_env))
    for r in runs:
        env = {**base_env, "TKS_FIXED_NOW": r["now"]}
        rid = r["run"]
        steps.append((rid, "stage-drop-folder", ("stage", r["drop_folder"]), env))
        steps.append((rid, "begin", [tks, "daily", *g, "begin"], env))
        for s in SOURCES:
            since = ["--since", since0] if r is runs[0] else []
            steps.append((rid, f"candidates-{s}", [tks, "daily", *g, "candidates", "--source", s, *since], env))
            steps.append((rid, f"take-{s}", ("take", s), env))
        steps.append((rid, "add", [tks, "daily", *g, "add"], env))
        for m in r["manual_add"]:
            argv = [tks, "agent", "--config", str(ws / "tks-agent.toml"), "add", f"{fx}/{m['file']}", "--kind", m["kind"]]
            if m["date_arg"]:
                argv += ["--date", m["date_arg"]]
            steps.append((rid, f"manual-{Path(m['file']).name}", argv, env))
        steps.append((rid, "drain", [tks, "agent", "--config", str(ws / "tks-agent.toml"), "drain"], env))
        for s in SOURCES:
            steps.append((rid, f"source-ok-{s}", [tks, "daily", *g, "source", "--source", s, "--status", "ok"], env))
        steps.append((rid, "finish", [tks, "daily", *g, "finish"], env))
    return steps


def setup_config(ws: Path) -> None:
    cfg = ws / "config"
    cfg.mkdir(parents=True, exist_ok=True)
    src = ROOT / "config"
    text = (src / "pull_sources.template.json").read_text().replace("@@FIXTURES@@", str(ROOT)).replace("@@WORKSPACE@@", str(ws))
    (cfg / "pull_sources.json").write_text(text)
    shutil.copy(src / "excludes.toml", cfg / "excludes.toml")
    shutil.copy(src / "pull_state.initial.json", cfg / "pull_state.json")
    # the invented organisation needs no site words; the empty profile is configured on purpose (adapter sources need one)
    (cfg / "site.json").write_text('{"version": 1}\n')
    (ws / "inbox" / "design").mkdir(parents=True, exist_ok=True)
    agent = ws / "tks-agent.toml"
    shutil.copy(src / "tks-agent.toml", agent)
    os.chmod(agent, 0o600)
    wsj = ws / "workspace.json"
    if wsj.exists():
        doc = json.loads(wsj.read_text())
        over = json.loads((src / "policies.overlay.json").read_text())
        pol = doc.setdefault("policies", {})
        for k, v in over.items():
            if isinstance(v, dict):
                pol.setdefault(k, {}).update(v)
            else:
                pol[k] = v
        wsj.write_text(json.dumps(doc, indent=1, sort_keys=True) + "\n")


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--execute", action="store_true")
    ap.add_argument("--tks", default="tks")
    ap.add_argument("--workspace", default="/tmp/e2e-workspace")
    ap.add_argument("--out", default=None)
    ap.add_argument("--runs", default="R01-R15")
    a = ap.parse_args()
    runs = json.loads((ROOT / "runs.json").read_text())["runs"]
    lo, _, hi = a.runs.partition("-")
    runs = [r for r in runs if lo <= r["run"] <= (hi or lo)]
    ws = Path(a.workspace)
    out = Path(a.out) if a.out else ws.parent / (ws.name + "-out")
    steps = plan(runs, ws, a.tks)
    if not a.execute:
        for rid, name, argv, env in steps:
            shown = " ".join(shlex.quote(x) for x in argv) if isinstance(argv, list) else f"<{argv if isinstance(argv, str) else argv[0]}>"
            print(f"{rid} {name:28} TKS_FIXED_NOW={env.get('TKS_FIXED_NOW', '-')} {shown}")
        print(f"# {len(steps)} steps; dry run (pass --execute --tks BIN to run them)")
        return 0
    if ws.exists() and any(ws.iterdir()):
        print(f"refusing: {ws} is not empty (the e2e starts from an empty workspace)", file=sys.stderr)
        return 2
    listed: dict = {}
    for n, (rid, name, argv, env) in enumerate(steps):
        e = {**os.environ, **env}
        d = out / rid
        d.mkdir(parents=True, exist_ok=True)
        if argv == "setup_config":
            setup_config(ws)
            continue
        if isinstance(argv, tuple) and argv[0] == "stage":
            for fname, rel in argv[1].items():
                shutil.copy(ROOT / rel, ws / "inbox" / "design" / fname)
                # a drop-folder file is new as of the run's clock (the folder lists by modification time)
                t = datetime.strptime(env["TKS_FIXED_NOW"], "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc).timestamp()
                os.utime(ws / "inbox" / "design" / fname, (t, t))
            continue
        if isinstance(argv, tuple) and argv[0] == "take":
            keys = listed.get((rid, argv[1]), [])
            if not keys:
                continue
            argv = [a.tks, "daily", "--workspace", str(ws), "take", "--source", argv[1], *[x for k in keys for x in ("--key", k)]]
        p = subprocess.run(argv, env=e, capture_output=True, text=True, timeout=1800, stdin=subprocess.DEVNULL)
        (d / f"{n:03d}-{name}.out").write_text(p.stdout)
        (d / f"{n:03d}-{name}.err").write_text(p.stderr)
        if name.startswith("candidates-"):
            try:
                doc = json.loads(p.stdout)
                cands = doc.get("candidates") or doc.get("listing", {}).get("candidates") or []
                listed[(rid, name.split("-", 1)[1])] = [c["key"] for c in cands if isinstance(c, dict) and "key" in c]
            except ValueError:
                listed[(rid, name.split("-", 1)[1])] = []
        print(f"{rid} {name:28} exit {p.returncode}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
