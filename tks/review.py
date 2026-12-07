"""Review harness: the measurement that decides go / tune / pivot.

  python -m tks.review auto    — score extractions against corpus/ground_truth.json
                                 -> corrections per 100 facts (the number that matters)
  python -m tks.review checklist — emit a markdown checklist for human marking
                                 (the mode you run on your REAL 50 docs)
"""
from __future__ import annotations

import json
import os
import sys
from pathlib import Path

from .paths import CORPUS, OUT
from .seed import seed
from .store import Store


def _key(f: dict, resolve) -> tuple:
    subj = resolve(f["subject"]) or f["subject"]
    obj = resolve(f["object"]) if f.get("object_kind") == "entity" else f["object"]
    return (subj, f["predicate"], (obj or "").strip().lower(), f["assertion_mode"],
            "SLOT" if f.get("supersedes") else None)


def auto():
    store = seed(Store(str(OUT / os.environ.get("TKS_DB", "tks.db"))))
    gt = json.loads((CORPUS / "ground_truth.json").read_text())
    ext = json.loads((OUT / CORPUS.name / "extractions.json").read_text())

    # GT uses entity ids already; normalize extracted via store aliases
    extracted = [{**e, "_key": _key(e, store.resolve_entity)} for e in ext]
    optional = {(doc, _key(g, store.resolve_entity)) for doc, fs in gt.items() for g in fs
                if g.get("optional")}
    gt_keys = {(doc, _key(g, store.resolve_entity)): g for doc, fs in gt.items() for g in fs
               if not g.get("optional")}

    matched, corrections, missed = 0, [], []
    used = set()
    for e in extracted:
        k = (e["doc"], e["_key"])
        if k in gt_keys and k not in used:
            matched += 1
            used.add(k)
        elif k in optional and k not in used:
            used.add(k)
        else:
            corrections.append(e)

    for k in gt_keys:
        if k not in used:
            missed.append(k)

    n = len(extracted)
    per100 = (len(corrections) / n * 100) if n else float("inf")
    print(f"extracted: {n}   matched: {matched}   corrections: {len(corrections)}   "
          f"missed(GT): {len(missed)}")
    print(f"CORRECTIONS PER 100 FACTS: {per100:.1f}")
    verdict = ("< 5  -> GO: proceed to v1" if per100 < 5 else
               "5-15 -> TUNE: fix prompt/glossary/digest, re-measure" if per100 < 15 else
               "> 15 -> PIVOT: input-quality problem; fix upstream capture")
    print(f"threshold verdict: {verdict}\n")

    if corrections:
        print("== corrections (unmatched extractions) ==")
        for c in corrections:
            print(f"  {c['doc']}: {c['subject']} {c['predicate']} {c['object']} "
                  f"[{c['assertion_mode']}{' supersedes' if c.get('supersedes') else ''}]")
    if missed:
        print("== missed (in ground truth, never extracted) ==")
        for doc, k in missed:
            print(f"  {doc}: {k[0]} {k[1]} {k[2]} [{k[3]}]")
    return per100


def checklist():
    ext = json.loads((OUT / CORPUS.name / "extractions.json").read_text())
    lines = ["# Extraction review checklist", "",
             "Mark each: [x] correct / [ ] wrong / [~] wrong-dimension (note which)", ""]
    for e in ext:
        lines.append(f"- [ ] `{e['doc']}` **{e['subject']} {e['predicate']} {e['object']}** "
                     f"({e['assertion_mode']}, {e['time_resolution']}, vf={e['valid_from']}"
                     f"{', SUPERSEDES' if e.get('supersedes') else ''})")
        lines.append(f"      quote: \"{(e.get('source_spans') or [''])[0][:90]}\"")
    p = OUT / CORPUS.name / "review_checklist.md"
    p.write_text("\n".join(lines))
    print(f"wrote {p}")


def harvest():
    """Vocabulary bootstrap feed: surfaces the extractor could not resolve, ranked."""
    store = seed(Store(str(OUT / os.environ.get("TKS_DB", "tks.db"))))
    rows = store.harvest_unresolved()
    if not rows:
        print("no unresolved mentions recorded")
        return
    print(f"{len(rows)} distinct unresolved surfaces:\n")
    for r in rows:
        docs = (r["docs"] or "")[:60]
        print(f"  {r['n']:3d}x  {r['surface']!r:40s} docs: {docs}")
    print("\n-> glossary candidates: promote recurring surfaces to entity aliases")


if __name__ == "__main__":
    {"auto": auto, "checklist": checklist, "harvest": harvest}[
        sys.argv[1] if len(sys.argv) > 1 else "auto"]()
