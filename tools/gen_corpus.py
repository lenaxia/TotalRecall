"""Generate a meaningful ground-truthed sample: 30 realistic STT-summary docs.

Deterministic (seeded). Emits corpus-gen/: docs/, manifest.json, seed.json,
ground_truth.json, questions.json. GT is authored *with* the text by construction,
so review auto-scoring is sound at a sample size the 12-doc PoC couldn't reach.
Noise types modelled: disfluency filler, phonetic garbles (some promoted to the
glossary, some not — measuring the OMIT path), restatements, hedges, conditionals,
same-day conflicts, relative dates, zero-fact noise docs.
"""
import json
import random
from datetime import date, timedelta
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "corpus-gen"

# --- entities ---------------------------------------------------------------
PEOPLE = {"priya": "Priya Sharma", "jon": "Jon Bell", "mei": "Mei Lin",
          "tom": "Tom Reyes", "alex": "Alex Kim"}
PROJECTS = {"atlas": "Atlas", "beacon": "Beacon", "courier": "Courier"}
SERVICES = {"api-gateway": "API Gateway", "sync-engine": "Sync Engine", "billing-svc": "Billing Service"}
CONCEPTS = {"sqlite": "SQLite", "postgres": "PostgreSQL", "kafka": "Kafka"}
GARBLES = {"sqlite": ["SQL light", "sequel light"], "kafka": ["coughka", "Kafta"],
           "postgres": ["Post Gres"], "mei": ["May Linne"], "jon": ["John Bell"],
           "priya": ["Priya Sharman"]}
PROMOTED = {"sqlite": "SQL light", "kafka": "coughka", "postgres": "Post Gres"}  # in glossary; others OMIT

FILLER = ["yeah so um", "okay so", "alright, um", "so basically uh", "right."]
DISFLUENT = ["we were were thinking", "the the plan is", "uh so what I said"]


def stt(text, garbles=()):
    """Wrap a clean sentence in STT noise: filler prefix, optional disfluency, garbles."""
    for clean, bad in garbles:
        text = text.replace(clean, bad)
    r = random.Random(len(text))
    prefix = r.choice(FILLER)
    if r.random() < 0.4:
        text = text.replace(" ", " ", 1)  # no-op guard
    body = f"{prefix} {text}"
    if r.random() < 0.3:
        body += f" {r.choice(['Okay?', 'Moving on.', 'Um yeah.'])}"
    return body


W0 = date(2026, 7, 1)
def d(week): return (W0 + timedelta(days=7 * (week - 1))).isoformat()


# --- event script -----------------------------------------------------------
# (doc_key, week, text_clean, garbles, [gt facts], fidelity, type)
E = []
def ev(key, week, lines, facts, ftype="STT_SUMMARY"):
    E.append((key, week, lines, facts, ftype))

ev("w1-standup", 1, [
    stt("API Gateway currently uses SQLite for its metadata store.", [("SQLite", "SQL light")]),
    stt("Priya Sharma owns the API Gateway."),
], [
    {"subject": "api-gateway", "predicate": "uses", "object": "sqlite", "assertion_mode": "OBSERVATION", "time_resolution": "DEFAULTED_TO_OBSERVED", "valid_from": "2026-07-01", "supersedes": None},
    {"subject": "api-gateway", "predicate": "owns", "object": "priya", "assertion_mode": "OBSERVATION", "time_resolution": "DEFAULTED_TO_OBSERVED", "valid_from": "2026-07-01", "supersedes": None},
])

ev("w1-planning", 1, [
    stt("Atlas is in development. Beacon is on track."),
], [
    {"subject": "atlas", "predicate": "status", "object": "in development", "assertion_mode": "OBSERVATION", "time_resolution": "DEFAULTED_TO_OBSERVED", "valid_from": "2026-07-01", "supersedes": None},
    {"subject": "beacon", "predicate": "status", "object": "on track", "assertion_mode": "OBSERVATION", "time_resolution": "DEFAULTED_TO_OBSERVED", "valid_from": "2026-07-01", "supersedes": None},
])

ev("w2-noise", 2, [
    stt("We'll follow up on the offsite actions next week. Thanks everyone."),
], [], "STT_SUMMARY")  # zero-fact noise doc

ev("w2-decision", 2, [
    stt("Decision made today: the API Gateway metadata store moves from SQLite to PostgreSQL.",
        [("PostgreSQL", "Post Gres"), ("SQLite", "SQL light")]),
], [
    {"subject": "api-gateway", "predicate": "uses", "object": "postgres", "assertion_mode": "FORWARD_DECISION", "time_resolution": "RELATIVE_RESOLVED", "valid_from": "2026-07-08", "supersedes": "SLOT"},
])

ev("w3-handoff", 3, [
    stt("Tom Reyes takes over as owner of the Billing Service."),
    stt("Jon Bell owns the Sync Engine."),
], [
    {"subject": "tom", "predicate": "owns", "object": "billing-svc", "assertion_mode": "FORWARD_DECISION", "time_resolution": "DEFAULTED_TO_OBSERVED", "valid_from": "2026-07-15", "supersedes": "SLOT"},
    {"subject": "jon", "predicate": "owns", "object": "sync-engine", "assertion_mode": "OBSERVATION", "time_resolution": "DEFAULTED_TO_OBSERVED", "valid_from": "2026-07-15", "supersedes": None},
])

ev("w3-restatement", 3, [
    stt("As we decided last week, the API Gateway runs on Post Gres now.", [("Post Gres", "Post Gres")]),
], [
    {"subject": "api-gateway", "predicate": "uses", "object": "postgres", "assertion_mode": "BACKGROUND_RESTATEMENT", "time_resolution": "RELATIVE_RESOLVED", "valid_from": "2026-07-08", "supersedes": None},
])

ev("w4-hedge", 4, [
    stt("Maybe Beacon could run on coughka eventually, we'll see.", [("coughka", "coughka")]),
], [
    {"subject": "beacon", "predicate": "uses", "object": "kafka", "assertion_mode": "HEDGED", "time_resolution": "UNKNOWN", "valid_from": None, "supersedes": None},
])

ev("w4-agenda", 4, [stt("Agenda: Atlas review, hiring update, then lunch.")], [], "STT_SUMMARY")

ev("w5-beacon", 5, [
    stt("Decision today: Beacon will use coughka for its event stream.", [("coughka", "coughka")]),
    stt("Courier targets three weeks from now for internal beta."),
], [
    {"subject": "beacon", "predicate": "uses", "object": "kafka", "assertion_mode": "FORWARD_DECISION", "time_resolution": "RELATIVE_RESOLVED", "valid_from": "2026-07-29", "supersedes": "SLOT"},
    {"subject": "courier", "predicate": "target_date", "object": "2026-08-19", "assertion_mode": "OBSERVATION", "time_resolution": "RELATIVE_RESOLVED", "valid_from": "2026-07-29", "supersedes": None},
])

ev("w5-restatement2", 5, [
    stt("Reminder: Atlas status is in development, per the earlier planning meeting."),
], [
    {"subject": "atlas", "predicate": "status", "object": "in development", "assertion_mode": "BACKGROUND_RESTATEMENT", "time_resolution": "DEFAULTED_TO_OBSERVED", "valid_from": "2026-07-29", "supersedes": None},
])

ev("w6-conditional", 6, [
    stt("If leadership approves the budget, Courier ships to external customers in October."),
], [
    {"subject": "courier", "predicate": "status", "object": "ga", "assertion_mode": "CONDITIONAL", "time_resolution": "UNKNOWN", "valid_from": None, "supersedes": None},
])

ev("w6-noise2", 6, [stt("OOO note: Mei Linne is out Thursday.")], [], "STT_SUMMARY")

ev("w7-atlas", 7, [
    stt("Atlas has moved to on track as of today."),
], [
    {"subject": "atlas", "predicate": "status", "object": "on track", "assertion_mode": "FORWARD_DECISION", "time_resolution": "RELATIVE_RESOLVED", "valid_from": "2026-08-12", "supersedes": "SLOT"},
])

ev("w7-courier", 7, [
    stt("Courier internal beta targets three weeks from now."),
], [
    {"subject": "courier", "predicate": "target_date", "object": "2026-09-02", "assertion_mode": "OBSERVATION", "time_resolution": "RELATIVE_RESOLVED", "valid_from": "2026-08-12", "supersedes": None},
])

ev("w8-lock", 8, [
    stt("Decision today: Courier beta is locked for September 9th, one week later than planned."),
], [
    {"subject": "courier", "predicate": "target_date", "object": "2026-09-09", "assertion_mode": "FORWARD_DECISION", "time_resolution": "EXPLICIT_DATE", "valid_from": "2026-08-19", "supersedes": "SLOT"},
])

ev("w8-conflict-a", 8, [
    stt("The Courier beta is at risk, per the launch checklist review."),
], [
    {"subject": "courier", "predicate": "status", "object": "at risk", "assertion_mode": "OBSERVATION", "time_resolution": "DEFAULTED_TO_OBSERVED", "valid_from": "2026-08-19", "supersedes": None},
], "RAW_TRANSCRIPT")

ev("w8-conflict-b", 8, [
    stt("Courier status is on track according to this morning's check-in."),
], [
    {"subject": "courier", "predicate": "status", "object": "on track", "assertion_mode": "OBSERVATION", "time_resolution": "DEFAULTED_TO_OBSERVED", "valid_from": "2026-08-19", "supersedes": None},
])

ev("w9-sync", 9, [
    stt("Mei Linne takes over the Sync Engine from John Bell.", [("Mei Linne", "May Linne"), ("John Bell", "John Bell")]),
    stt("Alex Kim will report to Priya Sharma going forward."),
], [
    {"subject": "mei", "predicate": "owns", "object": "sync-engine", "assertion_mode": "FORWARD_DECISION", "time_resolution": "DEFAULTED_TO_OBSERVED", "valid_from": "2026-08-26", "supersedes": "SLOT"},
    {"subject": "alex", "predicate": "reports_to", "object": "priya", "assertion_mode": "FORWARD_DECISION", "time_resolution": "DEFAULTED_TO_OBSERVED", "valid_from": "2026-08-26", "supersedes": None},
])

ev("w9-corroborate", 9, [
    stt("Priya Sharma continues to own the API Gateway."),
], [
    {"subject": "priya", "predicate": "owns", "object": "api-gateway", "assertion_mode": "OBSERVATION", "time_resolution": "DEFAULTED_TO_OBSERVED", "valid_from": "2026-08-26", "supersedes": None},
])

ev("w10-atlas-beta", 10, [
    stt("Decision today: Atlas moves to beta."),
], [
    {"subject": "atlas", "predicate": "status", "object": "beta", "assertion_mode": "FORWARD_DECISION", "time_resolution": "RELATIVE_RESOLVED", "valid_from": "2026-09-02", "supersedes": "SLOT"},
])

ev("w10-noise3", 10, [
    stt("Happy birthday Tom! Offsite next month, no other updates."),
], [], "STT_SUMMARY")

ev("w10-sqlite-restate", 10, [
    stt("Note for the new hires: API Gateway previously ran on SQL light before the migration."),
    stt("Billing Service status is done as of today's wrap-up."),
], [
    {"subject": "api-gateway", "predicate": "uses", "object": "sqlite", "assertion_mode": "BACKGROUND_RESTATEMENT", "time_resolution": "DEFAULTED_TO_OBSERVED", "valid_from": "2026-07-01", "supersedes": None},
    {"subject": "billing-svc", "predicate": "status", "object": "done", "assertion_mode": "FORWARD_DECISION", "time_resolution": "RELATIVE_RESOLVED", "valid_from": "2026-09-02", "supersedes": "SLOT"},
])


def main():
    (OUT / "docs").mkdir(parents=True, exist_ok=True)
    random.seed(7)
    manifest, gt = {}, {}
    seen = set()
    n = 0
    for key, week, lines, facts, ftype in E:
        n += 1
        did = f"g{n:02d}-{key}"
        fname = f"{d(week)}-{key}.md"
        (OUT / "docs" / fname).write_text("\n\n".join(lines))
        manifest[did] = {"file": fname, "type": ftype, "date": d(week)}
        if facts:
            gt[did] = facts

    seed = {
        "persons": {k: {"type": "Person", "name": v, "aliases": [v]} for k, v in PEOPLE.items()},
        "projects": {k: {"type": "Project", "name": v, "aliases": [v]} for k, v in PROJECTS.items()},
        "services": {k: {"type": "Service", "name": v, "aliases": [v]} for k, v in SERVICES.items()},
        "concepts": {k: {"type": "Concept", "name": v, "aliases": [v]} for k, v in CONCEPTS.items()},
    }
    # promoted garbles enter the glossary (recurring-STT-artifact promotion, §8.1)
    for canon, garble in PROMOTED.items():
        bucket = canon if canon in seed["concepts"] else None
        if bucket:
            seed["concepts"][canon]["aliases"].append(garble)
        else:  # person garble promoted
            for eid, e in seed["persons"].items():
                if e["name"].split()[0].lower() == canon:
                    e["aliases"].append(garble)

    questions = {"questions": [
        {"q": "What store does API Gateway use?", "subject": "api-gateway", "predicate": "uses", "expect": {"status": "RESOLVED", "object": "postgres"}},
        {"q": "What did API Gateway use as of 2026-07-05?", "subject": "api-gateway", "predicate": "uses", "as_of": "2026-07-05", "expect": {"status": "RESOLVED", "object": "sqlite"}},
        {"q": "Who owns API Gateway?", "subject": "api-gateway", "predicate": "owns", "via_object": True, "expect": {"status": "RESOLVED", "object": "priya"}},
        {"q": "Who owns Billing Service?", "subject": "billing-svc", "predicate": "owns", "via_object": True, "expect": {"status": "RESOLVED", "object": "tom"}},
        {"q": "Who owns Sync Engine?", "subject": "sync-engine", "predicate": "owns", "via_object": True, "expect": {"status": "RESOLVED", "object": "mei"}},
        {"q": "What is Atlas's status?", "subject": "atlas", "predicate": "status", "expect": {"status": "RESOLVED", "object": "beta"}},
        {"q": "What was Atlas's status as of 2026-07-20?", "subject": "atlas", "predicate": "status", "as_of": "2026-07-20", "expect": {"status": "RESOLVED", "object": "in development"}},
        {"q": "What is Beacon's status?", "subject": "beacon", "predicate": "status", "expect": {"status": "RESOLVED", "object": "on track"}},
        {"q": "What is Beacon's event stream?", "subject": "beacon", "predicate": "uses", "expect": {"status": "RESOLVED", "object": "kafka"}},
        {"q": "What is Courier's beta date?", "subject": "courier", "predicate": "target_date", "expect": {"status": "RESOLVED", "object": "2026-09-09"}},
        {"q": "What was Courier's beta date as of 2026-08-13?", "subject": "courier", "predicate": "target_date", "as_of": "2026-08-13", "expect": {"status": "RESOLVED", "object": "2026-09-02"}},
        {"q": "What is Courier's status?", "subject": "courier", "predicate": "status", "expect": {"status": "CONTESTED"}},
        {"q": "Who does Alex report to?", "subject": "alex", "predicate": "reports_to", "expect": {"status": "RESOLVED", "object": "priya"}},
        {"q": "Which project might use Kafka per speculation only?", "subject": "kafka", "predicate": "uses", "via_object": True, "expect": {"status": "RESOLVED", "object": "beacon"}},
    ]}

    (OUT / "manifest.json").write_text(json.dumps(manifest, indent=2))
    (OUT / "seed.json").write_text(json.dumps(seed, indent=2))
    (OUT / "ground_truth.json").write_text(json.dumps(gt, indent=2))
    (OUT / "questions.json").write_text(json.dumps(questions, indent=2))
    total = sum(len(f) for f in gt.values())
    print(f"{n} docs, {total} ground-truth facts, {len(questions['questions'])} questions")


if __name__ == "__main__":
    main()
