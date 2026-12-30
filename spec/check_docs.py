#!/usr/bin/env python3
"""Check the interface pages against the schemas they describe. Exit 0 only when every check passes.

  python3 spec/check_docs.py [-v]

For each page below, every backticked name in the first column of a table row must be a property name (at any depth) of one of
the page's schemas, a value of one of their enums, or a name the page lists as prose-only. The generated tables of docs/api.md are
checked by spec/tools/gen_api.py instead (rerun it and compare).
"""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

SPEC = Path(__file__).resolve().parent
ROOT = SPEC.parent
S = SPEC / "schemas"

PAGES = {
    "spec/source-adapter.md": ["adapter/*.schema.json", "config/pull_sources.schema.json"],
    "spec/pull-config.md": ["config/pull_sources.schema.json", "config/excludes.schema.json", "config/pull_state.schema.json",
                            "adapter/common.schema.json"],
    "spec/site-profile.md": ["config/site.schema.json"],
    "docs/workspace-config.md": ["config/*.schema.json"],
    "docs/document-format.md": ["doc/*.schema.json", "adapter/document_meta.schema.json"],
}
# names a page's tables use that are not schema names (the adapter's request names)
PROSE = {"spec/source-adapter.md": {"hello", "list", "fetch"}}


def names(node, out: set):
    if isinstance(node, dict):
        for k, v in node.items():
            if k in ("properties", "$defs", "patternProperties") and isinstance(v, dict):
                out.update(v)
            if k in ("enum",) and isinstance(v, list):
                out.update(str(x) for x in v)
            if k == "const":
                out.add(str(v))
            names(v, out)
    elif isinstance(node, list):
        for v in node:
            names(v, out)


def main() -> int:
    verbose = "-v" in sys.argv
    bad = []
    for page, globs in PAGES.items():
        text = (ROOT / page).read_text()
        known: set = set(PROSE.get(page, ()))
        for g in globs:
            for p in S.glob(g):
                names(json.loads(p.read_text()), known)
        rows = 0
        for line in text.splitlines():
            m = re.match(r"^\| *`([^`]+)`", line)
            if not m:
                continue
            rows += 1
            # a row may name a dotted path (`policies.passes.review`), an option (`--since`) or a value with `=`; check the last word
            cell = m.group(1)
            key = re.split(r"[.=\s\[]", cell.lstrip("-").strip())
            key = [k for k in key if k]
            if not key:
                continue
            if not any(k in known for k in key) and not cell.startswith("-") and not re.fullmatch(r"\d+|[A-Z_]+|.*/.*|.*\.(json|toml|md)", cell):
                bad.append(f"{page}: `{cell}` is in a table but in none of {globs}")
        if verbose:
            print(f"{page}: {rows} table rows checked")
    for b in bad:
        print("MISMATCH:", b)
    print(f"docs: {len(PAGES)} pages, mismatches={len(bad)}")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
