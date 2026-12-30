"""Small self-contained JSON Schema validator (stdlib only) for the 2020-12 subset the TKS spec uses.

Why it exists: the installed `jsonschema` may predate draft 2020-12 (3.2.0 does). `spec/validate.py` uses this
validator as the reference and, when a 2020-12 capable `jsonschema` is installed, cross-checks with it.

Supported keywords: $ref (sibling files `Name.json[#/pointer]` and local `#/...`), $defs, type, enum, const,
properties, required, additionalProperties (bool|schema), items, minItems, maxItems, uniqueItems, minLength,
maxLength, pattern, minimum, maximum, exclusiveMinimum, exclusiveMaximum, oneOf, anyOf, allOf, not,
if/then/else, minProperties, maxProperties, dependentRequired, format (date, date-time, uri). Unknown keywords
that are not annotations raise an error so a typo in a schema cannot silently weaken it.
"""
from __future__ import annotations

import datetime
import json
import re
from pathlib import Path

ANNOTATIONS = {"$schema", "$id", "$comment", "title", "description", "default", "examples", "deprecated",
               "readOnly", "writeOnly", "$defs", "x-extensible", "x-reason", "x-deprecation", "x-since",
               "x-stability", "x-readonly"}
KNOWN = {"$ref", "type", "enum", "const", "properties", "required", "additionalProperties", "items",
         "minItems", "maxItems", "uniqueItems", "minLength", "maxLength", "pattern", "minimum", "maximum",
         "exclusiveMinimum", "exclusiveMaximum", "oneOf", "anyOf", "allOf", "not", "if", "then", "else",
         "minProperties", "maxProperties", "dependentRequired", "format"}


class SchemaError(Exception):
    pass


class Registry:
    def __init__(self, directory: Path = None, preloaded: dict = None):
        """preloaded: {name: schema document} resolved before the directory (used for self-contained bundles)."""
        self.dir = Path(directory) if directory else None
        self._cache: dict = dict(preloaded or {})

    def load(self, name: str):
        if name not in self._cache:
            p = (self.dir / name) if self.dir else None
            if p is None or not p.exists():
                raise SchemaError(f"unresolvable $ref file {name}")
            self._cache[name] = json.loads(p.read_text())
        return self._cache[name]

    def resolve(self, ref: str, current: str):
        file, _, frag = ref.partition("#")
        fname = file or current
        doc = self.load(fname)
        node = doc
        if frag:
            for part in frag.lstrip("/").split("/"):
                part = part.replace("~1", "/").replace("~0", "~")
                if not isinstance(node, dict) or part not in node:
                    raise SchemaError(f"unresolvable pointer {ref} (from {current})")
                node = node[part]
        return node, fname


def _is_type(v, t: str) -> bool:
    if t == "object":
        return isinstance(v, dict)
    if t == "array":
        return isinstance(v, list)
    if t == "string":
        return isinstance(v, str)
    if t == "boolean":
        return isinstance(v, bool)
    if t == "null":
        return v is None
    if t == "integer":
        return isinstance(v, int) and not isinstance(v, bool) or (isinstance(v, float) and v.is_integer())
    if t == "number":
        return isinstance(v, (int, float)) and not isinstance(v, bool)
    raise SchemaError(f"unknown type {t}")


_DT = re.compile(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})$")
_URI = re.compile(r"^[A-Za-z][A-Za-z0-9+.-]*:[^\s]+$")


def _format_ok(fmt: str, v: str) -> bool:
    if fmt == "date":
        try:
            datetime.date.fromisoformat(v)
            return bool(re.fullmatch(r"\d{4}-\d{2}-\d{2}", v))
        except ValueError:
            return False
    if fmt == "date-time":
        if not _DT.match(v):
            return False
        try:
            datetime.datetime.fromisoformat(v.replace("Z", "+00:00"))
            return True
        except ValueError:
            return False
    if fmt == "uri":
        return bool(_URI.match(v))
    return True


def _eq(a, b) -> bool:
    return json.dumps(a, sort_keys=True) == json.dumps(b, sort_keys=True)


def validate(instance, schema, reg: Registry, current: str, path: str = "") -> list:
    """-> list of (json_path, message). Empty list = valid."""
    errs: list = []
    if schema is True or schema == {}:
        return errs
    if schema is False:
        return [(path, "schema is false")]
    for k in schema:
        if k not in KNOWN and k not in ANNOTATIONS and not k.startswith("x-"):
            raise SchemaError(f"unsupported keyword {k!r} at {path or '/'} in {current}")
    if "$ref" in schema:
        target, fname = reg.resolve(schema["$ref"], current)
        errs += validate(instance, target, reg, fname, path)
    t = schema.get("type")
    if t is not None:
        ts = t if isinstance(t, list) else [t]
        if not any(_is_type(instance, x) for x in ts):
            return errs + [(path, f"expected type {'|'.join(ts)}, got {type(instance).__name__}")]
    if "enum" in schema and not any(_eq(instance, x) for x in schema["enum"]):
        errs.append((path, f"value {json.dumps(instance)[:60]} not in enum {json.dumps(schema['enum'])[:100]}"))
    if "const" in schema and not _eq(instance, schema["const"]):
        errs.append((path, f"expected const {json.dumps(schema['const'])}"))
    if isinstance(instance, str):
        if "minLength" in schema and len(instance) < schema["minLength"]:
            errs.append((path, f"string shorter than {schema['minLength']}"))
        if "maxLength" in schema and len(instance) > schema["maxLength"]:
            errs.append((path, f"string longer than {schema['maxLength']}"))
        if "pattern" in schema and not re.search(schema["pattern"], instance):
            errs.append((path, f"does not match pattern {schema['pattern']}"))
        if "format" in schema and not _format_ok(schema["format"], instance):
            errs.append((path, f"not a valid {schema['format']}"))
    if isinstance(instance, (int, float)) and not isinstance(instance, bool):
        for key, op, msg in (("minimum", lambda a, b: a >= b, ">="), ("maximum", lambda a, b: a <= b, "<="),
                             ("exclusiveMinimum", lambda a, b: a > b, ">"),
                             ("exclusiveMaximum", lambda a, b: a < b, "<")):
            if key in schema and not op(instance, schema[key]):
                errs.append((path, f"number must be {msg} {schema[key]}"))
    if isinstance(instance, list):
        if "minItems" in schema and len(instance) < schema["minItems"]:
            errs.append((path, f"fewer than {schema['minItems']} items"))
        if "maxItems" in schema and len(instance) > schema["maxItems"]:
            errs.append((path, f"more than {schema['maxItems']} items"))
        if schema.get("uniqueItems"):
            seen = [json.dumps(x, sort_keys=True) for x in instance]
            if len(set(seen)) != len(seen):
                errs.append((path, "items are not unique"))
        if "items" in schema:
            for i, x in enumerate(instance):
                errs += validate(x, schema["items"], reg, current, f"{path}/{i}")
    if isinstance(instance, dict):
        props = schema.get("properties", {})
        for r in schema.get("required", []):
            if r not in instance:
                errs.append((path, f"missing required property {r!r}"))
        if "minProperties" in schema and len(instance) < schema["minProperties"]:
            errs.append((path, f"fewer than {schema['minProperties']} properties"))
        if "maxProperties" in schema and len(instance) > schema["maxProperties"]:
            errs.append((path, f"more than {schema['maxProperties']} properties"))
        for k, deps in schema.get("dependentRequired", {}).items():
            if k in instance:
                for d in deps:
                    if d not in instance:
                        errs.append((path, f"{k!r} requires {d!r}"))
        for k, v in instance.items():
            if k in props:
                errs += validate(v, props[k], reg, current, f"{path}/{k}")
            else:
                ap = schema.get("additionalProperties", True)
                if ap is False:
                    errs.append((path, f"unknown property {k!r}"))
                elif isinstance(ap, dict):
                    errs += validate(v, ap, reg, current, f"{path}/{k}")
    for key in ("allOf",):
        for sub in schema.get(key, []):
            errs += validate(instance, sub, reg, current, path)
    if "anyOf" in schema:
        if not any(not validate(instance, s, reg, current, path) for s in schema["anyOf"]):
            errs.append((path, "matches none of anyOf"))
    if "oneOf" in schema:
        n = sum(1 for s in schema["oneOf"] if not validate(instance, s, reg, current, path))
        if n != 1:
            errs.append((path, f"matches {n} of oneOf (expected exactly 1)"))
    if "not" in schema and not validate(instance, schema["not"], reg, current, path):
        errs.append((path, "matches a forbidden schema"))
    if "if" in schema:
        if not validate(instance, schema["if"], reg, current, path):
            if "then" in schema:
                errs += validate(instance, schema["then"], reg, current, path)
        elif "else" in schema:
            errs += validate(instance, schema["else"], reg, current, path)
    return errs


def check(instance, schema_name: str, reg: Registry) -> list:
    return validate(instance, reg.load(schema_name), reg, schema_name)
