"""Authoring DSL for the TKS spec generator. The generated files under spec/ are normative; this is a convenience."""
from __future__ import annotations

import copy

SCHEMAS: dict = {}      # name -> {"schema", "valid", "invalid": [(reason, doc)], "kind": object|request|result|response|common}
OPS: dict = {}          # op id -> definition (see defs_ops.op)
COMMON: dict = {}       # Common.json $defs
COMMON_EX: dict = {}    # def name -> (valid, [(reason, invalid)])


# ---- primitives -------------------------------------------------------------------------------
def C(name):
    return {"$ref": f"Common.json#/$defs/{name}"}


def R(name):
    return {"$ref": f"{name}.json"}


def S(min=None, max=None, pattern=None, fmt=None, desc=None):
    d = {"type": "string"}
    if min is not None:
        d["minLength"] = min
    if max is not None:
        d["maxLength"] = max
    if pattern:
        d["pattern"] = pattern
    if fmt:
        d["format"] = fmt
    if desc:
        d["description"] = desc
    return d


def I(min=None, max=None, desc=None):
    d = {"type": "integer"}
    if min is not None:
        d["minimum"] = min
    if max is not None:
        d["maximum"] = max
    if desc:
        d["description"] = desc
    return d


def N(min=None, max=None):
    d = {"type": "number"}
    if min is not None:
        d["minimum"] = min
    if max is not None:
        d["maximum"] = max
    return d


B = {"type": "boolean"}
NULL = {"type": "null"}


def K(v):
    return {"const": v}


def E(*vals, ext=False, desc=None):
    d = {"type": "string", "enum": list(vals)}
    if ext:
        d["x-extensible"] = True
    if desc:
        d["description"] = desc
    return d


def A(item, max=None, min=None, unique=False, desc=None):
    d = {"type": "array", "items": item}
    if min is not None:
        d["minItems"] = min
    d["maxItems"] = 1000 if max is None else max
    if unique:
        d["uniqueItems"] = True
    if desc:
        d["description"] = desc
    return d


def nul(s):
    s = copy.deepcopy(s)
    if "$ref" in s or "oneOf" in s or "anyOf" in s or "const" in s:
        return {"oneOf": [s, NULL]}
    t = s.get("type")
    if t is None:
        return {"oneOf": [s, NULL]}
    s["type"] = (t if isinstance(t, list) else [t]) + ["null"]
    if "enum" in s:
        s["enum"] = s["enum"] + [None]
    return s


def O(props, desc=None, title=None):
    """Closed object. A key ending in '?' is optional; every other key is required."""
    p, req = {}, []
    for k, v in props.items():
        if k.endswith("?"):
            p[k[:-1]] = v
        else:
            p[k] = v
            req.append(k)
    d = {"type": "object", "additionalProperties": False, "properties": p}
    if req:
        d["required"] = req
    if desc:
        d["description"] = desc
    return d


def U(*variants, desc=None):
    d = {"oneOf": list(variants)}
    if desc:
        d["description"] = desc
    return d


def TV(tag, name, props, desc=None):
    """Tagged variant: object whose `tag` property is the constant `name`."""
    return O({tag: K(name), **props}, desc=desc)


# ---- registration -----------------------------------------------------------------------------
def schema(name, body, valid, invalid=None, kind="object", desc=None, extra_valid=None):
    if desc and "description" not in body:
        body = {**body, "description": desc}
    assert name not in SCHEMAS, name
    SCHEMAS[name] = {"schema": body, "valid": valid, "invalid": list(invalid or []), "kind": kind, "extra_valid": list(extra_valid or [])}


def common(name, body, valid, invalid):
    COMMON[name] = body
    COMMON_EX[name] = (valid, list(invalid))


def pfx_id(prefix, n_hex):
    return f"^{prefix}_[0-9a-f]{{{n_hex}}}$"
