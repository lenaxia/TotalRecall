#!/usr/bin/env python3
"""Validate the TKS file / protocol / tool schemas and their examples. Exit 0 only when every check passes.

  python3 validate.py [-v] [--only PREFIX]

Layout (all paths relative to this file):
  schemas/<area>/<name>.schema.json      JSON Schema draft 2020-12; schema id = "<area>/<name>"
  examples/<area>/<name>/valid/*.json    must validate        (*.toml: parsed with the TOML subset TKS reads, then validated)
  examples/<area>/<name>/invalid/*.json  must NOT validate    (*.toml that does not parse counts as invalid)
  examples/<area>/<name>/invalid/*.jsonl one instance per line, each must fail (optional, for line protocols)

Checks
  1. every schema file is JSON, declares draft 2020-12, has "$id" = BASE + its path, and uses only the keywords the
     stdlib validator (tools/minischema.py, the one spec/validate.py uses) knows;
  2. every object schema with "properties" says "additionalProperties" explicitly; `true` (or a schema) needs "x-extensible"
     or "x-reason" so an open object is a decision, not an omission;
  3. every $ref resolves (relative to the referring file);
  4. every schema (except a "$defs"-only library marked "x-library": true) has >= 3 valid and >= 3 invalid examples; valid ones pass, invalid ones fail;
  5. cross-check: when jsonschema (3.2 here, draft 7) is importable, every example is also checked with Draft7Validator on
     schemas that avoid 2020-only keywords; a disagreement is reported (not counted as a failure, the stdlib validator is the
     reference) unless --strict.

Prints one table row per schema: schema, valid ok/total, invalid ok/total, cross-check, verdict.
"""
from __future__ import annotations

import json
import posixpath
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCHEMAS = HERE / "schemas"
EXAMPLES = HERE / "examples"
BASE = "https://schemas.tks.invalid/v1/"
DRAFT = "https://json-schema.org/draft/2020-12/schema"
sys.path.insert(0, str(HERE / "tools"))
from minischema import ANNOTATIONS, KNOWN, Registry, SchemaError, validate  # noqa: E402

VERBOSE = "-v" in sys.argv
STRICT = "--strict" in sys.argv
ONLY = sys.argv[sys.argv.index("--only") + 1] if "--only" in sys.argv else ""
ANN = set(ANNOTATIONS) | {"x-profiles", "x-source", "x-example", "x-format", "x-note"}
ONLY_2020 = {"dependentRequired", "prefixItems", "unevaluatedProperties", "unevaluatedItems", "$anchor", "$dynamicRef"}


# ------------------------------------------------------------------------------------------ TOML subset (tks-pull toml.rs)
class TomlError(ValueError):
    pass


_KEY = re.compile(r"[A-Za-z0-9_-]+")
_NUM = re.compile(r"[+-]?\d[\d_]*(\.\d[\d_]*)?([eE][+-]?\d+)?")


def _strip_comment(line: str) -> str:
    out, q, i = [], None, 0
    while i < len(line):
        c = line[i]
        if q:
            out.append(c)
            if c == "\\" and q == '"' and i + 1 < len(line):
                out.append(line[i + 1])
                i += 1
            elif c == q:
                q = None
        elif c in "\"'":
            q = c
            out.append(c)
        elif c == "#":
            break
        else:
            out.append(c)
        i += 1
    return "".join(out).rstrip()


def _balanced(s: str) -> bool:
    depth, q, i = 0, None, 0
    while i < len(s):
        c = s[i]
        if q:
            if c == "\\" and q == '"':
                i += 1
            elif c == q:
                q = None
        elif c in "\"'":
            q = c
        elif c in "[{":
            depth += 1
        elif c in "]}":
            depth -= 1
        i += 1
    return depth <= 0


def _value(s: str, i: int):
    while i < len(s) and s[i] in " \t":
        i += 1
    if i >= len(s):
        raise TomlError("missing value")
    c = s[i]
    if c == '"':
        j = i + 1
        while j < len(s) and s[j] != '"':
            j += 2 if s[j] == "\\" else 1
        if j >= len(s):
            raise TomlError("unterminated string")
        return json.loads(s[i:j + 1]), j + 1
    if c == "'":
        j = s.find("'", i + 1)
        if j < 0:
            raise TomlError("unterminated string")
        return s[i + 1:j], j + 1
    if c == "[":
        out, i = [], i + 1
        while True:
            while i < len(s) and s[i] in " \t,":
                i += 1
            if i < len(s) and s[i] == "]":
                return out, i + 1
            v, i = _value(s, i)
            out.append(v)
    if c == "{":
        out, i = {}, i + 1
        while True:
            while i < len(s) and s[i] in " \t,":
                i += 1
            if i < len(s) and s[i] == "}":
                return out, i + 1
            m = _KEY.match(s, i)
            if not m:
                raise TomlError("bad inline table")
            i = m.end()
            while i < len(s) and s[i] in " \t":
                i += 1
            if i >= len(s) or s[i] != "=":
                raise TomlError("bad inline table")
            v, i = _value(s, i + 1)
            out[m.group(0)] = v
    for word, val in (("true", True), ("false", False)):
        if s.startswith(word, i):
            return val, i + len(word)
    m = _NUM.match(s, i)
    if m:
        t = m.group(0).replace("_", "")
        return (float(t) if m.group(1) or m.group(2) else int(t)), m.end()
    raise TomlError(f"unsupported value: {s[i:i + 30]}")


def toml_loads(text: str) -> dict:
    root: dict = {}
    cur = root
    lines = text.splitlines()
    i = 0
    while i < len(lines):
        line = _strip_comment(lines[i]).strip()
        i += 1
        if not line:
            continue
        if line.startswith("["):
            if line.startswith("[["):
                raise TomlError("arrays of tables are not supported")
            if not line.endswith("]"):
                raise TomlError(f"bad table header: {line}")
            cur = root
            for part in line[1:-1].strip().split("."):
                part = part.strip()
                if not _KEY.fullmatch(part):
                    raise TomlError(f"bad table name: {line}")
                cur = cur.setdefault(part, {})
                if not isinstance(cur, dict):
                    raise TomlError(f"{part} is not a table")
            continue
        m = _KEY.match(line)
        if not m or not line[m.end():].lstrip().startswith("="):
            raise TomlError(f"expected key = value: {line[:40]}")
        rest = line[m.end():].lstrip()[1:].strip()
        while not _balanced(rest) and i < len(lines):
            rest += " " + _strip_comment(lines[i]).strip()
            i += 1
        v, j = _value(rest, 0)
        if rest[j:].strip():
            raise TomlError(f"trailing text after value: {rest[j:][:30]}")
        if m.group(0) in cur:
            raise TomlError(f"duplicate key {m.group(0)}")     # as tks-pull toml.rs refuses it
        cur[m.group(0)] = v
    return root


# ------------------------------------------------------------------------------------------ registry with relative $refs
class RelRegistry(Registry):
    """$ref resolved relative to the referring schema's path (standard URI semantics, files under schemas/)."""

    def resolve(self, ref: str, current: str):
        file, _, frag = ref.partition("#")
        if file.startswith(BASE):
            file = file[len(BASE):]
        fname = posixpath.normpath(posixpath.join(posixpath.dirname(current), file)) if file else current
        return super().resolve(f"{fname}#{frag}" if frag else fname, current)


def lint(node, where: str, name: str, problems: list, refs: list):
    if isinstance(node, dict):
        for k in node:
            if k in ("properties", "$defs"):
                continue
            if k not in KNOWN and k not in ANN and not k.startswith("x-"):
                problems.append(f"{name}{where}: unknown keyword {k!r}")
        if "$ref" in node:
            refs.append((node["$ref"], where))
        if "properties" in node:
            ap = node.get("additionalProperties", None)
            if ap is None:
                problems.append(f"{name}{where}: object without explicit additionalProperties")
            elif ap is not False and not (node.get("x-extensible") or node.get("x-reason")):
                problems.append(f"{name}{where}: open object needs x-extensible or x-reason")
        for k, v in node.items():
            if k in ("properties", "$defs"):
                for kk, vv in v.items():
                    lint(vv, f"{where}/{k}/{kk}", name, problems, refs)
            elif k not in ("enum", "const", "examples", "default", "required"):
                lint(v, f"{where}/{k}", name, problems, refs)
    elif isinstance(node, list):
        for i, x in enumerate(node):
            lint(x, f"{where}/{i}", name, problems, refs)


def uses_2020_only(node) -> bool:
    if isinstance(node, dict):
        return any(k in ONLY_2020 for k in node) or any(uses_2020_only(v) for v in node.values())
    if isinstance(node, list):
        return any(uses_2020_only(x) for x in node)
    return False


def load_examples(d: Path, expect_valid: bool):
    """-> [(label, instance | TomlError)]"""
    out = []
    if not d.is_dir():
        return out
    for p in sorted(d.iterdir()):
        if p.suffix == ".json":
            out.append((p.name, json.loads(p.read_text())))
        elif p.suffix == ".jsonl":
            for n, line in enumerate(p.read_text().splitlines(), 1):
                if line.strip():
                    out.append((f"{p.name}:{n}", json.loads(line)))
        elif p.suffix == ".toml":
            try:
                out.append((p.name, toml_loads(p.read_text())))
            except TomlError as e:
                out.append((p.name, e))
    return out


def draft7(store: dict):
    try:
        import jsonschema  # noqa: F401
        from jsonschema import Draft7Validator, RefResolver
    except Exception:  # noqa: BLE001
        return None

    def check(name: str, inst) -> bool:
        sch = store[BASE + name]
        res = RefResolver(base_uri=BASE + name, referrer=sch, store=store)
        return not any(True for _ in Draft7Validator(sch, resolver=res).iter_errors(inst))

    return check


def main() -> int:
    files = sorted(SCHEMAS.rglob("*.schema.json"))
    names = [str(p.relative_to(SCHEMAS))[: -len(".schema.json")] for p in files]
    reg = RelRegistry(SCHEMAS)
    store, problems = {}, []
    for p, n in zip(files, names):
        try:
            doc = json.loads(p.read_text())
        except ValueError as e:
            problems.append(f"{n}: not JSON ({e})")
            continue
        if doc.get("$schema") != DRAFT:
            problems.append(f"{n}: $schema must be {DRAFT}")
        if doc.get("$id") != BASE + n + ".schema.json":
            problems.append(f"{n}: $id must be {BASE}{n}.schema.json")
        refs: list = []
        lint(doc, "", n, problems, refs)
        for ref, where in refs:
            try:
                reg.resolve(ref, n + ".schema.json")
            except SchemaError as e:
                problems.append(f"{n}{where}: {e}")
        store[BASE + n + ".schema.json"] = doc
    xcheck = draft7(store)
    rows, failed = [], 0
    for n in names:
        if ONLY and not n.startswith(ONLY):
            continue
        fname = n + ".schema.json"
        if store.get(BASE + fname, {}).get("x-library"):
            rows.append((n, {"valid": (0, 0), "invalid": (0, 0)}, "-", "library"))
            continue
        ex = EXAMPLES / n
        res = {}
        disagree = []
        for kind, want in (("valid", True), ("invalid", False)):
            items = load_examples(ex / kind, want)
            ok = 0
            for label, inst in items:
                if isinstance(inst, TomlError):
                    passed = False
                    if want and VERBOSE:
                        print(f"  {n} {kind}/{label}: TOML error {inst}")
                else:
                    try:
                        errs = validate(inst, reg.load(fname), reg, fname)
                    except SchemaError as e:
                        problems.append(f"{n}: {e}")
                        errs = [("", str(e))]
                    passed = not errs
                    if VERBOSE and passed != want:
                        print(f"  {n} {kind}/{label}: {'unexpectedly valid' if passed else errs[:3]}")
                    if xcheck and not uses_2020_only(store.get(BASE + fname, {})):
                        try:
                            if xcheck(fname, inst) != passed:
                                disagree.append(f"{kind}/{label}")
                        except Exception as e:  # noqa: BLE001
                            disagree.append(f"{kind}/{label} ({type(e).__name__})")
                ok += passed == want
            res[kind] = (ok, len(items))
        enough = res["valid"][1] >= 3 and res["invalid"][1] >= 3
        good = enough and res["valid"][0] == res["valid"][1] and res["invalid"][0] == res["invalid"][1]
        if STRICT and disagree:
            good = False
        failed += not good
        xc = "n/a" if not xcheck else ("agree" if not disagree else f"DIFF {len(disagree)}")
        if disagree and VERBOSE:
            print(f"  {n} draft7 disagrees on {disagree}")
        rows.append((n, res, xc, "ok" if good else ("FEW EXAMPLES" if not enough else "FAIL")))
    w = max([len(r[0]) for r in rows] + [6])
    print(f"{'schema':<{w}}  {'valid':>7}  {'invalid':>7}  {'draft7':>8}  verdict")
    for n, res, xc, v in rows:
        print(f"{n:<{w}}  {res['valid'][0]:>3}/{res['valid'][1]:<3}  {res['invalid'][0]:>3}/{res['invalid'][1]:<3}  {xc:>8}  {v}")
    nv = sum(r[1]["valid"][1] for r in rows)
    ni = sum(r[1]["invalid"][1] for r in rows)
    print(f"\n{len(rows)} schemas, {nv} valid and {ni} invalid examples; {failed} schema(s) failed; {len(problems)} lint problem(s)")
    for p in problems:
        print("LINT:", p)
    return 0 if failed == 0 and not problems else 1


if __name__ == "__main__":
    sys.exit(main())
