#!/usr/bin/env python3
"""Area `api`: check the schemas against what the code really answered (conformance/cases/l1.session+r2.jsonl,
l1.scale_session+r2.jsonl, http.exchange+r2.jsonl), and the existing spec against the same recordings.

  /usr/bin/python3 tools/check_api_recorded.py [--repo REPO_ROOT] [--json out.json]

Per operation:
  results   every recorded result validates against schemas/api/ops/<op>.response.schema.json (a result the harness reduced to a
            digest {sha256, bytes, keys} is skipped and counted);
  requests  every recorded request that succeeded validates against <op>.request.schema.json, and every request the code refused
            with INVALID_REQUEST fails it (the harness's placeholders {"$doc"|"$ref"|"$step": ...} are replaced by a string first,
            and the idempotency key the harness adds to a mutating call is added);
  spec      the same results against spec/schemas/<Result>.json and the requests against <Request>.json (spec/tools/minischema.py),
            the Result / Request names taken from spec/openapi.yaml.
Errors of http.exchange are checked against http/reply.schema.json.
"""
from __future__ import annotations

import json
import os
import re
import sys
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE.parent))
import api_spec as S  # noqa: E402
from minischema import Registry, SchemaError, validate  # noqa: E402

if "--repo" in sys.argv:
    S.REPO = os.path.expanduser(sys.argv[sys.argv.index("--repo") + 1])
REPO = S.REPO
ROOT = HERE.parent
BASE = "https://schemas.tks.invalid/v1/"


class RelRegistry(Registry):
    def resolve(self, ref, current):
        import posixpath
        file, _, frag = ref.partition("#")
        if file.startswith(BASE):
            file = file[len(BASE):]
        fname = posixpath.normpath(posixpath.join(posixpath.dirname(current), file)) if file else current
        return super().resolve(f"{fname}#{frag}" if frag else fname, current)


OURS = RelRegistry(ROOT / "schemas")


def load_calls():
    out = {}
    for fn in ("l1.session+r2.jsonl", "l1.scale_session+r2.jsonl"):
        for line in open(os.path.join(REPO, "conformance/cases", fn)):
            d = json.loads(line)
            ins = d.get("input", {}).get("calls", [])
            res = d.get("expected", {}).get("result")
            if not isinstance(res, dict):
                continue
            for i, call in enumerate(res.get("calls", [])):
                c = ins[i] if i < len(ins) else {}
                out.setdefault(call["op"], []).append(dict(case=d["id"], call=c, result=call.get("result"), error=call.get("error")))
    return out


PLACED = {"cursor": "o1", "index": []}


def unplace(v, key=""):
    """The harness's references to earlier results ({"$doc"|"$ref"|"$step": ...}) -> a value of the kind the dispatcher saw: a
    document id, a cursor, an empty pack index, else a string id."""
    if isinstance(v, dict):
        if len(v) <= 2 and any(k in v for k in ("$doc", "$ref", "$step")):
            if "$doc" in v:
                return "doc_" + "0" * 24
            return PLACED.get(key, "placeholder-" + "0" * 8)
        return {k: unplace(x, k) for k, x in v.items()}
    if isinstance(v, list):
        return [unplace(x, key) for x in v]
    return v


# recorded results that disagree with the code on purpose (each is a row of notes/api-mismatches.md)
KNOWN = {("workspace.capabilities", "/implementation"): "API-R1: recorded by the Python reference (tks-python-poc)"}


def is_digest(v):
    """A result the harness pinned by its digest ({sha256, bytes, keys?}) instead of recording it."""
    return isinstance(v, dict) and "sha256" in v and "bytes" in v


def errs(inst, reg, name):
    try:
        return validate(inst, reg.load(name), reg, name)
    except SchemaError as e:
        return [("schema", str(e))]


def spec_names():
    oa = open(os.path.join(REPO, "spec/openapi.yaml")).read()
    out = {}
    for m in re.finditer(r"^  /v1/([a-z_.]+):\n(.*?)(?=^  /v1/|\Z)", oa, re.S | re.M):
        blk = m.group(2)
        req = re.search(r"requestBody:.*?\$ref: schemas/(\w+)\.json", blk, re.S)
        res = re.search(r"'200':.*?\$ref: schemas/(\w+)\.json", blk, re.S)
        out[m.group(1)] = (req.group(1) if req else None, res.group(1) if res else None)
    return out


def main():
    ops = S.extract_ops(REPO)
    calls = load_calls()
    import importlib.util
    spec_mod = importlib.util.spec_from_file_location("spec_minischema", os.path.join(REPO, "spec/tools/minischema.py"))
    spec_ms = importlib.util.module_from_spec(spec_mod)
    spec_mod.loader.exec_module(spec_ms)
    spec_reg = spec_ms.Registry(os.path.join(REPO, "spec/schemas"))
    names = spec_names()
    report, tot = {}, Counter()
    for op in ops:
        n = op["name"]
        r = Counter()
        samples = {"res": Counter(), "req_ok": Counter(), "req_bad": Counter(), "spec_res": Counter(), "spec_req": Counter()}
        sp = names.get(n)
        for c in calls.get(n, []):
            res = c["result"]
            if res is not None:
                if is_digest(res):
                    r["digest"] += 1
                else:
                    r["res"] += 1
                    e = errs(res, OURS, f"api/ops/{n}.response.schema.json")
                    if e and any(op_k == n and path in str(e[0]) for (op_k, path) in KNOWN):
                        r["res_known"] += 1
                    elif e:
                        r["res_fail"] += 1
                        samples["res"][str(e[0])[:150]] += 1
                    if sp and sp[1]:
                        r["spec_res"] += 1
                        try:
                            e2 = spec_ms.validate(res, spec_reg.load(sp[1] + ".json"), spec_reg, sp[1] + ".json")
                        except spec_ms.SchemaError as x:
                            e2 = [("schema", str(x))]
                        if e2:
                            r["spec_res_fail"] += 1
                            samples["spec_res"][str(e2[0])[:150]] += 1
            args = c["call"].get("args")
            if args is None:
                args = {}
            args = unplace(args)
            if op["mutating"] and isinstance(args, dict) and "idempotency_key" not in args and not c["call"].get("no_key"):
                args["idempotency_key"] = "conf-0000"
            refused = (c["error"] or {}).get("code") == "INVALID_REQUEST"
            e = errs(args, OURS, f"api/ops/{n}.request.schema.json")
            if refused:
                r["req_refused"] += 1
                if not e:
                    r["req_refused_but_valid"] += 1
                    samples["req_bad"][json.dumps(c["error"]) + " " + json.dumps(args)[:140]] += 1
            else:
                r["req"] += 1
                if e:
                    r["req_fail"] += 1
                    samples["req_ok"][str(e[0])[:150]] += 1
                if sp and sp[0] and not c["error"]:
                    r["spec_req"] += 1
                    try:
                        e2 = spec_ms.validate(args, spec_reg.load(sp[0] + ".json"), spec_reg, sp[0] + ".json")
                    except spec_ms.SchemaError as x:
                        e2 = [("schema", str(x))]
                    if e2:
                        r["spec_req_fail"] += 1
                        samples["spec_req"][str(e2[0])[:150]] += 1
        tot.update(r)
        report[n] = {"counts": dict(r), "samples": {k: v.most_common(3) for k, v in samples.items() if v}}
    # http.exchange
    hx = Counter()
    for line in open(os.path.join(REPO, "conformance/cases/http.exchange+r2.jsonl")):
        d = json.loads(line)
        for rep in d["expected"]["result"]:
            hx["replies"] += 1
            if errs(rep, OURS, "api/http/reply.schema.json"):
                hx["fail"] += 1
            if rep["status"] != 200:
                hx["errors"] += 1
                if set(rep["body"]) == {"code", "details", "retryable"}:
                    hx["projected"] += 1
    report["_http.exchange"] = dict(hx)
    report["_total"] = dict(tot)
    if "--json" in sys.argv:
        Path(sys.argv[sys.argv.index("--json") + 1]).write_text(json.dumps(report, indent=1))
    w = max(len(o["name"]) for o in ops)
    print(f"{'operation':<{w}}  results(fail/n) digest  requests ok(fail/n)  refused-but-valid  spec-results(fail/n)  spec-requests(fail/n)")
    for op in ops:
        c = report[op["name"]]["counts"]
        print(f"{op['name']:<{w}}  {c.get('res_fail', 0):>3}/{c.get('res', 0):<4} {c.get('digest', 0):>5}  {c.get('req_fail', 0):>4}/{c.get('req', 0):<4}"
              f"  {c.get('req_refused_but_valid', 0):>3}/{c.get('req_refused', 0):<4}  {c.get('spec_res_fail', 0):>4}/{c.get('spec_res', 0):<4}"
              f"  {c.get('spec_req_fail', 0):>4}/{c.get('spec_req', 0):<4}")
    print("total", dict(tot))
    print("http.exchange", dict(hx))
    bad = tot.get("res_fail", 0) + tot.get("req_fail", 0) + hx.get("fail", 0)
    return 0 if bad == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
