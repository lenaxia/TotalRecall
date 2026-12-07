"""Query: fold slots and print answer shapes (RESOLVED | CONTESTED | ONLY_EVIDENCE).

  python -m tks.ask --all                     # run the seed golden set
  python -m tks.ask --subject ingest-service --predicate owns [--as-of 2026-09-30]
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path

from .fold import (CONTESTED, ONLY_EVIDENCE, RESOLVED, Fact, resolve_slot,
                   resolve_set_slot)
from .seed import ROOT, seed
from .store import Store

from .paths import DB, CORPUS


def to_fact(row: dict) -> Fact:
    return Fact(fact_id=row["fact_id"], subject=row["subject"], predicate=row["predicate"],
                qualifiers=tuple(json.loads(row["qualifiers_json"])), object=row["object"],
                valid_from=row["valid_from"] or "", assertion_mode=row["assertion_mode"],
                source_fidelity=row["source_fidelity"], supersedes=row["supersedes"],
                slot_key=row.get("slot_key", ""), dismissed=bool(row.get("dismissed")))


def resolve_slot_as_of(facts, as_of, close_edges=None):
    from .fold import resolve_slot_as_of as _ras
    return _ras(facts, as_of, close_edges=close_edges)


def answer_set(store: Store, entity_id: str, predicate: str, as_of: str | None = None):
    """Multi-cardinality: live set = adds - effective retractions."""
    rows = store.load_facts_by_object(predicate, entity_id)
    facts = [to_fact(r) for r in rows]
    if as_of:
        facts = [f for f in facts if f.valid_from and f.valid_from <= as_of]
    if not facts:
        return {"slot": f"?|{predicate}|object={entity_id}", "status": "NO_EVIDENCE"}
    res = resolve_set_slot(facts)
    src = {r["fact_id"]: r["source_doc"] for r in rows}
    return {"slot": f"?|{predicate}|object={entity_id}", "status": "SET",
            "members": [{"who": f.subject, "since": f.valid_from, "source": src[f.fact_id]}
                        for f in reversed(res.shadowed + ([res.winner] if res.winner else []))],
            "removed": [{"who": f.subject, "removed_at": f.valid_from} for f in res.evidence
                        if f.assertion_mode == "RETRACTION"],
            "corroborated_only": [{"who": f.subject, "mode": f.assertion_mode}
                                  for f in res.evidence if f.assertion_mode != "RETRACTION"]}


def answer(store: Store, subject: str, predicate: str, as_of: str | None = None):
    rows = store.load_slot_facts(subject, predicate)
    facts = [to_fact(r) for r in rows]
    if not facts:
        return {"status": "NO_EVIDENCE", "slot": f"{subject}|{predicate}"}
    ce = store.close_edges()
    res = (resolve_slot_as_of(facts, as_of, close_edges=ce) if as_of
           else resolve_slot(facts, close_edges=ce))
    out = {"slot": f"{subject}|{predicate}", "status": res.status}
    if res.status == RESOLVED:
        w = res.winner
        out["answer"] = w.object
        out["as_of"] = w.valid_from
        out["why"] = {"mode": w.assertion_mode, "fidelity": w.source_fidelity,
                      "edge": bool(w.supersedes), "source": rows[rows.index(next(
                          r for r in rows if r["fact_id"] == w.fact_id))]["source_doc"] if w.fact_id else None,
                      "shadowed": [{"object": s.object, "until": s.valid_from,
                                    "source": next(r["source_doc"] for r in rows if r["fact_id"] == s.fact_id)}
                                   for s in res.shadowed]}
        if res.conflicts:
            out["warning"] = {"soft_contested": True,
                              "reason": "ineligible evidence conflicts with the current winner",
                              "conflicting_evidence": [
                                  {"object": c.object, "mode": c.assertion_mode,
                                   "valid_from": c.valid_from,
                                   "source": next((r["source_doc"] for r in rows
                                                   if r["fact_id"] == c.fact_id), None)}
                                  for c in res.conflicts]}
        soft = store.soft_links_for(w.fact_id)
        if soft:
            out["loose_match"] = [{"surface": s["surface"], "confidence": s["confidence"]}
                                  for s in soft]
        out["corroboration"] = len({f.object for f in facts if f.object == w.object})
        out["single_source"] = len({next(r["source_doc"] for r in rows if r["fact_id"] == f.fact_id)
                                    for f in facts if f.object == w.object}) < 2
    elif res.status == CONTESTED:
        out["sides"] = [{"object": s.object, "valid_from": s.valid_from,
                         "source": next(r["source_doc"] for r in rows if r["fact_id"] == s.fact_id),
                         "fidelity": s.source_fidelity, "mode": s.assertion_mode} for s in res.sides]
    else:
        out["evidence"] = [{"object": e.object, "mode": e.assertion_mode} for e in res.evidence]
    return out


def answer_via_object(store: Store, entity_id: str, predicate: str, as_of: str | None = None):
    """'Who owns X?' — slot(s) where X is the OBJECT.
    Multi predicates -> set semantics. Decomposition structure beats single winners."""
    from .ontology import PREDICATES
    if PREDICATES[predicate].cardinality == "multi":
        return answer_set(store, entity_id, predicate, as_of)
    rows = store.load_facts_by_object(predicate, entity_id)
    if not rows:
        return {"slot": f"?|{predicate}|object={entity_id}", "status": "NO_EVIDENCE"}
    slots: dict[str, list] = {}
    for r in rows:
        slots.setdefault(r["slot_key"], []).append(r)
    resolutions = [(sk, resolve_slot_as_of([to_fact(r) for r in rs], as_of) if as_of
                    else resolve_slot([to_fact(r) for r in rs]))
                   for sk, rs in slots.items()]
    # decomposition structure wins when close-edges target any of this object's slots
    targets = {t for t, vf in store.close_edges() if not as_of or vf <= as_of}
    if any(sk in targets for sk in slots):
        qual = [(sk, r) for sk, r in resolutions if r.status == RESOLVED
                and json.loads([x for x in rows if x["slot_key"] == sk][0]["qualifiers_json"])]
        members = [{"who": r.winner.subject,
                    "qualifiers": dict(q.split("=", 1) for q in
                                       json.loads([x for x in rows if x["slot_key"] == sk][0]["qualifiers_json"])),
                    "as_of": r.winner.valid_from,
                    "source": next(x["source_doc"] for x in rows if x["fact_id"] == r.winner.fact_id)}
                   for sk, r in sorted(qual, key=lambda t: t[1].winner.recency)]
        return {"slot": f"?|{predicate}|object={entity_id}", "status": "DECOMPOSED",
                "members": members,
                "decomposed_into": sorted(targets & set(slots))}

    resolved = [(sk, r) for sk, r in resolutions if r.status == RESOLVED]
    if resolved:
        sk, r = max(resolved, key=lambda t: t[1].winner.recency)
        # object-directed: the ANSWER is the winning fact's SUBJECT (who owns X)
        w = r.winner
        src = next(row["source_doc"] for row in rows if row["fact_id"] == w.fact_id)
        out = {"slot": sk, "status": RESOLVED, "answer": w.subject, "as_of": w.valid_from,
               "why": {"mode": w.assertion_mode, "fidelity": w.source_fidelity,
                       "edge": bool(w.supersedes), "source": src,
                       "shadowed": [{"object": s.subject, "until": s.valid_from}
                                    for s in r.shadowed]}}
        if r.conflicts:
            out["warning"] = {"soft_contested": True,
                              "conflicting_evidence": [{"object": c.object, "mode": c.assertion_mode}
                                                       for c in r.conflicts]}
        soft = store.soft_links_for(w.fact_id)
        if soft:
            out["loose_match"] = [{"surface": s["surface"], "confidence": s["confidence"]} for s in soft]
        return out
    decomposed = [(sk, r) for sk, r in resolutions if r.status == "DECOMPOSED"]
    if decomposed and not resolved:
        pointer_slots = sorted({t for _, r in decomposed for t in r.decomposed_into})
        return {"slot": f"?|{predicate}|object={entity_id}", "status": "DECOMPOSED",
                "decomposed_into": pointer_slots,
                "members": decomposition_members(store, predicate, entity_id, pointer_slots)}
    contested = [r for _, r in resolutions if r.status == CONTESTED]
    if contested:
        return {"slot": f"?|{predicate}|object={entity_id}", "status": CONTESTED,
                "sides": [{"object": s.object, "valid_from": s.valid_from,
                           "source": next(r["source_doc"] for r in rows if r["fact_id"] == s.fact_id)}
                          for c in contested for s in c.sides]}
    return {"slot": f"?|{predicate}|object={entity_id}", "status": ONLY_EVIDENCE,
            "evidence": [{"object": e.object, "mode": e.assertion_mode}
                         for _, r in resolutions for e in r.evidence]}


def decomposition_members(store: Store, predicate: str, entity_id: str, pointer_slots):
    """Fold the qualified slots a decomposition points to; return live members."""
    out = []
    for ps in pointer_slots:
        subj = ps.split("|")[0]
        for row in store.load_slot_facts(subj, predicate):
            if row["object_entity_id"] == entity_id and not row.get("dismissed"):
                out.append({"who": subj, "qualifiers": row["qualifiers_json"],
                            "since": row["valid_from"], "source": row["source_doc"]})
    return out


def _resolved_payload(rows: list[dict], res, store: Store | None = None) -> dict:
    w = res.winner
    src = next(r["source_doc"] for r in rows if r["fact_id"] == w.fact_id)
    out = {"status": RESOLVED, "answer": w.object, "as_of": w.valid_from,
           "why": {"mode": w.assertion_mode, "fidelity": w.source_fidelity,
                   "edge": bool(w.supersedes), "source": src,
                   "shadowed": [{"object": s.object, "until": s.valid_from}
                                for s in res.shadowed]}}
    if res.conflicts:
        out["warning"] = {"soft_contested": True,
                          "reason": "ineligible evidence conflicts with the current winner",
                          "conflicting_evidence": [{"object": c.object, "mode": c.assertion_mode,
                                                    "valid_from": c.valid_from} for c in res.conflicts]}
    if store is not None:
        soft = store.soft_links_for(w.fact_id)
        if soft:
            out["loose_match"] = [{"surface": s["surface"], "confidence": s["confidence"]} for s in soft]
    return out


def run_all(store: Store) -> tuple[int, int]:
    qs = json.loads((CORPUS / "questions.json").read_text())["questions"]
    passed = 0
    for q in qs:
        if q.get("set"):
            got = answer_set(store, q["subject"], q["predicate"], q.get("as_of"))
            exp = q["expect"]
            got_members = {m["who"] for m in got.get("members", [])}
            ok = exp["status"] == "SET" and got_members == set(exp["members"])
            print(f"[{'PASS' if ok else 'FAIL'}] {q['q']:55s} -> {sorted(got_members)} "
                  f"(expected {sorted(exp['members'])})")
            passed += ok
            continue
        if q.get("via_object"):
            got = answer_via_object(store, q["subject"], q["predicate"], q.get("as_of"))
        else:
            got = answer(store, q["subject"], q["predicate"], q.get("as_of"))
        exp = q["expect"]
        ok = got["status"] == exp["status"] and \
            (exp.get("object") is None or got.get("answer") == exp["object"])
        passed += ok
        mark = "PASS" if ok else "FAIL"
        detail = (f"-> {got.get('answer')} (expected {exp.get('object')})"
                  if got["status"] == "RESOLVED" else f"-> {got['status']}")
        print(f"[{mark}] {q['q']:55s} {detail}")
        if not ok and got["status"] == "CONTESTED":
            for s in got.get("sides", []):
                print(f"        side: {s['object']} @ {s['valid_from']} ({s['source']})")
    print(f"\n{passed}/{len(qs)} golden questions pass")
    return passed, len(qs)


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--all", action="store_true")
    ap.add_argument("--subject")
    ap.add_argument("--predicate")
    ap.add_argument("--as-of")
    ap.add_argument("--object", dest="via_object")
    a = ap.parse_args()
    store = seed(Store(str(DB)))
    if a.all:
        run_all(store)
    elif a.subject and a.predicate:
        got = (answer_via_object(store, a.via_object, a.predicate, a.as_of)
               if a.via_object else answer(store, a.subject, a.predicate, a.as_of))
        print(json.dumps(got, indent=2))
    else:
        ap.print_help()
