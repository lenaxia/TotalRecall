"""The clarification queue — where the user answers what the system cannot.

  python3 -m tks.clarify list                     # open items
  python3 -m tks.clarify export answers.json      # dump open items to a file for the user
  python3 -m tks.clarify apply answers.json       # user's answers -> registry actions
  python3 -m tks.clarify resolve "Surface" alias sync-engine
  python3 -m tks.clarify resolve "Surface" new Project project-hydra
  python3 -m tks.clarify resolve "Surface" noise
  python3 -m tks.clarify requeue                  # docs to re-extract after resolutions

Answer forms:  alias:<entity_id>   new:<EntityType>:<entity_id>   noise
Every resolution writes the registry (alias / entity / ignore-list) and names the
docs to re-extract — improving the glossary is a re-run, never an edit.
"""
from __future__ import annotations

import json
import sys

from .paths import DB
from .store import Store


def _store() -> Store:
    return Store(str(DB))


def _fmt(c: dict) -> str:
    tag = f" fuzzy@{c['confidence']:.2f} -> {c['entity_id']}" if c["confidence"] else ""
    return f"  {c['surface']!r:35s} first seen: {c['first_doc']}{tag}"


def main():
    cmd = sys.argv[1] if len(sys.argv) > 1 else "list"
    store = _store()
    if cmd == "list":
        pending = store.pending_clarifications()
        if not pending:
            print("queue empty — nothing needs your input")
            return
        print(f"{len(pending)} item(s) need clarification:\n")
        for c in pending:
            print(_fmt(c))
        print("\nanswer forms: alias:<entity_id> | new:<Type>:<entity_id> | noise")
    elif cmd == "export":
        path = sys.argv[2]
        pending = store.pending_clarifications()
        out = {c["surface"]: "" for c in pending}
        json.dump(out, open(path, "w"), indent=2)
        print(f"wrote {path} — fill values with alias:<id> | new:<Type>:<id> | noise, then: "
              f"python3 -m tks.clarify apply {path}")
    elif cmd == "apply":
        path = sys.argv[2]
        answers = json.load(open(path))
        for surface, answer in answers.items():
            if not answer:
                continue
            _do_resolve(store, surface, answer)
        _print_requeue(store)
    elif cmd == "resolve":
        surface, answer = sys.argv[2], sys.argv[3]
        _do_resolve(store, surface, answer)
        _print_requeue(store)
    elif cmd == "requeue":
        _print_requeue(store)
    else:
        print(__doc__)


def _normalize(answer) -> str:
    if isinstance(answer, dict):
        a = answer.get("action")
        if a == "new_entity":
            return f"new:{answer.get('kind')}:{answer.get('entity_id')}"
        if a == "alias":
            return f"alias:{answer.get('entity_id')}"
        return a or ""
    return answer


def _do_resolve(store: Store, surface: str, answer: str):
    answer = _normalize(answer)
    if answer.startswith("alias:"):
        store.resolve_clarification(surface, "alias", entity_id=answer.split(":", 1)[1])
    elif answer.startswith("new:"):
        _, kind, eid = answer.split(":", 2)
        store.resolve_clarification(surface, "new_entity", entity_id=eid, kind=kind)
    elif answer == "noise":
        store.resolve_clarification(surface, "noise")
    else:
        sys.exit(f"bad answer form for {surface!r}: {answer!r}")
    print(f"resolved {surface!r} -> {answer}")
    _log_registry_event(store, surface, answer)


def _log_registry_event(store: Store, surface: str, answer: str):
    """Registry edits are logged events — the DB is rebuildable from seed + log (invariant #2)."""
    from .paths import CORPUS
    log = CORPUS / "registry_log.jsonl"
    c = store.resolved_clarification(surface) or {}
    with open(log, "a") as f:
        f.write(json.dumps({"surface": surface, "status": c.get("status"),
                            "entity_id": c.get("entity_id"), "kind": c.get("kind")}) + "\n")


def _print_requeue(store: Store):
    """Docs whose unresolved surfaces are now resolvable — they owe a re-extraction."""
    surfaces = [c["surface"] for c in store.query(
        "SELECT surface FROM clarifications WHERE status IN ('alias','new_entity')")]
    docs = sorted({d for s in surfaces for d in store.docs_mentioning(s)})
    if docs:
        print("\nre-extract these docs (the glossary now covers their surfaces):")
        for d in docs:
            print(f"  {d}")


if __name__ == "__main__":
    main()
