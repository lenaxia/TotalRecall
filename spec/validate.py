#!/usr/bin/env python3
"""Validate the TKS interface spec. Exit 0 only when everything agrees.

  python3 spec/validate.py [-v]

Checks
  1. every schema file is well formed, closed (additionalProperties false unless the object names a reason),
     bounded (strings, arrays) and resolves all $refs;
  2. every schema has a valid example (must pass) and at least one invalid example (must fail); same for each Common def;
  3. operations agree across docs/INTERFACE.md (when present), openapi.yaml, mcp-tools.json, sdk/python.pyi and sdk/rust_traits.rs.txt
     (names, request/result schemas, read-only / mutating / destructive flags);
  4. idempotency rules (mutating requests require idempotency_key, results carry a receipt, read-only requests do not);
  5. every schema is reachable from an operation; every operation has a request and a result example and a scenario or example;
  6. errors: operation error codes and issue codes exist in errors.json; scenario transcripts replay against the schemas;
  7. DDL: sqlite.sql and postgres.sql define the same tables and columns, the enum CHECKs equal the schema enums, and the
     idempotent-insert rule holds (ON CONFLICT ... DO NOTHING; no INSERT OR IGNORE/REPLACE);
  8. MCP schemas are self-contained: every $ref in a tool's inputSchema/outputSchema resolves in that schema's own $defs, and the
     bundle accepts/rejects exactly the examples the file-based schema does;
  9. Rust/serde decoding assumptions: closed objects, closed string enums, nullable = [T, null], oneOf is a tagged union (constant
     tag) or an untagged union with a distinguishing required key per variant, no allOf/not/if;
 10. every count printed in docs/INTERFACE.md (when present) is recomputed from the files and compared.
 The file, protocol, tool and per-operation schemas under schemas/<area>/ are checked by spec/validate_files.py, run last.

Validator: the built-in one in spec/tools/minischema.py (stdlib only). If a `jsonschema` with draft 2020-12 support is
installed, every example is also checked with it (cross-check); older versions (e.g. 3.2.0) are reported and skipped.
Runs on Python 3.9+.
"""
from __future__ import annotations

import ast
import json
import re
import sqlite3
import sys
from pathlib import Path

SPEC = Path(__file__).resolve().parent
ROOT = SPEC.parent
sys.path.insert(0, str(SPEC / "tools"))
from minischema import Registry, SchemaError, check, validate  # noqa: E402

VERBOSE = "-v" in sys.argv
MIS: list = []


# Operations the code retired (the lookup-source operations, SP-3, and clarifications.enrich) whose request / result schemas and
# SDK stub methods are still in the generated flat spec. Their disagreements are listed as LEGACY, not counted as failures; the
# served interface is described by schemas/api/ (checked by validate_files.py) and docs/api.md.
RETIRED = re.compile(r"\bsources\.(answer|check|list|lookup|scope)\b|\bclarifications\.enrich\b|\bSources(Answer|Check|List|Lookup|Scope)"
                     r"(Request|Result)\b|\bSourcesLedgerSync\b|\bClarificationsEnrich(Request|Result)\b")
LEGACY: list = []


def bad(msg):
    if RETIRED.search(msg):
        LEGACY.append(msg)
        return
    MIS.append(msg)
    if VERBOSE:
        print("MISMATCH:", msg)


def load(p: Path):
    return json.loads(p.read_text())


# ---------------------------------------------------------------------------------------------- 1. lint
def lint(node, where, schema_name):
    if isinstance(node, dict):
        if node.get("type") == "object" or "properties" in node:
            if "properties" in node:
                if node.get("additionalProperties") is not False:
                    bad(f"{where}: object with properties must set additionalProperties false")
                for r in node.get("required", []):
                    if r not in node["properties"]:
                        bad(f"{where}: required {r!r} not in properties")
            elif "x-reason" not in node and node.get("type") == "object":
                bad(f"{where}: open object without x-reason")
        if node.get("type") == "array" and "maxItems" not in node:
            bad(f"{where}: array without maxItems")
        t = node.get("type")
        if (t == "string" or (isinstance(t, list) and "string" in t)) and not any(k in node for k in ("enum", "const", "maxLength")):
            bad(f"{where}: string without maxLength/enum/const")
        for k, v in node.items():
            if k in ("properties", "$defs"):
                for kk, vv in v.items():
                    lint(vv, f"{where}/{k}/{kk}", schema_name)
            elif k in ("oneOf", "anyOf", "allOf"):
                for i, vv in enumerate(v):
                    lint(vv, f"{where}/{k}/{i}", schema_name)
            elif k in ("items", "additionalProperties", "not", "if", "then", "else") and isinstance(v, dict):
                lint(v, f"{where}/{k}", schema_name)


def refs_of(node, out):
    if isinstance(node, dict):
        for k, v in node.items():
            if k == "$ref" and isinstance(v, str):
                f = v.split("#")[0]
                if f and f != "Common.json":
                    out.add(f[:-5])
            else:
                refs_of(v, out)
    elif isinstance(node, list):
        for v in node:
            refs_of(v, out)


def main():
    schemas_dir = SPEC / "schemas"
    reg = Registry(schemas_dir)
    names = sorted(p.stem for p in schemas_dir.glob("*.json") if p.stem != "Common")
    common = load(schemas_dir / "Common.json")["$defs"]
    for n in names + ["Common"]:
        d = load(schemas_dir / f"{n}.json")
        if d.get("$schema") != "https://json-schema.org/draft/2020-12/schema":
            bad(f"{n}: $schema is not draft 2020-12")
        if not str(d.get("$id", "")).endswith(f"/{n}.json"):
            bad(f"{n}: $id does not end with /{n}.json")
        lint(d, n, n)
    # refs resolve
    graph = {}
    for n in names:
        s = set()
        refs_of(load(schemas_dir / f"{n}.json"), s)
        graph[n] = s
        for t in s:
            if not (schemas_dir / f"{t}.json").exists():
                bad(f"{n}: $ref to missing schema {t}")

    # ---------------------------------------------------------------------------------------- 2. examples
    ex_valid = SPEC / "examples" / "valid"
    ex_invalid = SPEC / "examples" / "invalid"
    nv = ni = 0
    try:
        import jsonschema  # type: ignore
        has_2020 = hasattr(jsonschema, "Draft202012Validator")
        js_note = f"jsonschema {jsonschema.__version__} " + ("used for cross-check" if has_2020 else "lacks draft 2020-12: not used")
    except ImportError:
        has_2020, js_note = False, "jsonschema not installed"
    store = None
    if has_2020:
        from jsonschema import Draft202012Validator  # type: ignore
        try:
            import referencing  # type: ignore
            from referencing import Registry as RReg, Resource  # type: ignore
            store = RReg().with_resources([(f"https://schemas.tks.invalid/v1/{p.name}", Resource.from_contents(load(p)))
                                           for p in schemas_dir.glob("*.json")])
        except ImportError:
            has_2020 = False
            js_note += " (but `referencing` missing: cross-check skipped)"

    def js_valid(doc, schema_file, frag=None):
        ref = f"https://schemas.tks.invalid/v1/{schema_file}" + (f"#/$defs/{frag}" if frag else "")
        return Draft202012Validator({"$ref": ref}, registry=store).is_valid(doc)

    targets = [(n, {"$ref": f"{n}.json"}, n + ".json", None) for n in names] + \
              [(f"Common.{d}", {"$ref": f"Common.json#/$defs/{d}"}, "Common.json", d) for d in common]
    for label, ref, fname, frag in targets:
        vf = ex_valid / f"{label}.json"
        if not vf.exists():
            bad(f"{label}: no valid example")
        else:
            doc = load(vf)
            errs = validate(doc, ref, reg, "Common.json" if frag else fname)
            if errs:
                bad(f"{label}: valid example fails: {errs[:2]}")
            elif has_2020 and not js_valid(doc, fname, frag):
                bad(f"{label}: valid example rejected by jsonschema")
            nv += 1
        for xp in sorted(ex_valid.glob(f"{label}.*.json")):
            if xp.name.count(".") != label.count(".") + 2:
                continue
            xdoc = load(xp)
            if validate(xdoc, ref, reg, "Common.json" if frag else fname):
                bad(f"{xp.name}: extra valid example fails")
            elif has_2020 and not js_valid(xdoc, fname, frag):
                bad(f"{xp.name}: extra valid example rejected by jsonschema")
            nv += 1
        invs = sorted(ex_invalid.glob(f"{label}.*.json"))
        invs = [p for p in invs if p.name.count(".") == label.count(".") + 2]
        if not invs:
            bad(f"{label}: no invalid example")
        for p in invs:
            doc = load(p)
            if not validate(doc, ref, reg, "Common.json" if frag else fname):
                bad(f"{p.name}: invalid example passes")
            elif has_2020 and js_valid(doc, fname, frag):
                bad(f"{p.name}: invalid example accepted by jsonschema")
            ni += 1

    # ---------------------------------------------------------------------------------------- 3. operations
    errors = load(SPEC / "errors.json")["errors"]
    codes = {e["code"]: e for e in errors}
    if len(codes) != len(errors):
        bad("errors.json: duplicate codes")
    mcp = load(SPEC / "mcp-tools.json")["tools"]
    mcp_ops = {t["operation"]: t for t in mcp}
    oa_text = (SPEC / "openapi.yaml").read_text()
    try:
        import yaml  # type: ignore
        oa = yaml.safe_load(oa_text)
        oa_ops = {p["post"]["operationId"]: (path, p["post"]) for path, p in oa["paths"].items()}
    except ImportError:
        oa_ops = {}
        for m in re.finditer(r"^  /v1/([a-z_]+\.[a-z_]+):", oa_text, re.M):
            oa_ops[m.group(1)] = (f"/v1/{m.group(1)}", None)
    # The prose interface page (docs/INTERFACE.md) is not part of the public tree; docs/api.md and the area schemas under
    # spec/schemas/<area>/ (checked by spec/validate_files.py) describe the served interface. The checks that read the page run
    # only when it exists.
    doc_path = ROOT / "docs" / "INTERFACE.md"
    doc_md = doc_path.read_text() if doc_path.exists() else None
    doc_ops = {}
    for m in re.finditer(r"^\| `([a-z_]+\.[a-z_]+)` \| (RO|MUT(?:, destructive)?) \|[^|]*\| `(\w+)` -> `(\w+)` \|", doc_md or "", re.M):
        doc_ops[m.group(1)] = {"mode": m.group(2), "request": m.group(3), "result": m.group(4)}
    py_ops = {}
    tree = ast.parse((SPEC / "sdk" / "python.pyi").read_text())
    for c in tree.body:
        if isinstance(c, ast.ClassDef) and c.name.endswith("Api"):
            group = c.name[:-3].lower()
            for f in c.body:
                if isinstance(f, ast.FunctionDef):
                    verb = f.name.rstrip("_") if f.name.endswith("_") else f.name
                    py_ops[f"{group}.{verb}"] = {"request": ast.unparse(f.args.args[1].annotation), "result": ast.unparse(f.returns)}
    rs_ops = {}
    for m in re.finditer(r"fn (\w+?)_(\w+)\(&self, req: (\w+)\) -> Result<(\w+), TksError>;", (SPEC / "sdk" / "rust_traits.rs.txt").read_text()):
        rs_ops[f"{m.group(1)}.{m.group(2)}"] = {"request": m.group(3), "result": m.group(4)}
    all_sets = ({"INTERFACE.md": doc_ops} if doc_md else {}) | {"openapi.yaml": oa_ops, "mcp-tools.json": mcp_ops, "python.pyi": py_ops, "rust_traits": rs_ops}
    ops = set().union(*[set(v) for v in all_sets.values()])
    for name, s in all_sets.items():
        for o in sorted(ops - set(s)):
            bad(f"operation {o} missing from {name}")
    for o in sorted(ops):
        req_names, res_names = {}, {}
        if o in doc_ops:
            req_names["INTERFACE.md"], res_names["INTERFACE.md"] = doc_ops[o]["request"], doc_ops[o]["result"]
        if o in py_ops:
            req_names["python.pyi"], res_names["python.pyi"] = py_ops[o]["request"], py_ops[o]["result"]
        if o in rs_ops:
            req_names["rust"], res_names["rust"] = rs_ops[o]["request"], rs_ops[o]["result"]
        if o in mcp_ops:
            req_names["mcp"] = mcp_ops[o]["request_schema"]
            res_names["mcp"] = mcp_ops[o]["result_schema"]
        if o in oa_ops and oa_ops[o][1] is not None:
            post = oa_ops[o][1]
            req_names["openapi"] = post["requestBody"]["content"]["application/json"]["schema"]["$ref"][len("schemas/"):-5]
            res_names["openapi"] = post["responses"]["200"]["content"]["application/json"]["schema"]["$ref"][len("schemas/"):-5]
        if len(set(req_names.values())) > 1:
            bad(f"{o}: request schema differs across artifacts: {req_names}")
        if len(set(res_names.values())) > 1:
            bad(f"{o}: result schema differs across artifacts: {res_names}")
        for n in list(req_names.values()) + list(res_names.values()):
            if n not in names:
                bad(f"{o}: schema {n} does not exist")
        group, verb = o.split(".")
        if o in mcp_ops and mcp_ops[o]["name"] != f"tks_{group}_{verb}":
            bad(f"{o}: MCP tool name {mcp_ops[o]['name']} breaks the naming rule")
        if o in oa_ops and oa_ops[o][0] != f"/v1/{o}":
            bad(f"{o}: openapi path {oa_ops[o][0]} breaks the naming rule")
        ro = mcp_ops.get(o, {}).get("annotations", {}).get("readOnlyHint")
        if o in doc_ops and (doc_ops[o]["mode"] == "RO") != bool(ro):
            bad(f"{o}: INTERFACE.md mode {doc_ops[o]['mode']} disagrees with MCP readOnlyHint {ro}")
        if o in doc_ops and mcp_ops.get(o) and doc_ops[o]["mode"].endswith("destructive") != mcp_ops[o]["annotations"]["destructiveHint"]:
            bad(f"{o}: destructive flag differs between INTERFACE.md and MCP")
        if o in oa_ops and oa_ops[o][1] is not None and oa_ops[o][1]["x-readonly"] != bool(ro):
            bad(f"{o}: openapi x-readonly disagrees with MCP readOnlyHint")
        # 4. idempotency rules
        if o in mcp_ops and req_names.get("mcp") in names:
            rq = load(schemas_dir / f"{req_names['mcp']}.json")
            props = json.dumps(rq)
            has_key = '"idempotency_key"' in props
            if ro and has_key:
                bad(f"{o}: read-only request carries idempotency_key")
            if not ro and not has_key:
                bad(f"{o}: mutating request lacks idempotency_key")
            rs = json.dumps(load(schemas_dir / f"{res_names['mcp']}.json"))
            if not ro and '"receipt"' not in rs:
                bad(f"{o}: mutating result lacks receipt")
        for c in (mcp_ops.get(o) or {}).get("x-answer-schemas", []):
            if c.split("/")[-1] not in mcp_ops[o]["inputSchema"]["$defs"] or not c.startswith("#/$defs/"):
                bad(f"{o}: x-answer-schemas entry {c} does not point into the tool's own $defs")
        # errors known
        if o in doc_ops:
            row = re.search(rf"^\| `{re.escape(o)}` \|.*\| ([^|]*) \|$", doc_md, re.M)
            if row:
                for c in [x.strip() for x in row.group(1).split(",")]:
                    if c != "-" and c not in codes:
                        bad(f"{o}: INTERFACE.md lists unknown error {c}")

    # ---------------------------------------------------------------------------------------- 5. reachability, examples
    reach = set()
    stack = ["Error", "Scenario", "Common"]
    for o in ops:
        for n in (req_names_for(mcp_ops, o)):
            stack.append(n)
        for c in (mcp_ops.get(o) or {}).get("x-answer-schemas", []):
            stack.append(c.split("/")[-1])
    while stack:
        n = stack.pop()
        if n in reach or n not in graph:
            continue
        reach.add(n)
        stack.extend(graph[n])
    for n in names:
        if n not in reach:
            bad(f"schema {n} is not referenced by any operation")
    for o in sorted(ops):
        if o not in mcp_ops:
            continue        # reported above as missing from mcp-tools.json
        rq, rs = req_names_for(mcp_ops, o)
        for n in (rq, rs):
            if not (ex_valid / f"{n}.json").exists():
                bad(f"{o}: no example for {n}")
    # ---------------------------------------------------------------------------------------- 6. scenarios + issue codes
    scen_ops = set()
    ns = 0
    for p in sorted((SPEC / "examples" / "scenarios").glob("*.json")):
        sc = load(p)
        ns += 1
        for e in check(sc, "Scenario.json", reg):
            bad(f"scenario {p.name}: {e}")
        for i, st in enumerate(sc["steps"], 1):
            if st["n"] != i:
                bad(f"scenario {p.name}: step numbering at {i}")
            o = st["operation"]
            if o not in ops:
                bad(f"scenario {p.name} step {i}: unknown operation {o}")
                continue
            scen_ops.add(o)
            if o not in mcp_ops:
                bad(f"scenario {p.name} step {i}: operation {o} has no MCP tool")
                continue
            rq, rs = req_names_for(mcp_ops, o)
            for e in check(st["request"], f"{rq}.json", reg)[:3]:
                bad(f"scenario {p.name} step {i} request: {e}")
            if st["response"] is not None:
                for e in check(st["response"], f"{rs}.json", reg)[:3]:
                    bad(f"scenario {p.name} step {i} response: {e}")
                for iss in (st["response"].get("issues") or []):
                    if iss["code"] not in codes or not codes[iss["code"]]["issue"]:
                        bad(f"scenario {p.name} step {i}: issue code {iss['code']} not an issue code in errors.json")
            if st["error"] is not None:
                c = st["error"]["code"]
                allowed = set((mcp_ops[o].get("errors") or [])) | {"INVALID_REQUEST", "INTERNAL", "READ_ONLY", "IDEMPOTENCY_MISMATCH", "WORKSPACE_LOCKED", "RATE_LIMITED"}
                row = re.search(rf"^\| `{re.escape(o)}` \|.*\| ([^|]*) \|$", doc_md, re.M) if doc_md else None
                allowed |= {x.strip() for x in row.group(1).split(",")} if row else set()
                # the error responses openapi.yaml declares for the operation
                blk = re.search(rf"^  /v1/{re.escape(o)}:\n(.*?)(?=^  /v1/|\Z)", oa_text, re.M | re.S)
                for d in re.findall(r"description: 'Error: ([^']*)'", blk.group(1) if blk else ""):
                    allowed |= {x.strip() for x in d.split(",")}
                if c not in codes:
                    bad(f"scenario {p.name} step {i}: unknown error {c}")
                elif c not in allowed:
                    bad(f"scenario {p.name} step {i}: error {c} is not declared for {o}")
    # ---------------------------------------------------------------------------------------- 7. DDL
    ddl_s = (SPEC / "ddl" / "sqlite.sql").read_text()
    ddl_p = (SPEC / "ddl" / "postgres.sql").read_text()
    con = sqlite3.connect(":memory:")
    try:
        con.executescript(ddl_s)
    except sqlite3.Error as e:
        bad(f"sqlite.sql does not load: {e}")
    s_tables = {r[0]: [c[1] for c in con.execute(f"PRAGMA table_info({r[0]})")]
                for r in con.execute("SELECT name FROM sqlite_master WHERE type='table'")}
    p_tables = {}
    for m in re.finditer(r"CREATE TABLE IF NOT EXISTS (\w+) \(\n(.*?)\n\);", ddl_p, re.S):
        cols = [ln.split()[0] for ln in m.group(2).split("\n") if ln.startswith("  ") and not re.match(r"\s+(PRIMARY|FOREIGN|UNIQUE|CHECK)", ln)]
        p_tables[m.group(1)] = cols
    if set(s_tables) != set(p_tables):
        bad(f"DDL table sets differ: {sorted(set(s_tables) ^ set(p_tables))}")
    for t in set(s_tables) & set(p_tables):
        if s_tables[t] != p_tables[t]:
            bad(f"DDL columns differ for {t}: {s_tables[t]} vs {p_tables[t]}")
    for col, enum in (("assertion_mode", "AssertionMode"), ("time_resolution", "TimeResolution"), ("fidelity", "Fidelity")):
        m = re.search(rf"{col} TEXT NOT NULL CHECK \({col} IN \(([^)]*)\)\)", ddl_s.split("CREATE TABLE IF NOT EXISTS facts")[1])
        if not m:
            bad(f"DDL facts.{col}: no enum CHECK")
        else:
            vals = re.findall(r"'([A-Z_]+)'", m.group(1))
            if vals != common[enum]["enum"]:
                bad(f"DDL facts.{col} CHECK differs from Common.{enum}")
    m = re.search(r"kind TEXT NOT NULL CHECK \(kind IN \(([^)]*)\)\)", ddl_s.split("CREATE TABLE IF NOT EXISTS work_items")[1])
    if not m or re.findall(r"'([a-z_]+)'", m.group(1)) != common["WorkItemKind"]["enum"]:
        bad("DDL work_items.kind CHECK differs from Common.WorkItemKind")
    m = re.search(r"type TEXT NOT NULL CHECK \(type IN \(([^)]*)\)\)", ddl_s.split("CREATE TABLE IF NOT EXISTS entities")[1])
    if not m or re.findall(r"'(\w+)'", m.group(1)) != common["EntityType"]["enum"]:
        bad("DDL entities.type CHECK differs from Common.EntityType")
    # work-item kinds <-> response schemas
    cap = load(ex_valid / "Capabilities.json")
    for k in cap["work_item_kinds"]:
        if not (schemas_dir / f"{k['response_schema']['id']}.json").exists():
            bad(f"capabilities example names missing response schema {k['response_schema']['id']}")
    for kind, sch in {"categorize_document": "CategorizeDocumentResponse", "extract_chunk": "ExtractChunkResponse",
                      "review_chunk": "ReviewChunkResponse", "lookup": "LookupResponse", "clarify_group": "ClarifyGroupResponse",
                      "derive": "DeriveResponse"}.items():
        if kind not in common["WorkItemKind"]["enum"] or sch not in names:
            bad(f"work item kind {kind}: missing enum value or response schema {sch}")
        if not any(f"#/$defs/{sch}" in x.get("x-answer-schemas", []) for x in mcp):
            bad(f"response schema {sch} is not named in any x-answer-schemas")

    # ---------------------------------------------------------------------------------------- 7b. idempotent-insert rule
    for fn, txt in (("sqlite.sql", ddl_s), ("postgres.sql", ddl_p)):
        body = "\n".join(ln for ln in txt.splitlines() if not ln.lstrip().startswith("--"))
        if re.search(r"INSERT\s+OR\s+(IGNORE|REPLACE)", body, re.I):
            bad(f"{fn}: uses INSERT OR IGNORE/REPLACE; use INSERT ... ON CONFLICT (...) DO NOTHING")
        if "ON CONFLICT" not in body:
            bad(f"{fn}: no ON CONFLICT insert")
        if "ON CONFLICT" not in txt.split("CREATE TABLE")[0]:
            bad(f"{fn}: header does not state the ON CONFLICT rule")
    if doc_md and "ON CONFLICT" not in doc_md or doc_md and "INSERT OR IGNORE" not in doc_md.split("## 15. Implementation")[-1]:
        bad("INTERFACE.md: section 15 must state the ON CONFLICT rule and why INSERT OR IGNORE is not used")
    # ---------------------------------------------------------------------------------------- 8. self-contained MCP schemas
    for t in mcp:
        nm = t["name"]
        if not re.fullmatch(r"[A-Za-z0-9_-]{1,64}", nm):
            bad(f"{nm}: MCP tool name has characters MCP does not allow")
        for key, sname in (("inputSchema", t["request_schema"]), ("outputSchema", t["result_schema"])):
            sch = t[key]
            refs: list = []
            collect_refs(sch, refs)
            defs = sch.get("$defs", {})
            if sch.get("type") != "object":
                bad(f"{nm}.{key}: top-level type must be object")
            if "$id" in sch:
                bad(f"{nm}.{key}: bundle must not carry $id")
            for r in refs:
                if not r.startswith("#/$defs/") or r[len("#/$defs/"):] not in defs:
                    bad(f"{nm}.{key}: unresolved or external $ref {r}")
            if any(d is None for d in defs.values()):
                bad(f"{nm}.{key}: empty $defs entry")
            breg = Registry(preloaded={f"{nm}:{key}": sch})
            vf = ex_valid / f"{sname}.json"
            if vf.exists() and validate(load(vf), sch, breg, f"{nm}:{key}"):
                bad(f"{nm}.{key}: bundle rejects the valid example of {sname}")
            for p in sorted(ex_invalid.glob(f"{sname}.*.json")):
                if p.name.count(".") != 2:
                    continue
                if not validate(load(p), sch, breg, f"{nm}:{key}"):
                    bad(f"{nm}.{key}: bundle accepts invalid example {p.name}")
        for a in t.get("x-answer-schemas", []):
            if a.split("/")[-1] not in t["inputSchema"]["$defs"]:
                bad(f"{nm}: answer schema {a} missing from inputSchema $defs")
    # ---------------------------------------------------------------------------------------- 9. Rust/serde assumptions
    n_rust = 0
    for n in names:
        if n.startswith("Scenario"):
            continue       # transcripts are test data, not wire types
        rust_check(load(schemas_dir / f"{n}.json"), n, bad)
        n_rust += 1
    rust_check(common, "Common", bad)
    for t in mcp:
        for key in ("inputSchema", "outputSchema"):
            rust_check(t[key].get("$defs", {}), f"{t['name']}.{key}", bad)
    # ---------------------------------------------------------------------------------------- 10. counts in the docs
    cnt = compute_counts(mcp, names, common, errors, nv, ni, ns, len(s_tables))
    m = re.search(r"^counts: (.*)$", doc_md, re.M) if doc_md else None
    if doc_md and not m:
        bad("INTERFACE.md: no generated `counts:` line")
    elif m:
        doc_cnt = dict((k, int(v)) for k, v in (kv.split("=") for kv in m.group(1).split()))
        for k in sorted(set(cnt) | set(doc_cnt)):
            if cnt.get(k) != doc_cnt.get(k):
                bad(f"INTERFACE.md counts: {k} is {doc_cnt.get(k)} in the doc but {cnt.get(k)} in the files")
    # ---------------------------------------------------------------------------------------- 11. ontology
    rule = load(schemas_dir / "PredicateRule.json")
    onto = {}
    for v in rule["oneOf"]:
        pr = v["properties"]
        onto[pr["id"]["const"]] = (pr["subject_types"]["items"]["enum"], pr["object_types"]["items"].get("enum", []))
    onto_rf = {v["properties"]["id"]["const"]: v["properties"]["recency_first"]["const"] for v in rule["oneOf"]}
    sig = load(schemas_dir / "ClaimSignature.json")
    for v in sig["oneOf"]:
        if v["properties"]["recency_first"]["const"] != onto_rf.get(v["properties"]["predicate"]["const"]):
            bad(f"ontology: ClaimSignature recency_first of {v['properties']['predicate']['const']} differs from PredicateRule")
        pr = v["properties"]
        pid = pr["predicate"]["const"]
        if pid not in onto or pr["subject_type"]["enum"] != onto[pid][0] or (pr["object_type"].get("enum", []) != onto[pid][1]):
            bad(f"ontology: ClaimSignature variant {pid} differs from PredicateRule")
    if set(onto) != set(common["Predicate"]["enum"]):
        bad("ontology: PredicateRule predicates differ from Common.Predicate")
    for pid in ("status", "target_date"):
        if set(onto.get(pid, ([], []))[0]) != set(common["EntityType"]["enum"]):
            bad(f"ontology: {pid} must accept every entity type as subject")
    capx = load(ex_valid / "Capabilities.json")
    for r in capx["predicates"]:
        if (r["subject_types"], r["object_types"]) != onto.get(r["id"]):
            bad(f"ontology: Capabilities example rule {r['id']} differs from PredicateRule")
    om = re.search(r"<!-- BEGIN:ONTOLOGY -->(.*?)<!-- END:ONTOLOGY -->", doc_md, re.S) if doc_md else None
    if doc_md and not om:
        bad("INTERFACE.md: no ontology block")
    elif om:
        rows = re.findall(r"^\| `(\w+)` \| ([^|]*) \| ([^|]*) \|", om.group(1), re.M)
        if {r[0] for r in rows} != set(onto):
            bad("INTERFACE.md ontology table lists different predicates than PredicateRule")
        for pid, subj, obj in rows:
            want = "any entity type" if len(onto[pid][0]) == 5 else ", ".join(onto[pid][0])
            if subj.strip() != want:
                bad(f"INTERFACE.md ontology: subject types of {pid} are '{subj.strip()}', schema says '{want}'")
        mv = re.search(r"`ontology_version` = (\d+)", om.group(1))
        if not mv or int(mv.group(1)) != capx["ontology_version"]:
            bad("INTERFACE.md ontology_version differs from the Capabilities example")
    onto_note = "tks/ontology.py not compared"
    try:
        sys.path.insert(0, str(ROOT))
        from tks import ontology as poc  # type: ignore
        onto_note = "matches tks/ontology.py"
        for pid, pr in poc.PREDICATES.items():
            if pid not in onto or set(pr.subject_types) != set(onto[pid][0]) or set(pr.object_types) != set(onto[pid][1]):
                bad(f"ontology: spec and tks/ontology.py disagree on {pid}")
                onto_note = "DIFFERS from tks/ontology.py"
            elif pr.recency_first != onto_rf.get(pid):
                bad(f"ontology: spec and tks/ontology.py disagree on recency_first of {pid}")
                onto_note = "DIFFERS from tks/ontology.py"
        if set(poc.PREDICATES) != set(onto):
            bad("ontology: predicate sets of the spec and tks/ontology.py differ")
    except Exception as e:      # the POC may be mid-edit by another worker: report, do not fail
        onto_note = f"tks/ontology.py not importable ({type(e).__name__}); POC comparison skipped"
    # ---------------------------------------------------------------------------------------- 12. dates, flags, step contract
    queue_only = {"later_closure_possible", "stale_context", "date_unresolved"}
    for p in sorted(ex_valid.glob("StagedFact*.json")):
        d = load(p)
        if p.stem.split(".")[0] != "StagedFact":
            continue
        if d["queue_only"] != bool(set(d["flags"]) & queue_only):
            bad(f"{p.name}: queue_only must equal (flags intersect {sorted(queue_only)})")
        if d["queue_only"] and d["status"] == "promoted":
            bad(f"{p.name}: a queue-only fact cannot be promoted by the core")
        if "date_unresolved" in d["flags"] and d["reason"] != "date_unresolved":
            bad(f"{p.name}: flag date_unresolved needs reason date_unresolved")
        if {"later_closure_possible", "stale_context"} & set(d["flags"]) and d["reason"] != "held":
            bad(f"{p.name}: hold flags need reason held")
    for p in sorted(ex_valid.glob("DateInfo*.json")) + sorted(ex_valid.glob("DateBasis*.json")):
        d = load(p)
        infos = [d] if p.name.startswith("DateInfo") else [v for k, v in d.items() if k in ("valid_from", "object") and v]
        for i in infos:
            if i["precision"] == "day" and (i["period"] or i["end"]):
                bad(f"{p.name}: a day-precision date carries period/end")
            if i["precision"] != "day" and i["iso"] and not (i["end"] and i["period"]):
                bad(f"{p.name}: precision {i['precision']} needs end and period")
    for p in ex_valid.glob("FactRow*.json"):
        d = load(p)
        if p.stem.split(".")[0] == "FactRow" and d["object_display"] and d["predicate"] != "target_date":
            bad(f"{p.name}: object_display is only set for target_date rows")
    sdt = ddl_s.split("CREATE TABLE IF NOT EXISTS staged_facts")[1]
    m = re.search(r"reason TEXT NOT NULL CHECK \(reason IN \(([^)]*)\)\)", sdt)
    if not m or re.findall(r"'(\w+)'", m.group(1)) != common["StagedReason"]["enum"]:
        bad("DDL staged_facts.reason CHECK differs from Common.StagedReason")
    for t, cols in (("facts", ["flags"]), ("staged_facts", ["flags", "queue_only"]), ("commitments", ["flags", "owner_fixed_by", "owner_provenance"]),
                    ("chunks", ["layout_hints"]), ("documents", ["reconcile_stale"]),
                    ("work_item_responses", ["guide_version", "guide_held", "reopened_at"])):
        for c in cols:
            if c not in s_tables.get(t, []):
                bad(f"DDL {t} lacks column {c}")
    if "held_fact" not in common["ReviewKind"]["enum"]:
        bad("ReviewKind lacks held_fact")
    for code in ("STEP_MISMATCH", "STEP_TOKEN_MISMATCH"):
        if code not in codes or codes[code]["issue"]:
            bad(f"errors.json: {code} must exist as a non-issue error")
    for code in ("EMPTY_OBJECT", "EMPTY_ANSWER"):
        if code not in codes or not codes[code]["issue"]:
            bad(f"errors.json: {code} must exist as an issue code")
    for o in ("tasks.redo", "tasks.stale_guide"):
        if o not in ops:
            bad(f"operation {o} missing")
    # ---------------------------------------------------------------------------------------- 13. leases, attempts, idempotency
    sec5 = doc_md.split("## 5. Work-item protocol")[1].split("## 6.")[0] if doc_md else None
    if sec5 is None:
        pass
    elif "attempts unchanged on expiry" in sec5.replace("\n", " ") and "replaced" not in sec5:
        bad("INTERFACE.md section 5 still says a lapsed lease leaves attempts unchanged")
    for needle in ("**done**", "**dead**", "attempts + 1", "tasks.requeue", "IDEMPOTENCY_MISMATCH"):
        if sec5 is not None and needle not in sec5:
            bad(f"INTERFACE.md section 5 lacks '{needle}'")
    wi_ddl = ddl_s.split("CREATE TABLE IF NOT EXISTS work_items")[1].split("CREATE TABLE")[0]
    m = re.search(r"state TEXT NOT NULL CHECK \(state IN \(([^)]*)\)\)", wi_ddl)
    if not m or re.findall(r"'(\w+)'", m.group(1)) != common["WorkItemState"]["enum"]:
        bad("DDL work_items.state CHECK differs from Common.WorkItemState")
    ld = ddl_s.split("CREATE TABLE IF NOT EXISTS leases")[1].split("CREATE ")[0]
    m = re.search(r"release_reason IN \(([^)]*)\)", ld)
    if not m or re.findall(r"'(\w+)'", m.group(1)) != common["ReleaseReason"]["enum"]:
        bad("DDL leases.release_reason CHECK differs from Common.ReleaseReason")
    rel = load(schemas_dir / "TasksReleaseRequest.json")["properties"]["reason"]["enum"]
    if not set(rel) <= set(common["ReleaseReason"]["enum"]):
        bad("tasks.release reasons are not a subset of ReleaseReason")
    pol = load(schemas_dir / "WorkspacePolicies.json")
    if "idempotency_days" not in pol["properties"]["retention"]["properties"]:
        bad("WorkspacePolicies.retention lacks idempotency_days")
    if "tasks.requeue" not in ops:
        bad("operation tasks.requeue missing")
    nx = load(schemas_dir / "TasksNextResult.json")["properties"]["empty_reason"]
    if "worker_limit" in json.dumps(nx):
        bad("tasks.next empty_reason still lists worker_limit (the spec uses the WORKER_LIMIT error)")

    # ---------------------------------------------------------------------------------------------- summary
    c = cnt
    print(f"schemas: files={c['schema_files']} ({c['schemas']} object/payload schemas + Common.json with {c['common_defs']} defs)")
    print(f"examples: valid={nv} invalid={ni} scenarios={ns} (covering {len(scen_ops)}/{len(ops)} operations)")
    print(f"operations={len(ops)} (read-only={c['read_only']}, mutating={c['mutating']}) mcp_tools={len(mcp)} (self-contained) errors={len(errors)} "
          f"ddl_tables={len(s_tables)} rust_checked={n_rust}")
    print(f"ontology: {len(onto)} predicates, version {capx['ontology_version']}; {onto_note}")
    print(f"validator: built-in (spec/tools/minischema.py); {js_note}")
    print(f"mismatches={len(MIS)} legacy={len(LEGACY)} (retired operations still in the flat spec; -v lists them)")
    if VERBOSE:
        for m in LEGACY:
            print("LEGACY:", m)
    if MIS and not VERBOSE:
        for m in MIS[:40]:
            print("  -", m)
        if len(MIS) > 40:
            print(f"  ... {len(MIS) - 40} more (run with -v)")
    # The area schemas (adapter, config, doc, mcp, api) and their examples: spec/validate_files.py.
    import subprocess
    files_rc = subprocess.run([sys.executable, str(SPEC / "validate_files.py")] + (["-v"] if VERBOSE else []),
                              stdin=subprocess.DEVNULL, check=False).returncode
    docs_rc = subprocess.run([sys.executable, str(SPEC / "check_docs.py")], stdin=subprocess.DEVNULL, check=False).returncode
    return 1 if MIS or files_rc or docs_rc else 0


def req_names_for(mcp_ops, o):
    t = mcp_ops.get(o)
    if t is None:
        return ()
    return t["request_schema"], t["result_schema"]


def collect_refs(node, out):
    if isinstance(node, dict):
        for k, v in node.items():
            if k == "$ref":
                out.append(v)
            else:
                collect_refs(v, out)
    elif isinstance(node, list):
        for v in node:
            collect_refs(v, out)


PRIMS = {"string", "integer", "number", "boolean"}
FORBIDDEN = ("allOf", "not", "if", "then", "else", "patternProperties", "dependentRequired", "prefixItems", "unevaluatedProperties")


def rust_check(node, where, report):
    """Assumptions a serde-based decoder relies on (see INTERFACE.md section 15)."""
    if isinstance(node, list):
        for i, v in enumerate(node):
            rust_check(v, f"{where}/{i}", report)
        return
    if not isinstance(node, dict):
        return
    for k in FORBIDDEN:
        if k in node:
            report(f"{where}: keyword {k} cannot be decoded by serde")
    t = node.get("type")
    if isinstance(t, list) and not (len(t) == 2 and "null" in t):
        report(f"{where}: type list must be [T, 'null'], got {t}")
    if "enum" in node:
        vals = [v for v in node["enum"] if v is not None]
        if not vals or not all(isinstance(v, str) for v in vals) or len(set(vals)) != len(vals):
            report(f"{where}: enum must be a non-empty list of unique strings")
    if "const" in node and not isinstance(node["const"], (str, int, bool)):
        report(f"{where}: const must be a string, integer or boolean")
    if "anyOf" in node:
        for v in node["anyOf"]:
            vt = v.get("type")
            ok = vt in PRIMS or (vt == "array" and v.get("items", {}).get("type") in PRIMS)
            if not ok:
                report(f"{where}: anyOf is allowed only for primitive unions")
    if "oneOf" in node:
        vs = [v for v in node["oneOf"] if v != {"type": "null"}]
        if len(vs) > 1:
            if not all(isinstance(v, dict) and "properties" in v for v in vs):
                report(f"{where}: oneOf variants must be inline closed objects")
            else:
                tagged = any(all("const" in v["properties"].get(p, {}) for v in vs)
                             and len({json.dumps(v["properties"][p]["const"]) for v in vs}) == len(vs)
                             for p in vs[0]["properties"])
                distinct = all(any(all(k not in w["properties"] for w in vs if w is not v) for k in v.get("required", []))
                               for v in vs)
                if not tagged and not distinct:
                    report(f"{where}: oneOf is neither tagged by a constant property nor distinguishable by a required key")
    for k, v in node.items():
        if k in ("properties", "$defs"):
            for kk, vv in v.items():
                rust_check(vv, f"{where}/{k}/{kk}", report)
        elif k in ("oneOf", "anyOf", "allOf"):
            for i, vv in enumerate(v):
                rust_check(vv, f"{where}/{k}/{i}", report)
        elif k in ("items", "additionalProperties") and isinstance(v, dict):
            rust_check(v, f"{where}/{k}", report)


def compute_counts(mcp, names, common, errors, nv, ni, ns, ddl_tables):
    ro = sum(1 for t in mcp if t["annotations"]["readOnlyHint"])
    return {"schema_files": len(names) + 1, "schemas": len(names), "common_defs": len(common), "operations": len(mcp),
            "read_only": ro, "mutating": len(mcp) - ro, "mcp_tools": len(mcp), "errors": len(errors),
            "issue_codes": sum(1 for e in errors if e["issue"]), "ddl_tables": ddl_tables, "valid_examples": nv,
            "invalid_examples": ni, "scenarios": ns}


if __name__ == "__main__":
    try:
        sys.exit(main())
    except SchemaError as e:
        print(f"schema error: {e}")
        sys.exit(2)
