"""Generator for the normative spec files. Run: python3 spec/tools/gen_spec.py

Reads the compact definitions (defs_*.py), writes spec/schemas, spec/examples/{valid,invalid}, and (via gen_bindings)
openapi.yaml, mcp-tools.json, errors.json, SDK stubs and the generated blocks of docs/INTERFACE.md.
The generated files are the normative artifacts; validate.py checks them without importing the definitions.
"""
from __future__ import annotations

import copy
import json
import shutil
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
SPEC = HERE.parent
ROOT = SPEC.parent

import lib  # noqa: E402
import defs_common  # noqa: E402,F401
import defs_objects1  # noqa: E402,F401
import defs_objects2  # noqa: E402,F401
import defs_objects3  # noqa: E402,F401
import defs_objects4  # noqa: E402,F401
import defs_scenario  # noqa: E402,F401
try:
    import defs_ops  # noqa: E402,F401
except ModuleNotFoundError as e:       # ops are added in a later batch
    if e.name != "defs_ops":
        raise
from minischema import Registry, check  # noqa: E402

BASE = "https://schemas.tks.invalid/v1/"
DIALECT = "https://json-schema.org/draft/2020-12/schema"


def dump(path: Path, obj):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(obj, indent=2, ensure_ascii=False) + "\n")


# Schemas whose shape may still change before 1.0. Everything else is stable. The five decisions accepted on 2026-12-08
# (entity ids, HTTP binding, agent_answers/clarify_group, document identity, ModelAnswer/derive) are stable.
PROVISIONAL_SCHEMAS = {"Chunk", "ExportRecord", "GoldFile", "AuditEvent", "FactCandidate", "ObjectRef", "Qualifiers", "SourceConfig",
                       "WorkspacePolicies", "Workspace",
                       # interface5 (2026-12-08): shapes the POC added after the first spec
                       "LayoutHint", "DateInfo", "StatedOn", "DateBasis", "DeriveBasis", "OwnerProvenance", "StagedFact", "Commitment", "CommitmentRow",
                       "FactRow", "WorkItem", "SubmitEffects", "ExtractChunkResponse", "ReviewChunkResponse", "TasksRedoRequest",
                       "TasksRedoResult", "TasksStaleGuideRequest", "TasksStaleGuideResult", "TasksSubmitRequest", "TasksNextRequest"}


def with_header(name: str, body: dict, desc: str | None = None) -> dict:
    out = {"$schema": DIALECT, "$id": f"{BASE}{name}.json", "title": name,
           "x-stability": "provisional" if name in PROVISIONAL_SCHEMAS else "stable"}
    out.update(body)
    return out


def auto_invalid(schema_body: dict, valid):
    """Structural mutations of the valid example. Only mutations the validator rejects are kept."""
    out = []
    if isinstance(valid, dict):
        m = copy.deepcopy(valid)
        m["zz_unknown_property"] = 1
        out.append(("unknown_property", m))
        keys = [k for k in valid]
        req = schema_body.get("required") or keys[:1]
        for k in list(req)[:1]:
            if k in valid:
                m = {kk: vv for kk, vv in valid.items() if kk != k}
                out.append((f"missing_{k}", m))
        for k, v in valid.items():
            wrong = None
            if isinstance(v, str):
                wrong = 12345
            elif isinstance(v, bool):
                wrong = "yes"
            elif isinstance(v, (int, float)):
                wrong = "many"
            elif isinstance(v, list):
                wrong = "not-a-list"
            if wrong is not None:
                m = copy.deepcopy(valid)
                m[k] = wrong
                out.append((f"wrong_type_{k}", m))
                break
    else:
        out.append(("wrong_type", [valid]))
    return out


def main():
    schemas_dir = SPEC / "schemas"
    for d in (schemas_dir, SPEC / "examples" / "valid", SPEC / "examples" / "invalid"):
        if d.exists():
            shutil.rmtree(d)
        d.mkdir(parents=True)
    # Common first (examples need it for $ref resolution)
    dump(schemas_dir / "Common.json", {"$schema": DIALECT, "$id": BASE + "Common.json", "title": "Common",
                                       "description": "shared primitives and closed enums (definitions library)",
                                       "$defs": lib.COMMON})
    for name, d in lib.SCHEMAS.items():
        dump(schemas_dir / f"{name}.json", with_header(name, d["schema"]))
    reg = Registry(schemas_dir)
    n_valid = n_invalid = 0
    problems = []
    for name, (valid, invalid) in lib.COMMON_EX.items():
        ref = {"$ref": f"Common.json#/$defs/{name}"}
        from minischema import validate as _v
        errs = _v(valid, ref, reg, "Common.json")
        if errs:
            problems.append(f"Common.{name} valid example fails: {errs[:2]}")
        dump(SPEC / "examples" / "valid" / f"Common.{name}.json", valid)
        n_valid += 1
        for reason, doc in invalid:
            if not _v(doc, ref, reg, "Common.json"):
                problems.append(f"Common.{name} invalid '{reason}' passes")
            dump(SPEC / "examples" / "invalid" / f"Common.{name}.{reason}.json", doc)
            n_invalid += 1
    for name, d in lib.SCHEMAS.items():
        errs = check(d["valid"], f"{name}.json", reg)
        if errs:
            problems.append(f"{name} valid example fails: {errs[:3]}")
        dump(SPEC / "examples" / "valid" / f"{name}.json", d["valid"])
        n_valid += 1
        for label, doc in d.get("extra_valid", []):
            if check(doc, f"{name}.json", reg):
                problems.append(f"{name} extra valid example '{label}' fails")
            dump(SPEC / "examples" / "valid" / f"{name}.{label}.json", doc)
            n_valid += 1
        seen = set()
        cands = list(d["invalid"]) + auto_invalid(d["schema"], d["valid"])
        kept = 0
        for reason, doc in cands:
            if reason in seen:
                continue
            seen.add(reason)
            if not check(doc, f"{name}.json", reg):
                if (reason, doc) in d["invalid"] or any(r == reason for r, _ in d["invalid"]):
                    problems.append(f"{name} explicit invalid '{reason}' passes validation")
                continue
            dump(SPEC / "examples" / "invalid" / f"{name}.{reason}.json", doc)
            n_invalid += 1
            kept += 1
        if kept == 0:
            problems.append(f"{name}: no invalid example survived")
    print(f"schema_files={len(lib.SCHEMAS) + 1} ({len(lib.SCHEMAS)} schemas + Common.json) valid={n_valid} invalid={n_invalid}")
    if "gen_bindings" in sys.modules or (HERE / "gen_bindings.py").exists():
        import gen_bindings
        problems += gen_bindings.run(SPEC, ROOT) or []
    import gen_ddl, gen_bindings
    gen_ddl.run(SPEC)
    import gen_scenarios
    problems += gen_scenarios.run(SPEC)
    gen_bindings.gen_doc(ROOT)          # last: counts are computed from the files written above
    if problems:
        print("PROBLEMS:")
        for p in problems:
            print("  -", p)
        sys.exit(1)


if __name__ == "__main__":
    main()
