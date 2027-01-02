#!/usr/bin/env python3
"""Mutation proofs of the e2e checks: every MUST check and every never-show invariant of check_e2e.py and check_escalation.py
must FAIL when the behaviour it guards is removed. A check that still passes on its mutant is vacuous.

    python3 tests/e2e/mutants/run_mutants.py --list
    python3 tests/e2e/mutants/run_mutants.py --tks BIN [--group G ...] [--json OUT] [--keep]
    python3 tests/e2e/mutants/run_mutants.py --tks BIN --revert R1=BIN1 --revert R2=BIN2 [--group R1 --group R2]
    python3 tests/e2e/mutants/run_mutants.py --build R1 --scratch DIR --out BIN     # build a revert group's binary

`mutants.json` lists the mutants. Each names the checks it must make fail (`targets`) and belongs to a group; one group is one
harness run. A `fixture` group runs the harness copy (tests/e2e copied to a temporary directory, its `ops` applied: an assertion's
expected value, a fake-model answer, a corpus item, a config file, a harness constant) against the real binary. A `revert` group
runs the unmodified harness against a binary built from a scratch copy of the tree with the group's patches (`reverts/*.diff`)
applied: `--build` makes it (a detached `git worktree` at HEAD, the patches, `cargo build --release --bin tks`, the binary copied
to `--out`, the worktree removed), or pass one built elsewhere with `--revert GROUP=BIN`. The `control` group (no ops) must pass.

A mutant is `killed` when every target has a `fail` (or `known`) result in its group's run; otherwise it `survived` and the check
is vacuous for that mutation. Exit 1 when a mutant survived, a patch no longer applies, or the control run failed.
Temporary directories are created under --tmp (default: the system temp dir) and removed unless --keep.
"""
from __future__ import annotations

import argparse
import copy
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
E2E = HERE.parent
REPO = E2E.parent.parent


def load() -> dict:
    return json.loads((HERE / "mutants.json").read_text())


def find_entry(entries: dict, item: str) -> dict:
    hits = [e for e in entries.values() if e.get("id") == item]
    if len(hits) != 1:
        raise SystemExit(f"answers.json: {len(hits)} entries with id {item!r}")
    return hits[0]


def apply_op(root: Path, op: dict) -> None:
    """apply one mutation op to the harness copy at `root` (a copy of tests/e2e)"""
    kind = op["op"]
    if kind == "assertion":
        f = root / "fixtures" / "expected" / "expected.json"
        doc = json.loads(f.read_text())
        hits = [a for a in doc["assertions"] if a["id"] == op["id"]]
        if len(hits) != 1:
            raise SystemExit(f"expected.json: no assertion {op['id']}")
        a = hits[0]
        if "expect_replace" in op:
            old, new = op["expect_replace"]
            if old not in a["expect"]:
                raise SystemExit(f"{op['id']}: no expect phrase {old!r}")
            a["expect"] = [new if p == old else p for p in a["expect"]]
        if "never_add" in op:
            a["never"] = [*a["never"], op["never_add"]]
        for k in op.get("ask_drop", []):
            a["ask"].pop(k)
        for k, v in op.get("ask_set", {}).items():
            a["ask"][k] = v
        f.write_text(json.dumps(doc, indent=1, sort_keys=True, ensure_ascii=False) + "\n")
    elif kind == "answer":
        f = root / "fixtures" / "model" / "answers.json"
        doc = json.loads(f.read_text())
        if "clone_as" in op:              # a canned answer for an item that has none (a copy of another item's entry)
            src = find_entry(doc["entries"], op["item"])
            e = {**copy.deepcopy(src), "id": op["clone_as"], "anchor": op["anchor"], "doc": op["doc"], "forbid": []}
            if "pass2_set" in op:
                e["pass2"] = op["pass2_set"]
            doc["entries"]["mutant:" + op["clone_as"]] = e
            f.write_text(json.dumps(doc, indent=1, sort_keys=True, ensure_ascii=False) + "\n")
            return
        if op.get("delete"):              # the model has no answer for the item: every call is a miss
            key = next(k for k, v in doc["entries"].items() if v.get("id") == op["item"])
            del doc["entries"][key]
            f.write_text(json.dumps(doc, indent=1, sort_keys=True, ensure_ascii=False) + "\n")
            return
        e = find_entry(doc["entries"], op["item"])
        if "pass2_pick" in op:            # one attempt's answer for every attempt
            e["pass2"] = e["pass2"][op["pass2_pick"]]
        if "pass2_set" in op:
            e["pass2"] = op["pass2_set"]
        p2 = e["pass2"]
        att = p2[op.get("attempt", 0)] if isinstance(p2, list) else p2
        for key in ("facts", "records"):  # `facts_drop` / `records_drop`: the extraction misses these (indices)
            for i in sorted(op.get(f"{key}_drop", []), reverse=True):
                del att[key][i]
        for i, v in op.get("facts_set", {}).items():
            att["facts"][int(i)].update(v)
        if "record_set" in op:
            att["records"][op.get("record", 0)].update(op["record_set"])
        if "record_add" in op:
            att.setdefault("records", []).append(op["record_add"])
        f.write_text(json.dumps(doc, indent=1, sort_keys=True, ensure_ascii=False) + "\n")
    elif kind == "replace":
        f = root / op["file"]
        text = f.read_text()
        n = text.count(op["old"])
        if n != op.get("count", 1):
            raise SystemExit(f"{op['file']}: {n} occurrences of {op['old'][:60]!r}, want {op.get('count', 1)}")
        f.write_text(text.replace(op["old"], op["new"]))
    elif kind == "json":
        f = root / op["file"]
        doc = json.loads(f.read_text())
        node = doc
        for k in op["path"][:-1]:
            node = node[k]
        if op.get("delete"):
            del node[op["path"][-1]]
        else:
            node[op["path"][-1]] = op["value"]
        f.write_text(json.dumps(doc, indent=1, sort_keys=True, ensure_ascii=False) + "\n")
    else:
        raise SystemExit(f"unknown op {kind!r}")


def harness_copy(tmp: Path, ops: list, src: Path = E2E) -> Path:
    # the copy keeps the repo layout the harness reads (<repo>/tests/e2e, <repo>/spec for the published schemas)
    root = tmp / "tree" / "tests" / "e2e"
    shutil.copytree(src, root, ignore=shutil.ignore_patterns("__pycache__", "mutants"))
    (tmp / "tree" / "spec").symlink_to(REPO / "spec")
    for op in ops:
        apply_op(root, op)
    return root


def run_harness(root: Path, tks: str, harness: str, args: list, tmp: Path, timeout: int) -> tuple:
    """-> (exit code, results list, log path)"""
    script = root / ("check_escalation.py" if harness == "escalation" else "check_e2e.py")
    out = tmp / f"{harness}.json"
    log = tmp / f"{harness}.log"
    env = {**os.environ, "TMPDIR": str(tmp)}
    argv = [sys.executable, str(script), "--tks", tks, "--json", str(out), *args]
    if harness == "e2e" and not any(a.startswith("--only") for a in args):
        argv += ["--workspace", str(tmp / "ws")]
    with log.open("w") as fh:
        try:
            p = subprocess.run(argv, env=env, stdout=fh, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, timeout=timeout)
            rc = p.returncode
        except subprocess.TimeoutExpired:
            rc = 124
    res = json.loads(out.read_text())["results"] if out.exists() else []
    return rc, res, log


def verdicts(results: list) -> dict:
    """check id -> set of verdicts over its results"""
    v: dict = {}
    for r in results:
        v.setdefault(r["id"], set()).add(r["verdict"])
    return v


def build(group: dict, name: str, scratch: Path, out: Path) -> int:
    """a detached worktree of HEAD at `scratch`, the group's patches, a release build; the binary copied to `out`"""
    subprocess.run(["git", "-C", str(REPO), "worktree", "add", "--detach", str(scratch), "HEAD"], check=True, stdin=subprocess.DEVNULL)
    try:
        for p in group["patches"]:
            r = subprocess.run(["git", "-C", str(scratch), "apply", str(HERE / "reverts" / p)], stdin=subprocess.DEVNULL)
            if r.returncode != 0:
                print(f"{name}: patch {p} no longer applies: update it to the current code")
                return 2
        r = subprocess.run(["cargo", "build", "--release", "--bin", "tks"], cwd=scratch / "rust", stdin=subprocess.DEVNULL)
        if r.returncode != 0:
            return r.returncode
        target = Path(os.environ.get("CARGO_TARGET_DIR") or scratch / "rust" / "target")
        out.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(target / "release" / "tks", out)
        return 0
    finally:
        subprocess.run(["git", "-C", str(REPO), "worktree", "remove", "--force", str(scratch)], stdin=subprocess.DEVNULL)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--tks", help="the binary of the real tree (fixture and control groups)")
    ap.add_argument("--revert", action="append", default=[], help="GROUP=BIN: the binary built with that revert group's patches")
    ap.add_argument("--group", action="append", default=[], help="run only these groups (default: control, every fixture group, "
                                                                  "and every revert group with a --revert binary)")
    ap.add_argument("--list", action="store_true")
    ap.add_argument("--build", help="build the binary of this revert group (with --scratch and --out)")
    ap.add_argument("--scratch")
    ap.add_argument("--out")
    ap.add_argument("--json")
    ap.add_argument("--tmp", help="parent of the temporary directories")
    ap.add_argument("--keep", action="store_true")
    ap.add_argument("--timeout", type=int, default=3600)
    ap.add_argument("--harness-from", help="copy the harness from this tests/e2e directory instead of this tree's (e.g. an older "
                                           "commit's, from `git archive`, to show that its check survived a mutant)")
    a = ap.parse_args()
    spec = load()
    groups, mutants = spec["groups"], spec["mutants"]
    if a.list:
        for g, gd in groups.items():
            print(f"{g} ({gd['kind']}, {gd.get('harness', 'e2e')}): {gd.get('note', '')}")
            for m in mutants:
                if m["group"] == g:
                    print(f"  {m['id']}: {', '.join(m['targets'])}: {m['what']}")
        return 0
    if a.build:
        if not (a.scratch and a.out):
            ap.error("--build needs --scratch and --out")
        return build(groups[a.build], a.build, Path(a.scratch), Path(a.out))
    revert_bins = dict(x.split("=", 1) for x in a.revert)
    chosen = a.group or [g for g, gd in groups.items() if gd["kind"] in ("control", "fixture") or g in revert_bins]
    if any(groups[g]["kind"] != "revert" for g in chosen) and not a.tks:
        ap.error("--tks is needed for the control and fixture groups")
    report = {"groups": {}, "mutants": []}
    bad = 0
    for g in chosen:
        gd = groups[g]
        tks = revert_bins.get(g) if gd["kind"] == "revert" else a.tks
        if not tks:
            print(f"{g}: no binary (pass --revert {g}=BIN or build it with --build {g})")
            bad += 1
            continue
        tmp = Path(tempfile.mkdtemp(prefix=f"tks-mutants-{g}-", dir=a.tmp))
        print(f"{g}: temporary directory {tmp}", flush=True)
        ops = [op for m in mutants if m["group"] == g for op in m.get("ops", [])]
        root = harness_copy(tmp, ops, Path(a.harness_from) if a.harness_from else E2E)
        results: list = []
        rcs = {}
        for h in gd.get("harness", ["e2e"]):
            args = gd.get("args", {}).get(h, [])
            rc, res, log = run_harness(root, tks, h, args, tmp, a.timeout)
            rcs[h] = rc
            results += [{**r, "harness": h} for r in res]
            print(f"{g} {h}: exit {rc}, {len(res)} results, log {log}", flush=True)
        v = verdicts(results)
        failing = sorted(k for k, s in v.items() if s & {"fail", "known"})
        report["groups"][g] = {"exit": rcs, "results": len(results), "failing": failing}
        if gd["kind"] == "control":
            ok = all(rc == 0 for rc in rcs.values()) and not failing and results
            print(f"{g}: {'pass' if ok else 'FAIL'} ({len(results)} results, failing {failing})")
            bad += 0 if ok else 1
        for m in (m for m in mutants if m["group"] == g):
            missing = [t for t in m["targets"] if t not in v]
            alive = [t for t in m["targets"] if t in v and not (v[t] & {"fail", "known"})]
            state = "killed" if not alive and not missing else "SURVIVED" if alive else "NOT RUN"
            bad += state != "killed"
            det = {t: [r["detail"][:200] for r in results if r["id"] == t and r["verdict"] in ("fail", "known")][:1] for t in m["targets"]}
            report["mutants"].append({"id": m["id"], "group": g, "targets": m["targets"], "what": m["what"], "state": state,
                                      "alive": alive, "missing": missing, "detail": det})
            print(f"  {state:8} {m['id']}: {', '.join(m['targets'])}" + (f" (passes: {alive})" if alive else "")
                  + (f" (no result: {missing})" if missing else ""))
        collateral = sorted(set(failing) - {t for m in mutants if m["group"] == g for t in m["targets"]})
        report["groups"][g]["collateral"] = collateral
        if collateral and gd["kind"] != "control":
            print(f"  collateral failures: {collateral}")
        if not a.keep:
            shutil.rmtree(tmp, ignore_errors=True)
    if a.json:
        Path(a.json).write_text(json.dumps(report, indent=1))
    killed = sum(1 for m in report["mutants"] if m["state"] == "killed")
    print(f"mutants: {len(report['mutants'])} run, {killed} killed, {len(report['mutants']) - killed} not killed")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
