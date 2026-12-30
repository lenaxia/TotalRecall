#!/usr/bin/env python3
"""Generate every fixture file of this directory from tools/corpus_def.py and tools/expectations_def.py.

    python3 tools/build_fixtures.py        (deterministic: the same inputs give byte-identical outputs)

Checks while building (exit 1 on any): every quote of a canned answer is verbatim in its item's text (except the deliberately
invalid attempts), every anchor matches exactly one canned entry for every item text, every record / fact uses the closed
vocabularies of the extraction validators, dates are calendar dates, and the adapter's recorded listings equal the scripted runs.
"""
from __future__ import annotations

import sys as _sys

_sys.dont_write_bytecode = True

import datetime as dt
import hashlib
import json
import os
import subprocess
import sys
import unicodedata
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(HERE))
import corpus_def as C  # noqa: E402
import expectations_def as X  # noqa: E402

ADAPTER_SOURCES = ("mail", "tickets", "chat", "meetings")
REC_KINDS = {"action", "decision", "blocker", "milestone", "event", "risk"}
REC_STATUSES = {"open", "done", "blocked", "planned", "hedged"}
PREDICATES = {"uses", "owns", "reports_to", "member_of", "status", "target_date", "replaces", "part_of", "depends_on", "related_to"}
STATUS_VALUES = {"at risk", "beta", "blocked", "deprecated", "done", "ga", "in development", "on track", "paused", "planned"}
MODES = {"FORWARD_DECISION", "OBSERVATION", "BACKGROUND_RESTATEMENT", "HEDGED", "CONDITIONAL", "RETRACTION"}
TRES = {"EXPLICIT_DATE", "RELATIVE_RESOLVED", "DEFAULTED_TO_OBSERVED", "UNKNOWN"}
CATEGORY_TYPES = {"meeting_notes", "email_thread", "ticket", "design_doc", "plan_or_schedule", "status_report", "chat",
                  "contract", "log_or_alert", "other"}
ITEM_KINDS = {"actions", "decisions", "blockers", "milestones", "events", "risks", "ownership", "dependencies",
              "status_changes", "dates"}
PROBLEMS: list = []


def norm(s: str) -> str:
    s = unicodedata.normalize("NFC", s).replace("\ufeff", "").replace("\r\n", "\n").replace("\r", "\n")
    return " ".join(s.split()).casefold()


def ws(s: str) -> str:
    return " ".join(s.replace("\ufeff", "").split())


def sha(s: str) -> str:
    return hashlib.sha256(s.encode("utf-8")).hexdigest()


def dump(path: Path, obj, indent=1) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(obj, indent=indent, ensure_ascii=False, sort_keys=True) + "\n", encoding="utf-8")


def is_date(s) -> bool:
    try:
        dt.date.fromisoformat(s)
        return len(s) == 10
    except (TypeError, ValueError):
        return False


def text_of(it: dict) -> str:
    if "text" in it:
        return it["text"]
    m = it["meta"]
    parts = [m.get("subject", "")]
    parts += [x["text"] for x in m.get("messages", [])]
    parts += [m.get("description", ""), m.get("body_text", "")]
    parts += [e["text"] for e in m.get("entries", [])]
    return "\n".join(p for p in parts if p)


# ------------------------------------------------------------------------------------------------ checks
def check_answer(it: dict) -> None:
    if it["outcome"] != "written":
        if it.get("answer"):
            PROBLEMS.append(f"{it['id']}: an answer for an item that is not written")
        return
    ans = it.get("answer")
    if not ans:
        PROBLEMS.append(f"{it['id']}: written but no canned answer")
        return
    p1 = ans["pass1"]
    if p1["category_type"] not in CATEGORY_TYPES:
        PROBLEMS.append(f"{it['id']}: category_type {p1['category_type']}")
    for k in p1["expected_item_kinds"]:
        if k["kind"] not in ITEM_KINDS:
            PROBLEMS.append(f"{it['id']}: item kind {k['kind']}")
    text = ws(text_of(it))
    attempts = ans["pass2"] if isinstance(ans["pass2"], list) else [ans["pass2"]]
    for n, a in enumerate(attempts):
        if a.get("__always_invalid__") or a.get("__nothing_missing__"):
            continue
        deliberately_bad = isinstance(ans["pass2"], list) and n < len(attempts) - 1
        bad = []
        for r in a.get("records", []):
            if r["kind"] not in REC_KINDS or r["status"] not in REC_STATUSES:
                bad.append(f"record kind/status {r['kind']}/{r['status']}")
            if ws(r["quote"]) not in text:
                bad.append(f"record quote not verbatim: {r['quote'][:50]!r}")
            if r.get("due") is not None and not is_date(r["due"]):
                bad.append(f"due {r['due']}")
        for f in a.get("facts", []):
            if f["predicate"] not in PREDICATES or f["assertion_mode"] not in MODES or f["time_resolution"] not in TRES:
                bad.append(f"fact vocab {f['predicate']}/{f['assertion_mode']}/{f['time_resolution']}")
            if f["predicate"] == "status" and f["object"] not in STATUS_VALUES:
                bad.append(f"status value {f['object']}")
            if f["predicate"] == "target_date" and not is_date(f["object"]):
                bad.append(f"target_date {f['object']}")
            if f["valid_from"] is not None and not is_date(f["valid_from"]):
                bad.append(f"valid_from {f['valid_from']}")
            if ws(f["quote"]) not in text:
                bad.append(f"fact quote not verbatim: {f['quote'][:50]!r}")
            if set(f["qualifiers"]) - ({"milestone"} if f["predicate"] == "target_date" else {"region"} if f["predicate"] == "owns" else set()):
                bad.append(f"qualifiers {f['qualifiers']}")
        for e in a.get("entities", []):
            if ws(e["quote"]) not in text:
                bad.append(f"entity quote not verbatim: {e['quote'][:50]!r}")
        if deliberately_bad and not bad:
            PROBLEMS.append(f"{it['id']}: attempt {n} is meant to be invalid but passes the checks")
        if not deliberately_bad and bad:
            PROBLEMS.extend(f"{it['id']} attempt {n}: {b}" for b in bad)


def build_entries(items: list) -> dict:
    written = [it for it in items if it["outcome"] == "written"]
    texts = {it["id"]: norm(text_of(it)) for it in items}
    entries = {}
    for it in written:
        an = norm(it["anchor"])
        if an not in texts[it["id"]]:
            PROBLEMS.append(f"{it['id']}: anchor not in its own text")
        # forbid: the anchors of every other written version whose text also holds this anchor (a later revision)
        forbid = [o["anchor"] for o in written if o["id"] != it["id"] and an in texts[o["id"]]]
        key = "sha256:" + sha(an)
        if key in entries:
            PROBLEMS.append(f"{it['id']}: duplicate anchor")
        e = {"id": it["id"], "anchor": it["anchor"], "forbid": forbid, "pass1": it["answer"]["pass1"],
             "pass2": it["answer"]["pass2"], "doc": {"source": it["src"], "key": it["key"], "rev": it["rev"]}}
        for k in ("wrong", "invalid"):
            if it.get(k):
                e[k] = it[k]
        entries[key] = e
    for it in written:  # every item text must select exactly its own entry
        hay = texts[it["id"]]
        hits = [e["id"] for e in entries.values()
                if norm(e["anchor"]) in hay and not any(norm(f) in hay for f in e["forbid"])]
        if hits != [it["id"]]:
            PROBLEMS.append(f"{it['id']}: anchor lookup selects {hits}")
    return entries


# ------------------------------------------------------------------------------------------------ runs
def runs(items: list) -> list:
    out, prev = [], None
    for i, day in enumerate(C.RUN_DAYS):
        now = day + C.RUN_TIME
        new = [it for it in items if (prev is None or it["last"] > prev) and it["last"] <= now]
        r = {"run": f"R{i + 1:02d}", "day": day, "now": now, "TKS_FIXED_NOW": now, "sources": {}, "drop_folder": {},
             "manual_add": []}
        for s in ADAPTER_SOURCES:
            r["sources"][s] = [{"key": it["key"], "rev": it["rev"], "last": it["last"], "outcome": it["outcome"]}
                               for it in sorted(new, key=lambda x: (x["last"], x["key"])) if it["src"] == s]
        drop = {}
        for it in items:
            if it["src"] == "design" and it["last"] <= now:
                if it["key"] not in drop or it["rev"] > drop[it["key"]]["rev"]:
                    drop[it["key"]] = it
        r["drop_folder"] = {k: f"corpus/dropfolder/{v['day']}/{k}" for k, v in sorted(drop.items())}
        r["design_new"] = [{"key": it["key"], "rev": it["rev"], "outcome": it["outcome"]} for it in new if it["src"] == "design"]
        r["manual_add"] = [{"file": f"corpus/manual/{it['key']}", "date_arg": it.get("add_date"), "kind": "note"}
                           for it in new if it["src"] == "manual"]
        r["steps"] = ["tks daily begin", *[f"tks daily candidates --source {s}" for s in (*ADAPTER_SOURCES, "design")],
                      "tks daily take --source <s> --key <every listed key>", *(["tks add <manual file> --date <date_arg>"] if r["manual_add"] else []),
                      "tks agent drain (fake model)", "tks daily source --source <s> --status ok (each)", "tks daily finish",
                      "check expected/expected.json assertions with after == this run, and every invariant"]
        out.append(r)
        prev = now
    return out


def recorded_listings(items_path: Path, run_list: list) -> dict:
    """Run the good adapter as the daily run would (decided = what earlier runs listed) and keep its output per run."""
    rec, decided, marks = {}, {s: {} for s in ADAPTER_SOURCES}, {}
    tmp = ROOT / "adapter" / "recorded" / ".tmp"
    tmp.mkdir(parents=True, exist_ok=True)
    py = sys.executable
    hello = subprocess.run([py, str(ROOT / "adapter" / "fake_adapter.py"), "hello", "--config", str(tmp)],
                           capture_output=True, text=True, timeout=30, stdin=subprocess.DEVNULL)
    rec["hello"] = hello.stdout.splitlines()
    last_pull = None
    for r in run_list:
        env = dict(os.environ, TKS_FIXED_NOW=r["now"])
        per = {}
        for s in ADAPTER_SOURCES:
            since = (dt.datetime.fromisoformat(last_pull.replace("Z", "+00:00")) - dt.timedelta(days=1)) if last_pull else None
            since_s = (since.strftime("%Y-%m-%d") if s in ("mail", "meetings") else since.strftime("%Y-%m-%dT%H:%M:%SZ")) if since else "2030-03-01"
            (tmp / "decided.json").write_text(json.dumps(decided[s]))
            (tmp / "known.json").write_text("{}")
            argv = [py, str(ROOT / "adapter" / "fake_adapter.py"), "list", "--source", s, "--since", since_s, "--config", str(tmp),
                    "--known", str(tmp / "known.json"), "--decided", str(tmp / "decided.json")]
            if s == "chat":
                (tmp / "marks.json").write_text(json.dumps(marks))
                argv += ["--marks", str(tmp / "marks.json")]
            p = subprocess.run(argv, capture_output=True, text=True, timeout=30, env=env, stdin=subprocess.DEVNULL)
            lines = p.stdout.splitlines()
            got = [json.loads(x) for x in lines if x.strip()]
            cands = [g for g in got if g["type"] == "candidate"]
            want = [c["key"] for c in r["sources"][s]]
            if [c["key"] for c in cands] != want:
                PROBLEMS.append(f"{r['run']} {s}: adapter lists {[c['key'] for c in cands]}, runs.json says {want}")
            fetches = {}
            for c in cands:
                q = subprocess.run([py, str(ROOT / "adapter" / "fake_adapter.py"), "fetch", "--source", s, "--key", c["key"],
                                    "--config", str(tmp)], capture_output=True, text=True, timeout=30, env=env,
                                   stdin=subprocess.DEVNULL)
                fetches[c["key"]] = {"exit": q.returncode, "lines": q.stdout.splitlines()}
                decided[s][c["key"]] = c["last"]
            summ = [g for g in got if g["type"] == "summary"][-1]
            for ch, ts in summ.get("channels", {}).items():
                marks[ch] = ts
            per[s] = {"argv_tail": [x.replace(str(tmp), "@@RUN@@") for x in argv[2:]], "exit": p.returncode, "list": lines,
                      "fetch": fetches}
        rec[r["run"]] = per
        last_pull = r["now"]
    files = ROOT / "adapter" / "recorded" / "run-files"
    for s in ADAPTER_SOURCES:
        dump(files / f"decided-{s}.json", decided[s])
    dump(files / "marks-chat.json", marks)
    known = {}
    for it in C.ITEMS:
        if it["outcome"] == "written" and it["src"] in ADAPTER_SOURCES:
            known[it["key"]] = {"doc_id": f"doc-{sha(it['key'])[:12]}", "external_key": it["key"], "date": it["day"],
                                "modified": it["day"], "source": it["src"]}
    dump(files / "known.json", known)
    for f in tmp.iterdir():
        f.unlink()
    tmp.rmdir()
    return rec


# ------------------------------------------------------------------------------------------------ configs
def configs() -> None:
    cfg = ROOT / "config"
    fx = "@@FIXTURES@@"
    adapter = lambda v=None: {"type": "command", "argv": ["python3", f"{fx}/adapter/fake_adapter.py", *(["--variant", v] if v else [])],
                              "hello_timeout_seconds": 10, "list_timeout_seconds": 60, "fetch_timeout_seconds": 30}
    good = {"sources": [
        {"name": "design", "kind": "design_doc", "adapter": {"type": "drop_folder"}, "folder": "@@WORKSPACE@@/inbox/design"},
        {"name": "mail", "kind": "email", "adapter": adapter()},
        {"name": "tickets", "kind": "ticket", "adapter": adapter()},
        {"name": "chat", "kind": "slack", "label": "chat thread", "window": "time", "adapter": adapter()},
        {"name": "meetings", "kind": "meeting_summary", "adapter": adapter()}],
        "e2e_fake": {"corpus": f"{fx}/corpus/corpus.json"}}
    dump(cfg / "pull_sources.template.json", good)
    sys.path.insert(0, str(ROOT / "adapter"))
    import fake_adapter as FA  # noqa: E402
    vdir = cfg / "variants"
    for v, (req, what) in FA.VARIANTS.items():
        if v == "good":
            continue
        a = adapter(v)
        if v.startswith("timeout_"):
            a.update({"hello_timeout_seconds": 2, "timeout_seconds": 3})
        if v in ("grandchild", "overflow"):
            a.update({"timeout_seconds": 10})
        src = "chat" if v in () else "mail"
        dump(vdir / f"{v}.pull_sources.template.json",
             {"sources": [{"name": src, "kind": "email", "adapter": a}], "e2e_fake": {"corpus": f"{fx}/corpus/corpus.json"},
              "e2e_variant": {"name": v, "request": req, "what": what}})
    (cfg / "excludes.toml").write_text(
        "# e2e fixtures: what the daily run must never ingest\n"
        "ids = [\"m-999\"]\n"
        "subjects = [\"^Personal:\"]\n"
        "phrases = []\n\n"
        "[secrets]\n"
        "lantern_token = '\\blnt_[A-Za-z0-9]{20,}\\b'\n", encoding="utf-8")
    dump(cfg / "pull_state.initial.json", {"version": 1, "sources": {}})
    dump(cfg / "seed.json", {
        "people": {f"person:{n.lower().replace(' ', '-')}": {"type": "Person", "name": n, "aliases": al}
                   for k, (n, _, al) in C.PEOPLE.items() if k not in ("pell", "bot")},
        "services": {i: {"type": t, "name": n, "aliases": al} for i, (n, t, al) in C.SERVICES.items()}})
    dump(cfg / "policies.overlay.json", {"poc": {"owner": C.OWNER_ID, "owner_roles": [], "passes": {"review": 0, "relations": 0}}})
    (cfg / "tks-agent.toml").write_text(
        "# e2e fixtures: the agent config of the drain. Mode 0600 at use (the agent refuses a group/other-readable file).\n"
        "# ${E2E_WORKSPACE}, ${E2E_FIXTURES} and ${E2E_STATE} are expanded by tks-agent from the environment.\n"
        "workspace = \"${E2E_WORKSPACE}\"\n\n"
        "[transport]\n"
        "type = \"command\"\n"
        "argv = [\"python3\", \"${E2E_FIXTURES}/model/fake_model.py\", \"--answers\", \"${E2E_FIXTURES}/model/answers.json\", "
        "\"--state\", \"${E2E_STATE}\", \"--pins\", \"${E2E_FIXTURES}/model/pins.json\"]\n"
        "prompt_via = \"stdin\"\n"
        "timeout_seconds = 30\n"
        "local = true\n\n"
        "[drain]\n"
        "workers = 1\n"
        "max_item_tries = 3\n"
        "backoff_base_seconds = 0\n"
        "backoff_max_seconds = 0\n", encoding="utf-8")
    (cfg / "tks-agent.compact.toml").write_text(
        (cfg / "tks-agent.toml").read_text().replace("[drain]", "[passes]\ncompact = 1\n\n[drain]"), encoding="utf-8")


# ------------------------------------------------------------------------------------------------ expected
def expected_md(run_list: list) -> str:
    lines = ["# Expected outcomes of the scripted e2e runs", "",
             "Generated by tools/build_fixtures.py from tools/expectations_def.py (machine-readable copy: expected.json). "
             "`after` names the run (runs.json) after whose `finish` the assertion is checked; `every` = after every run. "
             "MUST = a failure is a defect; SHOULD = target behaviour, a failure is triaged (the note names the known gap). "
             "Invariants (inv) must hold after every later run too. Phrases are matched case-insensitively in the answer text; "
             "`band (date)` means the row is in that band of tks_my_asks with that due date.", "",
             "## Runs", "", "| run | day (PT) | TKS_FIXED_NOW | new items (source: key@rev outcome) |", "|---|---|---|---|"]
    for r in run_list:
        new = [f"{s}: {c['key']}@r{c['rev']}{'' if c['outcome'] == 'written' else ' ' + c['outcome']}"
               for s, cs in r["sources"].items() for c in cs]
        new += [f"design: {d['key']}@r{d['rev']}" for d in r["design_new"]]
        new += [f"manual: {m['file'].rsplit('/', 1)[1]} (tks add --date {m['date_arg']})" for m in r["manual_add"]]
        lines.append(f"| {r['run']} | {r['day']} | {r['now']} | {'; '.join(new)} |")
    lines += ["", "## Assertions", "", "| id | after | tool / ask | must show | must never show | level | inv | covers |",
              "|---|---|---|---|---|---|---|---|"]
    esc = lambda s: str(s).replace("|", "\\|")
    for x in X.A:
        ask = x["tool"] + (" " + json.dumps(x["ask"], ensure_ascii=False) if x["ask"] else "")
        lines.append(f"| {x['id']} | {x['after']} | {esc(ask)} | {esc('; '.join(x['expect']))} | {esc('; '.join(x['never']))} | "
                     f"{x['level']} | {'yes' if x['invariant'] else ''} | {', '.join(x['covers'])} |")
    lines += ["", "## Notes", ""]
    lines += [f"- **{x['id']}**: {x['note']}" for x in X.A if x["note"]]
    return "\n".join(lines) + "\n"


def main() -> int:
    items = C.ITEMS
    ids = [it["id"] for it in items]
    if len(set(ids)) != len(ids):
        PROBLEMS.append("duplicate item ids")
    for it in items:
        check_answer(it)
    entries = build_entries(items)
    # corpus for the adapter, drop folder and manual files
    served = [{k: v for k, v in it.items() if k in ("id", "src", "key", "rev", "day", "last", "channel", "meta", "outcome", "fetch_error")}
              for it in items if it["src"] in ADAPTER_SOURCES]
    dump(ROOT / "corpus" / "corpus.json", {"note": "synthetic; served by adapter/fake_adapter.py; generated by tools/build_fixtures.py",
                                           "owner": C.OWNER_ID, "tz": "America/Los_Angeles", "items": served})
    for it in items:
        if it["src"] == "design":
            p = ROOT / "corpus" / "dropfolder" / it["day"] / it["key"]
        elif it["src"] == "manual":
            p = ROOT / "corpus" / "manual" / it["key"]
        else:
            continue
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(it["text"].encode("utf-8"))
    index = [{"id": it["id"], "source": it["src"], "key": it["key"], "rev": it["rev"], "day": it["day"], "last": it["last"],
              "outcome": it["outcome"], "covers": it["covers"], **({"wrong": it["wrong"]} if it.get("wrong") else {}),
              **({"invalid": it["invalid"]} if it.get("invalid") else {})} for it in items]
    dump(ROOT / "corpus" / "index.json", {"items": index})
    dump(ROOT / "model" / "answers.json", {
        "version": 1,
        "lookup": "sha256 of the normalised anchor (NFC, no BOM, LF, whitespace runs -> one space, casefold); the entry whose "
                  "normalised anchor occurs in the normalised chunk text and none of whose forbid phrases does",
        "entries": entries})
    pins = ROOT / "model" / "pins.json"
    if not pins.exists():
        dump(pins, {"note": "chunk_sha256 -> entry key; empty until P6 freezes the real chunk texts (fake_model writes "
                            "<state>/pins.jsonl; tools/freeze_pins.py turns it into this file)", "pins": {}})
    run_list = runs(items)
    dump(ROOT / "runs.json", {"tz_note": C.TZ_NOTE, "owner": C.OWNER_ID, "runs": run_list})
    configs()
    rec = recorded_listings(ROOT / "corpus" / "corpus.json", run_list)
    dump(ROOT / "adapter" / "recorded" / "good.json", rec)
    dump(ROOT / "expected" / "expected.json", {"assertions": X.A, "secret": X.SECRET})
    (ROOT / "expected" / "EXPECTED.md").write_text(expected_md(run_list), encoding="utf-8")
    if PROBLEMS:
        print("\n".join(PROBLEMS))
        print(f"{len(PROBLEMS)} problem(s)")
        return 1
    print(f"ok: {len(items)} item versions, {len(entries)} canned entries, {len(run_list)} runs, {len(X.A)} assertions")
    return 0


if __name__ == "__main__":
    sys.exit(main())
