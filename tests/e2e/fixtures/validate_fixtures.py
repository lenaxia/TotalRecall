#!/usr/bin/env python3
"""Validate every e2e fixture against the interface schemas. Exit 0 only when every check passes.

    python3 validate_fixtures.py [-v] [--schemas DIR] [--skip-slow]

Schemas: by default the repository's `spec/` (three levels up), the directory holding `schemas/<area>/<name>.schema.json`, its
stdlib validator `tools/minischema.py` and `validate_files.py` (for the TOML subset); `--schemas DIR` (or TKS_SCHEMAS_DIR) names
another one. The answer schemas of the fake model are local
(model/schemas/). Nothing outside this directory is written.

Checks
  A. adapter, good behaviour: the adapter is run (hello, and list + fetch of every source for every scripted run, with the decided
     and marks files a daily run would pass); every output line validates against adapter/message (and its type's schema); the
     output equals adapter/recorded/good.json; the listings equal runs.json.
  B. adapter, every misbehaving variant: run through a reference client that implements spec/source-adapter.md (decision order:
     timeout, framing, error line, exit code, shape; plus the safe-design rules for ADP-5/6/7/11/12); its verdict must equal the
     variant's expected verdict, and its lines must be schema-valid or not as declared.
  C. run files (decided, marks, known) against adapter/decided, adapter/marks, adapter/known.
  D. config fixtures: pull_sources (good + every variant), excludes.toml, pull_state, seed.json, policies overlay, tks-agent.toml.
  E. manual documents: the parsed front matter (after BOM / CRLF normalisation) against doc/front_matter (offsite-notes valid,
     vendor-notes invalid: WSC-6); the raw-byte facts the tests rely on (BOM, CRLF).
  F. model answers: every canned pass-1 / pass-2 answer against model/schemas; the deliberately invalid attempts must fail;
     informational: how many validate against the spec's ExtractChunkResponse (finding E2E-F2).
  G. expected.json: every assertion's `after` names a run or every/final; every covers tag is in TEST-PLAN.md.
  H. fake model self-test: for every written item, a pass-1 and a pass-2 prompt in the code's layout (chunk header, triple-quoted
     chunk text) built from the item's text is answered with exactly its canned answer (with the chunk ids filled in); lt-105 gives
     the invalid answer and then the valid one; m-007 is invalid every time; random/t1 gives the coverage proof; an unknown text and a
     review (pass 3) prompt are misses (exit 3) logged in misses.jsonl; calls.jsonl never holds prompt text.
"""
from __future__ import annotations

import sys as _sys

_sys.dont_write_bytecode = True

import json
import os
import posixpath
import signal
import subprocess
import sys
import threading
import time
from datetime import datetime
from pathlib import Path

HERE = Path(__file__).resolve().parent
VERBOSE = "-v" in sys.argv
SKIP_SLOW = "--skip-slow" in sys.argv
SCH_ROOT = Path(sys.argv[sys.argv.index("--schemas") + 1]) if "--schemas" in sys.argv else Path(
    os.environ.get("TKS_SCHEMAS_DIR", HERE.parents[2] / "spec"))
sys.path.insert(0, str(SCH_ROOT / "tools"))
from minischema import Registry, validate  # noqa: E402

BASE = "https://schemas.tks.invalid/v1/"
PY = sys.executable
ADAPTER = HERE / "adapter" / "fake_adapter.py"
CAP = 67_108_864
RESULTS: list = []


class RelRegistry(Registry):
    """$ref relative to the referring file (as the schemas' validate.py resolves them)."""

    def resolve(self, ref, current):
        file, _, frag = ref.partition("#")
        if file.startswith(BASE):
            file = file[len(BASE):]
        fname = posixpath.normpath(posixpath.join(posixpath.dirname(current), file)) if file else current
        return super().resolve(f"{fname}#{frag}" if frag else fname, current)


REG = RelRegistry(SCH_ROOT / "schemas")
LOCAL = RelRegistry(HERE / "model" / "schemas")


def errors(inst, name: str, reg=REG) -> list:
    return validate(inst, reg.load(name), reg, name)


def check(group: str, what: str, ok: bool, detail: str = "") -> None:
    RESULTS.append((group, what, ok, detail))
    if VERBOSE or not ok:
        print(f"{'ok ' if ok else 'FAIL'} {group} {what}{(': ' + detail) if detail else ''}")


def toml_loads(text: str) -> dict:
    """The TOML subset TKS reads: the copy in <schemas>/validate_files.py."""
    import importlib.util
    spec = importlib.util.spec_from_file_location("schemas_validate", SCH_ROOT / "validate_files.py")
    mod = importlib.util.module_from_spec(spec)
    argv, sys.argv = sys.argv, [sys.argv[0]]
    try:
        spec.loader.exec_module(mod)
    finally:
        sys.argv = argv
    return mod.toml_loads(text)


# ------------------------------------------------------------------------------------------------ reference client
def run_request(argv: list, timeout: float, env: dict) -> dict:
    """Start the adapter like the daily run (stdin /dev/null), in its own process group (safe ADP-12), read stdout with the 64 MiB
    cap (killing at once on overflow: safe ADP-11), kill the group at the deadline, give the reader a 2 s grace after exit."""
    p = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env,
                         start_new_session=True)
    buf, state = bytearray(), {"overflow": False, "eof": False}

    def reader():
        while True:
            b = p.stdout.read1(1 << 16) if hasattr(p.stdout, "read1") else p.stdout.read(1 << 16)
            if not b:
                state["eof"] = True
                return
            buf.extend(b)
            if len(buf) > CAP:
                state["overflow"] = True
                return

    err = bytearray()
    t = threading.Thread(target=reader, daemon=True)
    te = threading.Thread(target=lambda: err.extend(p.stderr.read()), daemon=True)
    t.start()
    te.start()
    start, timed_out = time.monotonic(), False
    while p.poll() is None:
        if state["overflow"]:
            break
        if time.monotonic() - start > timeout:
            timed_out = True
            break
        time.sleep(0.02)
    held = False
    if p.poll() is None:
        os.killpg(p.pid, signal.SIGKILL)
        p.wait()
    else:
        t.join(2.0)
        if t.is_alive() and not state["overflow"]:
            held = True
    try:
        os.killpg(p.pid, signal.SIGKILL)  # any grandchild left in the group
    except ProcessLookupError:
        pass
    t.join(2.0)
    return {"code": p.returncode, "stdout": bytes(buf), "stderr": bytes(err), "timed_out": timed_out,
            "overflow": state["overflow"], "held": held, "secs": round(time.monotonic() - start, 2)}


TYPES = {"hello", "candidate", "summary", "document", "error", "log"}
ITEM_CODES = {"excluded": "item:excluded", "not_addressed": "item:not_addressed", "automated": "item:dropped"}


def verdict(req: str, r: dict, source: str, kind: str) -> tuple:
    """-> (verdict, parsed messages) per spec/source-adapter.md, with the safe-design rules."""
    if r["timed_out"]:
        return "refused:timeout", []
    if r["overflow"]:
        return "protocol:overflow", []
    if r["held"]:
        return "refused:held_stdout", []
    try:
        text = r["stdout"].decode("utf-8")
    except UnicodeDecodeError:
        return "protocol:utf8", []
    msgs = []
    for line in text.split("\n"):
        if not line.strip():
            continue
        try:
            m = json.loads(line)
        except ValueError:
            return "protocol:json", msgs
        if not isinstance(m, dict) or m.get("type") not in TYPES:
            return "protocol:type", msgs
        msgs.append(m)
    errs = [m for m in msgs if m["type"] == "error"]
    if errs:
        code = errs[0].get("code")
        if code in ("refused", "failed"):
            return "refused:error", msgs
        if code == "usage":
            return "protocol:usage", msgs
        if code in ITEM_CODES:
            return (ITEM_CODES[code] if req == "fetch" else "refused:item_code"), msgs
        return "protocol:error_code", msgs
    if r["code"] != 0:
        return {2: "refused:exit2", 3: "protocol:exit3", 4: "item:excluded", 6: "item:not_addressed",
                7: "item:dropped"}.get(r["code"], "refused:exit"), msgs
    body = [m for m in msgs if m["type"] != "log"]
    if req == "hello":
        if len(body) != 1 or body[0]["type"] != "hello":
            return "protocol:shape", msgs
        h = body[0]
        if h.get("protocol") != "tks-source/1":
            return "refused:protocol", msgs
        if h.get("sources") is not None and not isinstance(h["sources"], list):
            return "protocol:hello_type", msgs       # D16
        ent = [s for s in h.get("sources") or [] if isinstance(s, dict) and s.get("name") == source]
        if not ent:
            return "refused:no_source", msgs
        if ent[0].get("marks") is not None and ent[0].get("marks") not in ("window", "per_channel"):
            return "refused:marks", msgs
        kinds = ent[0].get("kinds")
        if ent[0].get("until") not in (None, True, False) or (
                kinds is not None and not (isinstance(kinds, list) and all(isinstance(k, str) for k in kinds))):
            return "protocol:hello_type", msgs       # D16
        if kind not in (ent[0].get("kinds") or []):
            return "refused:kinds", msgs
        return "ok", msgs
    if req == "list":
        summ = [i for i, m in enumerate(body) if m["type"] == "summary"]
        if len(summ) != 1 or summ[0] != len(body) - 1 or any(m["type"] != "candidate" for m in body[:-1]):
            return "protocol:shape", msgs
        keys = set()
        for c in body[:-1]:
            k = c.get("key")
            if not isinstance(k, str) or not k or "\n" in k:
                return "protocol:key", msgs
            if k in keys:
                return "protocol:dup_key", msgs          # safe ADP-7
            keys.add(k)
            if "last" not in c:
                return "protocol:last", msgs
            if c["last"] is not None and not utc_ok(c["last"]):
                return "protocol:last", msgs             # safe ADP-6: only what to_utc_iso reads
        if not summary_ok(body[-1]):
            return "protocol:summary_type", msgs         # D16
        return "ok", msgs
    if len(body) != 1 or body[0]["type"] != "document":
        return "protocol:shape", msgs
    meta = body[0].get("meta")
    if not isinstance(meta, dict):
        return "protocol:meta", msgs
    if meta.get("kind") != kind:
        return "protocol:kind", msgs                    # safe ADP-5
    if errors(meta, "adapter/document_meta.schema.json"):
        return "item:error", msgs                       # make-doc refuses it (ADP-1)
    return "ok", msgs


def utc_ok(v) -> bool:
    """What `chatkey::to_utc_iso` reads (D15): the whole value, a real calendar date and time, an offset below 24 h."""
    import re
    m = isinstance(v, str) and re.fullmatch(
        r"([0-9]{4})-([0-9]{2})-([0-9]{2})([T ]([0-9]{2}):([0-9]{2})(:([0-9]{2})(\.[0-9]+)?)?(Z|[+-]([0-9]{2}):?([0-9]{2}))?)?", v)
    if not m:
        return False
    try:
        datetime(int(m[1]), int(m[2]), int(m[3]), int(m[5] or 0), int(m[6] or 0), int(m[8] or 0))
    except ValueError:
        return False
    return m[11] is None or (int(m[11]) < 24 and int(m[12]) < 60)


def summary_ok(s: dict) -> bool:
    """D16: the summary fields the run reads, each of its one type (null: absent)."""
    import re
    def count(n): return isinstance(n, int) and not isinstance(n, bool) and n >= 0
    def chat_ts(t): return isinstance(t, str) and re.fullmatch(r"[+-]?[0-9]+(\.([0-9]{0,6}|[0-9]{6}.*))?", t) is not None
    t, d, ch, h = (s.get(k) for k in ("truncated", "dropped", "channels", "held"))
    return ((t is None or isinstance(t, bool))
            and (d is None or (isinstance(d, dict) and all(count(n) for n in d.values())))
            and (ch is None or (isinstance(ch, dict) and all(chat_ts(x) for x in ch.values())))
            and (h is None or (isinstance(h, list) and all(isinstance(x, str) for x in h))))


def line_errors(msgs: list) -> int:
    return sum(1 for m in msgs if errors(m, "adapter/message.schema.json"))


# variant -> (request, expected verdict of the reference client, lines: "valid" | "invalid" | "-")
VARIANT_EXPECT = {
    "malformed_line": ("list", "protocol:json", "-"),
    "non_object_line": ("list", "protocol:type", "-"),
    "unknown_type": ("list", "protocol:type", "-"),
    "missing_type": ("list", "protocol:type", "-"),
    "non_utf8": ("list", "protocol:utf8", "-"),
    "wrong_version": ("hello", "refused:protocol", "invalid"),
    "minor_version": ("hello", "refused:protocol", "invalid"),
    "no_protocol": ("hello", "refused:protocol", "invalid"),
    "hello_missing_source": ("hello", "refused:no_source", "valid"),
    "hello_wrong_kinds": ("hello", "refused:kinds", "valid"),
    "hello_bad_marks": ("hello", "refused:marks", "invalid"),
    "hello_twice": ("hello", "protocol:shape", "valid"),
    "timeout_hello": ("hello", "refused:timeout", "-"),
    "timeout_list": ("list", "refused:timeout", "-"),
    "timeout_fetch": ("fetch", "refused:timeout", "-"),
    "overflow": ("list", "protocol:overflow", "-"),
    "exit_nonzero_valid": ("list", "refused:exit", "valid"),
    "exit_refused_stderr": ("list", "refused:exit2", "valid"),
    "exit_usage": ("list", "protocol:exit3", "valid"),
    "signal": ("list", "refused:exit", "valid"),
    "grandchild": ("list", "refused:held_stdout", "-"),
    "missing_last": ("list", "protocol:last", "invalid"),
    "null_last": ("list", "ok", "valid"),
    "bad_last": ("list", "protocol:last", "invalid"),
    "offset_last": ("list", "ok", "valid"),
    "missing_key": ("list", "protocol:key", "invalid"),
    "multiline_key": ("list", "protocol:key", "invalid"),
    "dup_key": ("list", "protocol:dup_key", "valid"),
    "summary_bad_types": ("list", "protocol:summary_type", "invalid"),
    "missing_summary": ("list", "protocol:shape", "valid"),
    "two_summaries": ("list", "protocol:shape", "valid"),
    "candidate_after_summary": ("list", "protocol:shape", "valid"),
    "log_after_summary": ("list", "ok", "valid"),
    "blank_lines": ("list", "ok", "valid"),
    "no_trailing_newline": ("list", "ok", "valid"),
    "truncated": ("list", "ok", "valid"),
    "cap_ignores_decided": ("list", "ok", "valid"),
    "unknown_error_code": ("list", "protocol:error_code", "invalid"),
    "error_code_missing": ("list", "protocol:error_code", "invalid"),
    "item_code_on_list": ("list", "refused:item_code", "valid"),
    "error_then_valid": ("list", "refused:error", "valid"),
    "wrong_kind": ("fetch", "protocol:kind", "valid"),
    "external_key_differs": ("fetch", "ok", "valid"),
    "fetch_two_documents": ("fetch", "protocol:shape", "valid"),
    "fetch_no_document": ("fetch", "protocol:shape", "valid"),
    "fetch_email_body_text": ("fetch", "item:error", "invalid"),
    "fetch_body_html_mail": ("fetch", "ok", "valid"),
    "automation_judge": ("hello", "ok", "valid"),
    "fetch_meta_not_object": ("fetch", "protocol:meta", "invalid"),
    "fetch_refused": ("fetch", "refused:error", "valid"),
    "fetch_failed": ("fetch", "refused:error", "valid"),
    "fetch_excluded": ("fetch", "item:excluded", "valid"),
}
TIMEOUTS = {"hello": 2.0, "list": 3.0, "fetch": 3.0}


# ------------------------------------------------------------------------------------------------ A: good adapter
def check_good(tmp: Path) -> None:
    runs = json.loads((HERE / "runs.json").read_text())["runs"]
    rec = json.loads((HERE / "adapter" / "recorded" / "good.json").read_text())
    r = run_request([PY, str(ADAPTER), "hello", "--config", str(tmp)], 10, dict(os.environ))
    v, msgs = verdict("hello", r, "mail", "email")
    check("A", "hello", v == "ok" and line_errors(msgs) == 0 and r["stdout"].decode().splitlines() == rec["hello"], v)
    for s, kind in (("mail", "email"), ("tickets", "ticket"), ("chat", "slack"), ("meetings", "meeting_summary")):
        v, _ = verdict("hello", r, s, kind)
        check("A", f"hello serves {s} as {kind}", v == "ok", v)
    n_lines = n_bad = 0
    for run in runs:
        env = dict(os.environ, TKS_FIXED_NOW=run["now"])
        for s, kind in (("mail", "email"), ("tickets", "ticket"), ("chat", "slack"), ("meetings", "meeting_summary")):
            want = rec[run["run"]][s]
            # the files a daily run would pass, rebuilt from what the earlier runs listed
            (tmp / "decided.json").write_text(json.dumps(decided_before(rec, runs, run["run"], s)))
            (tmp / "known.json").write_text("{}")
            (tmp / "marks.json").write_text(json.dumps(marks_before(rec, runs, run["run"])))
            argv = [PY, str(ADAPTER), "list", "--source", s, "--since", want["argv_tail"][want["argv_tail"].index("--since") + 1],
                    "--config", str(tmp), "--known", str(tmp / "known.json"), "--decided", str(tmp / "decided.json")]
            if s == "chat":
                argv += ["--marks", str(tmp / "marks.json")]
            res = run_request(argv, 30, env)
            v, msgs = verdict("list", res, s, kind)
            bad = line_errors(msgs)
            n_lines += len(msgs)
            n_bad += bad
            same = res["stdout"].decode().splitlines() == want["list"]
            keys = [m["key"] for m in msgs if m["type"] == "candidate"]
            check("A", f"{run['run']} list {s}", v == "ok" and bad == 0 and same and keys == [c["key"] for c in run["sources"][s]],
                  f"verdict {v}, {bad} bad lines, same as recorded {same}")
            for k, c in zip(keys, run["sources"][s]):
                fr = run_request([PY, str(ADAPTER), "fetch", "--source", s, "--key", k, "--config", str(tmp)], 30, env)
                fv, fm = verdict("fetch", fr, s, kind)
                fb = line_errors(fm)
                n_lines += len(fm)
                n_bad += fb
                want_v = {"written": "ok", "excluded": "ok", "not_addressed": "item:not_addressed", "dropped": "item:dropped"}[c["outcome"]]
                same = fr["stdout"].decode().splitlines() == want["fetch"][k]["lines"]
                check("A", f"{run['run']} fetch {s} {k}", fv == want_v and fb == 0 and same, f"verdict {fv}, {fb} bad lines")
    check("A", f"all good-adapter lines schema-valid ({n_lines} lines)", n_bad == 0, f"{n_bad} invalid")


def decided_before(rec: dict, runs: list, run_id: str, source: str) -> dict:
    out = {}
    for r in runs:
        if r["run"] == run_id:
            break
        for line in rec[r["run"]][source]["list"]:
            m = json.loads(line)
            if m["type"] == "candidate":
                out[m["key"]] = m["last"]
    return out


def marks_before(rec: dict, runs: list, run_id: str) -> dict:
    out = {}
    for r in runs:
        if r["run"] == run_id:
            break
        for line in rec[r["run"]]["chat"]["list"]:
            m = json.loads(line)
            if m["type"] == "summary":
                out.update(m.get("channels", {}))
    return out


# ------------------------------------------------------------------------------------------------ B: variants
def check_variants(tmp: Path) -> None:
    sys.path.insert(0, str(HERE / "adapter"))
    import fake_adapter as FA
    missing = set(FA.VARIANTS) - {"good"} - set(VARIANT_EXPECT)
    check("B", "every variant has an expected verdict", not missing, ", ".join(sorted(missing)))
    env = dict(os.environ, TKS_FIXED_NOW="2030-03-08T23:30:00Z")
    (tmp / "decided.json").write_text("{}")
    (tmp / "known.json").write_text("{}")
    for v, (req, want, lines) in VARIANT_EXPECT.items():
        if SKIP_SLOW and v in ("timeout_hello", "timeout_list", "timeout_fetch", "overflow", "grandchild"):
            continue
        head = [PY, str(ADAPTER), "--variant", v]
        if req == "hello":
            argv = head + ["hello", "--config", str(tmp)]
        elif req == "list":
            argv = head + ["list", "--source", "mail", "--since", "2030-03-06", "--config", str(tmp), "--known",
                           str(tmp / "known.json"), "--decided", str(tmp / "decided.json")]
        else:
            argv = head + ["fetch", "--source", "mail", "--key", "m-002", "--config", str(tmp)]
        r = run_request(argv, TIMEOUTS[req], env)
        got, msgs = verdict(req, r, "mail", "email")
        ok = got == want
        bad = line_errors(msgs)
        if lines == "valid":
            ok = ok and bad == 0
        elif lines == "invalid":
            ok = ok and bad > 0
        extra = ""
        if v == "grandchild":
            ok = ok and r["secs"] < 6
            extra = f", returned after {r['secs']} s (grandchild holds stdout 20 s)"
        if v == "overflow":
            extra = f", read {len(r['stdout'])} bytes"
        if v == "truncated":
            summ = [m for m in msgs if m["type"] == "summary"]
            ok = ok and bool(summ) and summ[0].get("truncated") is True and sum(m["type"] == "candidate" for m in msgs) == 2
        check("B", f"variant {v} ({req})", ok, f"verdict {got} (want {want}), {bad} schema-invalid line(s), exit {r['code']}{extra}")


# ------------------------------------------------------------------------------------------------ C, D, E
def check_files() -> None:
    files = HERE / "adapter" / "recorded" / "run-files"
    for f in sorted(files.glob("decided-*.json")):
        e = errors(json.loads(f.read_text()), "adapter/decided.schema.json")
        check("C", f.name, not e, str(e[:2]))
    for name, schema in (("marks-chat.json", "adapter/marks.schema.json"), ("known.json", "adapter/known.schema.json")):
        e = errors(json.loads((files / name).read_text()), schema)
        check("C", name, not e, str(e[:2]))
    cfg = HERE / "config"
    sub = lambda t: t.replace("@@FIXTURES@@", str(HERE)).replace("@@WORKSPACE@@", "/tmp/e2e-workspace")
    for f in [cfg / "pull_sources.template.json", *sorted((cfg / "variants").glob("*.json"))]:
        e = errors(json.loads(sub(f.read_text())), "config/pull_sources.schema.json")
        check("D", f"pull_sources {f.name}", not e, str(e[:2]))
    for name, schema in (("excludes.toml", "config/excludes.schema.json"), ("tks-agent.toml", "config/agent.schema.json"),
                         ("tks-agent.compact.toml", "config/agent.schema.json")):
        try:
            e = errors(toml_loads((cfg / name).read_text()), schema)
        except Exception as x:  # noqa: BLE001
            e = [str(x)]
        check("D", name, not e, str(e[:2]))
    for name, schema in (("pull_state.initial.json", "config/pull_state.schema.json"), ("seed.json", "config/seed.schema.json"),
                         ("policies.overlay.json", "config/policies.schema.json")):
        e = errors(json.loads((cfg / name).read_text()), schema)
        check("D", name, not e, str(e[:2]))
    import re
    ex = toml_loads((cfg / "excludes.toml").read_text())
    rx = re.compile(ex["secrets"]["lantern_token"])
    corpus = json.loads((HERE / "corpus" / "corpus.json").read_text())["items"]
    hits = sorted({it["key"] for it in corpus if rx.search(json.dumps(it["meta"]))})
    check("D", "the secret pattern matches exactly m-004", hits == ["m-004"], str(hits))
    subj = re.compile(ex["subjects"][0])
    hits = sorted({it["key"] for it in corpus if subj.search(it["meta"].get("subject", ""))})
    check("D", "the subject rule matches exactly m-012", hits == ["m-012"], str(hits))
    man = HERE / "corpus" / "manual"
    raw = (man / "offsite-notes.md").read_bytes()
    check("E", "offsite-notes.md starts with a UTF-8 BOM and uses CRLF", raw.startswith(b"\xef\xbb\xbf---\r\n") and b"\r\n" in raw)
    for name, want_valid in (("offsite-notes.md", True), ("vendor-notes.md", False)):
        fm = front_matter((man / name).read_text(encoding="utf-8"))
        e = errors(fm, "doc/front_matter.schema.json")
        check("E", f"front matter of {name} {'valid' if want_valid else 'invalid (WSC-6)'}", (not e) == want_valid, str(e[:2]))
    dd = HERE / "corpus" / "dropfolder" / "2030-03-14" / "beacon-retention.md"
    check("E", "beacon-retention.md (drop folder) uses CRLF header lines", b"Title: beacon retention\r\n" in dd.read_bytes())


def front_matter(text: str) -> dict:
    """The safe-design reading (BOM dropped, newlines normalised); keys as written, so a bad key stays visible to the schema."""
    t = text.lstrip("\ufeff").replace("\r\n", "\n")
    if not t.startswith("---\n"):
        return {}
    block = t[4:].split("\n---\n", 1)[0]
    out = {}
    for line in block.split("\n"):
        if not line.strip():
            continue
        k, _, v = line.partition(":")
        v = v.strip().strip("'\"")
        out[k.strip()] = [x.strip() for x in v.split(",") if x.strip()] if k.strip() == "flags" else v
    return out


# ------------------------------------------------------------------------------------------------ F, G
def check_model() -> None:
    data = json.loads((HERE / "model" / "answers.json").read_text())
    spec_dir = Path(os.environ.get("TKS_SPEC_SCHEMAS", SCH_ROOT / "schemas"))
    spec = Registry(spec_dir) if (spec_dir / "ExtractChunkResponse.json").exists() else None
    n1 = n2 = bad_ok = spec_ok = spec_n = 0
    for key, e in data["entries"].items():
        er = errors(e["pass1"], "pass1_answer.schema.json", LOCAL)
        n1 += 1
        check("F", f"{e['id']} pass1", not er, str(er[:2]))
        v = e["pass2"]
        good, bad = [], []
        if isinstance(v, list):
            good, bad = [v[-1]], v[:-1]
        elif v.get("__always_invalid__"):
            bad = [v["answer"]]
        elif v.get("__nothing_missing__"):
            good = [{"facts": [], "records": [], "entities": [], "new_terms": [], "unresolved_mentions": [], "nothing_missing": True,
                     "paragraphs_checked": 1}]
        else:
            good = [v]
        for g in good:
            n2 += 1
            er = errors(g, "pass2_answer.schema.json", LOCAL)
            check("F", f"{e['id']} pass2", not er, str(er[:2]))
            if spec is not None:
                spec_n += 1
                spec_ok += not validate(g, spec.load("ExtractChunkResponse.json"), spec, "ExtractChunkResponse.json")
        for b in bad:
            er = errors(b, "pass2_answer.schema.json", LOCAL)
            bad_ok += bool(er)
            check("F", f"{e['id']} pass2 deliberately invalid attempt fails", bool(er))
        if key != "sha256:" + __import__("hashlib").sha256(norm(e["anchor"]).encode()).hexdigest():
            check("F", f"{e['id']} key is the anchor hash", False)
    check("F", f"{n1} pass-1 and {n2} pass-2 canned answers, {bad_ok} invalid attempts", True)
    if spec is not None:
        print(f"info F: {spec_ok} of {spec_n} pass-2 answers validate against the spec's ExtractChunkResponse.json (finding E2E-F2)")


def norm(s: str) -> str:
    import unicodedata
    s = unicodedata.normalize("NFC", s).replace("\ufeff", "").replace("\r\n", "\n").replace("\r", "\n")
    return " ".join(s.split()).casefold()


def check_expected() -> None:
    ex = json.loads((HERE / "expected" / "expected.json").read_text())["assertions"]
    runs = {r["run"] for r in json.loads((HERE / "runs.json").read_text())["runs"]}
    plan = (HERE / "TEST-PLAN.md").read_text() if (HERE / "TEST-PLAN.md").exists() else ""
    for a in ex:
        check("G", f"{a['id']} after {a['after']}", a["after"] in runs | {"every", "final"})
    tags = sorted({t for a in ex for t in a["covers"]})
    missing = [t for t in tags if f"`{t}`" not in plan]
    check("G", f"every covers tag ({len(tags)}) is named in TEST-PLAN.md", not missing, ", ".join(missing))


def check_model_selftest(tmp: Path) -> None:
    sys.path.insert(0, str(HERE / "tools"))
    import corpus_def as C
    from build_fixtures import text_of
    state = tmp / "model-state"
    if state.exists():  # a killed earlier run leaves its attempt counters; the attempt checks need them at 0
        for f in state.iterdir():
            f.unlink()
    model = [PY, str(HERE / "model" / "fake_model.py"), "--answers", str(HERE / "model" / "answers.json"), "--state", str(state)]
    entries = json.loads((HERE / "model" / "answers.json").read_text())["entries"]
    by_id = {e["id"]: e for e in entries.values()}

    def ask(prompt: str):
        p = subprocess.run(model, input=prompt, capture_output=True, text=True, timeout=30)
        return p.returncode, (json.loads(p.stdout) if p.returncode == 0 else p.stderr.strip())

    for it in C.ITEMS:
        if it["outcome"] != "written":
            continue
        text = text_of(it)
        e = by_id[it["id"]]
        p1 = ("You are the FIRST reader of a document in a multi-pass extraction pipeline.\n\nDocument id: d-1   type=x   date=2030-03-04\n\n"
              "## The document has been split into these chunks (use these ids)\nc001 (prose, 0-100)\nc002 (prose, 100-200)\n\n"
              f"## First part of the document\n\"\"\"{text}\"\"\"\n")
        code, ans = ask(p1)
        want = json.loads(json.dumps(e["pass1"]).replace('"@@ALL_CHUNKS@@"', '["c001", "c002"]'))
        check("H", f"{it['id']} pass1", code == 0 and ans == want, str(ans)[:120] if code else "")
        p2 = ("You are a knowledge extractor. Extract durable facts from the document below.\n\n"
              f"## CHUNK c001 (1 of 1) \u2014 kind: prose; characters 0-{len(text)} of {len(text)}\n\"\"\"{text}\"\"\"\n"
              "# RESPONSE FORMAT ... add \"nothing_missing\": true and \"paragraphs_checked\": the number of paragraphs (blocks "
              "separated by blank lines) you read in this chunk (it has 1)\n")
        v = e["pass2"]
        if isinstance(v, list):
            got = [ask(p2) for _ in range(len(v) + 1)]
            ok = all(c == 0 for c, _ in got) and [a for _, a in got] == [*v, v[-1]]
            check("H", f"{it['id']} pass2 attempts {len(v) + 1} (invalid first)", ok)
        elif v.get("__always_invalid__"):
            got = [ask(p2) for _ in range(3)]
            check("H", f"{it['id']} pass2 always invalid", all(c == 0 and a == v["answer"] for c, a in got))
        elif v.get("__nothing_missing__"):
            code, ans = ask(p2)
            check("H", f"{it['id']} pass2 coverage proof", code == 0 and ans.get("nothing_missing") is True
                  and ans.get("paragraphs_checked") == 1)
        else:
            code, ans = ask(p2)
            check("H", f"{it['id']} pass2", code == 0 and ans == v, str(ans)[:120] if code else "")
    code, _ = ask("## CHUNK c001 (1 of 1) \u2014 kind: prose\n\"\"\"An unrelated text about nothing in the corpus.\"\"\"\n")
    check("H", "unknown chunk text is a miss (exit 3)", code == 3)
    code, _ = ask("You are an INDEPENDENT REVIEWER doing PASS 3\n## CHUNK c001 (1 of 1)\n\"\"\"x\"\"\"\n")
    check("H", "a pass-3 prompt is a miss (exit 3)", code == 3)
    misses = (state / "misses.jsonl").read_text().splitlines()
    calls = (state / "calls.jsonl").read_text()
    check("H", "two misses logged", len(misses) == 2, str(len(misses)))
    check("H", "calls.jsonl holds no prompt text", "moves orchard-api off the old queue" not in calls)
    for f in state.iterdir():
        f.unlink()
    state.rmdir()


def main() -> int:
    tmp = HERE / ".validate-tmp"
    tmp.mkdir(exist_ok=True)
    try:
        check_good(tmp)
        check_variants(tmp)
        check_files()
        check_model()
        check_expected()
        check_model_selftest(tmp)
    finally:
        for f in tmp.iterdir():
            f.unlink()
        tmp.rmdir()
    failed = [r for r in RESULTS if not r[2]]
    by = {}
    for g, _, ok, _ in RESULTS:
        by.setdefault(g, [0, 0])[0 if ok else 1] += 1
    print("group  passed  failed")
    for g in sorted(by):
        print(f"{g:5}  {by[g][0]:6}  {by[g][1]:6}")
    print(f"{len(RESULTS) - len(failed)} of {len(RESULTS)} checks passed")
    return 0 if not failed else 1


if __name__ == "__main__":
    sys.exit(main())
