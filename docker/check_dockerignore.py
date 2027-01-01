#!/usr/bin/env python3
"""Emulate the .dockerignore matching of moby/patternmatcher (last matching line wins, `!` re-includes, `**` any number of
path segments, `*` within one segment; a pattern that matches a directory excludes everything below it) and report which
tracked files of the repository would be sent to the docker build context.

usage: python3 docker/check_dockerignore.py   (from the repository root)
exit 0 when every tracked file the build needs (rust/, spec/, docker/) is in the context and nothing else is.
"""
import re
import subprocess
import sys


def compile_pattern(p):
    p = p.strip().rstrip("/")
    rx = ""
    i = 0
    while i < len(p):
        c = p[i]
        if p.startswith("**/", i):
            rx += "(?:.*/)?"
            i += 3
            continue
        if p.startswith("**", i):
            rx += ".*"
            i += 2
            continue
        if c == "*":
            rx += "[^/]*"
        elif c == "?":
            rx += "[^/]"
        else:
            rx += re.escape(c)
        i += 1
    # a match on a parent directory applies to everything below it
    return re.compile("^" + rx + "(?:/.*)?$")


def load(path=".dockerignore"):
    rules = []
    for line in open(path, encoding="utf-8"):
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        neg = line.startswith("!")
        rules.append((neg, compile_pattern(line[1:] if neg else line)))
    return rules


def excluded(rules, f):
    ex = False
    for neg, rx in rules:
        if rx.match(f):
            ex = not neg
    return ex


def main():
    rules = load()
    files = subprocess.run(["git", "ls-files"], capture_output=True, text=True, check=True).stdout.split()
    needed = [f for f in files if f.split("/")[0] in ("rust", "spec", "docker")]
    lost = [f for f in needed if excluded(rules, f)]
    extra = [f for f in files if f not in needed and not excluded(rules, f)]
    probes = ["rust/target/dist/tks", "target/dist/tks", "rust/out/tks.db", "rust/crates/x/.tmpAb12/out/tks.db", "tks-ws/out/tks.db",
              "workspace-a/workspace.json", "conformance/tools/scale/x.json", "rust/secrets/tks_token", "secrets/tks_token",
              "spec/a.db-wal", "rust/__pycache__/a.pyc"]
    leaked = [p for p in probes if not excluded(rules, p)]
    print(f"tracked files: {len(files)}; needed by the build: {len(needed)}; in the context: {len(needed) - len(lost) + len(extra)}")
    print(f"needed but excluded: {lost or 'none'}")
    print(f"in the context but not needed: {extra or 'none'}")
    print(f"scratch/private probes that would leak into the context: {leaked or 'none'}")
    return 1 if lost or extra or leaked else 0


if __name__ == "__main__":
    sys.exit(main())
