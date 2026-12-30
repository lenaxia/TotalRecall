#!/usr/bin/env python3
"""Turn the output of `run_tlc.sh --all` into RESULTS.md.

usage: python3 tools/results_md.py RUN_OUTPUT > RESULTS.md
The run output has one line per model: module, cfg, expect, then PASS|FAIL states=N time=T <detail>.
"""
import os
import re
import sys

here = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
notes = {}
with open(os.path.join(here, "mutants.tsv")) as f:
    for line in f:
        if line.startswith("#") or not line.strip():
            continue
        c = line.rstrip("\n").split("\t")
        notes[f"cfg/{c[0]}_{c[1]}.cfg"] = c[2]

rows = []
for line in open(sys.argv[1]):
    m = re.match(r"^(\S+)\s+(\S+)\s+(\S+)\s+(PASS|FAIL) states=(\S+) time=(\S+) (.*)$", line.rstrip("\n"))
    if m:
        rows.append(m.groups())

out = ["# RESULTS", "",
       "TLC 2.19 (tla2tools.jar of release v1.7.4), 2 workers, `run_tlc.sh --all`. `states` = distinct states found (for a model",
       "that stops at a violation: up to the counterexample). `verdict`: PASS when TLC's outcome matches the expectation in",
       "`models.tsv` (no error for `ok`; the named property violated for `violate:`).", ""]
total = len(rows)
passed = sum(1 for r in rows if r[3] == "PASS")
out.append(f"**{passed} of {total} models meet their expectation.**")
out.append("")
mods = []
for r in rows:
    if r[0] not in mods:
        mods.append(r[0])
for mod in mods:
    out += [f"## {mod}", "", "| config | changes | expect | verdict | states | time | TLC says |", "|---|---|---|---|---|---|---|"]
    for r in rows:
        if r[0] != mod:
            continue
        name = os.path.basename(r[1])
        ch = notes.get(r[1], "(base: every guard on)")
        detail = r[6].replace("Error: ", "").replace("|", "/")
        out.append(f"| `{name}` | {ch} | {r[2]} | {r[3]} | {r[4]} | {r[5].replace('_', ' ')} | {detail} |")
    out.append("")
print("\n".join(out))
