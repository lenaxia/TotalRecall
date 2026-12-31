#!/usr/bin/env python3
"""Builds the D47 escalation world (deterministic): `corpus.json` for the fake source adapter, `answers.json` for the fake model,
`pull_sources.template.json`, `seed.json` and `policies.overlay.json`. Run it after editing this file; never edit the outputs.

The world replays, in synthetic form, the shape of an automated ticket the owner must act on before it escalates: an access-review
system opens a ticket naming the owner (Nell Ashby) as its approving owner, to confirm within 7 days before it passes to the
skip-level manager; a review bot sends the owner two direct messages (at creation, then a reminder); the ticket is handed over
on day 8, an escalation mail reports it, and the owner's manager (Dana Pike) writes to the owner the same day. On day 9 the owner
confirms the review and the ticket's status becomes Resolved, set by the owner (D51). Every message but the manager's is
automated. Daily runs on day 1, 4, 5, 8 and 9 (2030-04-01, -04, -05, -08, -09), 16:30 Pacific. Everything is invented.
"""
from __future__ import annotations

import hashlib
import json
import unicodedata
from pathlib import Path

HERE = Path(__file__).resolve().parent
OWNER = ("Nell Ashby", "Ashby, Nell", "nashby", "nell.ashby@example.com")
MANAGER = "Pike, Dana <dana.pike@example.com>"
TICKET = "QT-40417"
CREATED = "2030-04-01T17:00:00Z"
DESC = (f"{OWNER[0]}: access review {TICKET} names you as its approving owner. "
        "Please confirm the review within 7 days; reviews left unanswered after that are passed to the skip-level manager.")
REFERRED = f"The review window has closed without a reply. {TICKET} has been handed over to the skip-level manager."
DM1 = f"Owner action needed on access review {TICKET}: please confirm it from the review page."
DM2 = f"Reminder: {TICKET} still needs your acknowledgement."
ESCALATION = f"Overdue review: {TICKET}, assigned to {OWNER[0]}, has been escalated to the skip-level manager."
MGR = f"Nell, {TICKET} was reassigned to me this morning. Can you confirm it today?"
RESOLVED_AT = "2030-04-09T16:45:00Z"


def ticket(rev: int, last: str, entries: list, **extra) -> dict:
    return {"day": last[:10], "id": f"{TICKET}@r{rev}", "key": TICKET, "last": last, "rev": rev, "src": "tickets",
            "meta": {"kind": "ticket", "external_key": TICKET, "subject": f"{TICKET} access review: action required",
                     "from": "Access Review System", "assignee": "access-review-queue", "received_at": last,
                     "created_at": CREATED, "automated": True, "description": DESC, "entries": entries, **extra}}


def dm(key: str, at: str, text: str) -> dict:
    return {"day": at[:10], "id": f"{key}@r1", "key": key, "last": at, "rev": 1, "src": "chat", "channel": "dm-review-bot",
            "list_drop_automated": True,
            "meta": {"kind": "slack", "external_key": key, "subject": "review-bot direct message", "from": "review-bot",
                     "channel": "dm-review-bot", "received_at": at, "automated": True, "addressed_to_owner": True,
                     "to": [f"{OWNER[1]} <{OWNER[3]}>"],
                     "messages": [{"sender": "review-bot", "at": at, "text": text, "label": "bot"}]}}


ITEMS = [
    ticket(1, CREATED, []),
    dm("bot/dm-1", "2030-04-01T17:05:00Z", DM1),
    dm("bot/dm-2", "2030-04-04T09:28:00Z", DM2),
    ticket(2, "2030-04-08T09:25:00Z", [{"author": "Access Review System", "at": "2030-04-08T09:25:00Z",
                                        "type": "correspondence", "text": REFERRED}]),
    # D51, day 9: the owner confirms the review in the system, which sets the ticket's status (no comment)
    ticket(3, RESOLVED_AT, [{"author": "Access Review System", "at": "2030-04-08T09:25:00Z",
                             "type": "correspondence", "text": REFERRED}],
           status="Resolved", resolved_by=OWNER[1], resolved_at=RESOLVED_AT),
    {"day": "2030-04-08", "id": "m-401@r1", "key": "m-401", "last": "2030-04-08T10:00:00Z", "rev": 1, "src": "mail",
     "meta": {"kind": "email", "external_key": "m-401", "subject": f"Overdue review {TICKET}", "from": "Escalations <escalations@example.org>",
              "received_at": "2030-04-08T10:00:00Z", "automated": True, "to": [f"{OWNER[1]} <{OWNER[3]}>"],
              "messages": [{"sender": "Escalations <escalations@example.org>", "at": "2030-04-08T10:00:00Z", "text": ESCALATION}]}},
    {"day": "2030-04-08", "id": "mgr/dm@r1", "key": "mgr/dm", "last": "2030-04-08T14:30:00Z", "rev": 1, "src": "chat", "channel": "dm-pike",
     "meta": {"kind": "slack", "external_key": "mgr/dm", "subject": "direct message", "from": MANAGER, "channel": "dm-pike",
              "received_at": "2030-04-08T14:30:00Z", "messages": [{"sender": MANAGER, "at": "2030-04-08T14:30:00Z", "text": MGR}]}},
]


def norm(s: str) -> str:
    s = unicodedata.normalize("NFC", s).replace("\ufeff", "").replace("\r\n", "\n").replace("\r", "\n")
    return " ".join(s.split()).casefold()


def pass1(cat: str, purpose: str) -> dict:
    return {"category": cat, "category_type": "ticket" if "ticket" in cat else "chat", "expected_item_kinds": [{"kind": "actions", "max": 5, "min": 0}],
            "key_terms": [], "purpose": purpose, "reading_notes": "", "suggested_chunking": [],
            "topics": [{"chunks": "@@ALL_CHUNKS@@", "name": "access review"}]}


def rec(kind: str, text: str, quote: str, owner: str | None, due_raw: str | None = None) -> dict:
    return {"kind": kind, "text": text, "owner": owner, "subject": None, "due": None, "due_raw": due_raw,
            "date_direction": "future" if due_raw else None, "status": "open" if kind == "action" else "done", "quote": quote}


ACK = rec("action", f"{OWNER[0]} confirms access review {TICKET}.", "Please confirm the review within 7 days",
          OWNER[0], "within 7 days")
ENTRIES = [
    # the model gives no due day on purpose: the deadline-with-a-consequence rule supplies it (D47)
    ("t1", "names you as its approving owner", [REFERRED[:40]], pass1("ticket access review", "An access review."),
     [ACK]),
    ("t2", "The review window has closed", [], pass1("ticket access review", "An access review, handed over."),
     [ACK, rec("event", f"{TICKET} was handed over to the skip-level manager.", f"{TICKET} has been handed over to the skip-level manager.", None)]),
    ("d1", "Owner action needed on access review", [], pass1("bot direct message", "A review reminder."),
     [rec("action", f"{OWNER[0]} confirms {TICKET}.", "please confirm it from the review page.", OWNER[0])]),
    ("d2", "still needs your acknowledgement", [], pass1("bot direct message", "A review reminder."),
     [rec("action", f"{OWNER[0]} acknowledges {TICKET}.", DM2, OWNER[0])]),
    ("e1", "Overdue review", [], pass1("escalation mail", "An escalation notice."),
     [rec("event", f"{TICKET} was escalated to the skip-level manager.", ESCALATION, None)]),
    ("m1", "was reassigned to me this morning", [], pass1("direct message", "The manager asks to confirm."),
     [rec("action", f"{OWNER[0]} confirms {TICKET} today.", "Can you confirm it today?", OWNER[0])]),
]


def main() -> None:
    def dump(name: str, obj) -> None:
        (HERE / name).write_text(json.dumps(obj, indent=1, sort_keys=True, ensure_ascii=False) + "\n", encoding="utf-8")

    dump("corpus.json", {"items": ITEMS})
    entries = {}
    for eid, anchor, forbid, p1, recs in ENTRIES:
        entries["sha256:" + hashlib.sha256(norm(anchor).encode()).hexdigest()] = {
            "id": eid, "anchor": anchor, "forbid": forbid, "doc": {"key": eid, "rev": 1, "source": "e2e"}, "pass1": p1,
            "pass2": {"entities": [], "facts": [], "new_terms": [], "records": recs, "unresolved_mentions": []}}
    dump("answers.json", {"version": 1, "lookup": "see ../fixtures/model/fake_model.py", "entries": entries})
    adapter = {"type": "command", "argv": ["python3", "@@FIXTURES@@/adapter/fake_adapter.py"],
               "hello_timeout_seconds": 10, "list_timeout_seconds": 60, "fetch_timeout_seconds": 30}
    dump("pull_sources.template.json", {
        "e2e_fake": {"corpus": "@@WORLD@@/corpus.json", "variant": "automation_judge"},
        "owner_names": [OWNER[0]], "owner_login": OWNER[2], "owner_addresses": [OWNER[3]],
        "sources": [{"name": "tickets", "kind": "ticket", "adapter": adapter},
                    {"name": "mail", "kind": "email", "adapter": adapter},
                    {"name": "chat", "kind": "slack", "label": "chat thread", "window": "time", "adapter": adapter}]})
    dump("seed.json", {"people": {
        "person:nell-ashby": {"type": "Person", "name": OWNER[0], "aliases": ["Nell", OWNER[1], OWNER[2]]},
        "person:dana-pike": {"type": "Person", "name": "Dana Pike", "aliases": ["Dana", "Pike, Dana"]}}})
    dump("policies.overlay.json", {"poc": {"owner": "person:nell-ashby", "owner_roles": [], "passes": {"relations": 0, "review": 0},
                                           "asks": {"escalation_lead_days": 3}}})


if __name__ == "__main__":
    main()
