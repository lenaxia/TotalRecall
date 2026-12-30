#!/usr/bin/env python3
"""Freeze the chunk-text hashes a real e2e run produced into model/pins.json (exact content-hash keys).

    python3 tools/freeze_pins.py <state dir of the fake model> [--write]

Reads <state>/pins.jsonl (one line per answered call: chunk_sha256, entry_key). A hash that maps to two entries is a conflict
(exit 1). Without --write it prints the pins; with --write it replaces model/pins.json. Once frozen, a change of the chunk text TKS
builds (chunking, header lines, rendering) shows up as a pin miss in the e2e: fake_model.py then still answers by anchor but
reports `pin drift` when the anchors pick another entry.
"""
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def main() -> int:
    state = Path(sys.argv[1])
    pins, bad = {}, []
    for line in (state / "pins.jsonl").read_text().splitlines():
        r = json.loads(line)
        h, k = r["chunk_sha256"], r["entry_key"]
        if pins.setdefault(h, k) != k:
            bad.append(h)
    if bad:
        print(f"{len(bad)} conflicting hash(es): {bad[:3]}")
        return 1
    doc = {"note": "chunk_sha256 -> entry key, frozen from a real e2e run by tools/freeze_pins.py", "pins": dict(sorted(pins.items()))}
    if "--write" in sys.argv:
        (ROOT / "model" / "pins.json").write_text(json.dumps(doc, indent=1, sort_keys=True) + "\n")
    else:
        print(json.dumps(doc, indent=1, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())
