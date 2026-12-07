"""Convert QMSum/AMI meeting slices into a PoC corpus (real STT-style mess).

Usage: python3 tools/make_real_corpus.py /tmp/opencode/qmsum_train.jsonl
Produces corpus-real/: docs/ (turn-window chunks), manifest.json, seed.json.
NOTE: dates are synthetic-sequential (QMSum carries none) — text realism is
the point, not calendar realism. Entities bootstrapped from speaker labels +
a small product glossary, the way a real cold-start would.
"""
import json
import sys
from datetime import date, timedelta
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "corpus-real"

CONCEPTS = {  # entities we seed; everything else the OMIT rule drops (realistic bootstrap)
    "remote-control": ["remote control", "remote-control", "the remote"],
    "prototype": ["prototype"],
    "ipod": ["iPod", "i-pod"],
    "speech-recognition": ["speech recognition", "speech reco"],
    "usability-testing": ["usability test", "usability study"],
}


def chunk_meeting(turns, target_turns=15):
    """Group consecutive turns into ~document-sized windows."""
    docs, cur, words = [], [], 0
    for t in turns:
        cur.append(f'{t["speaker"]}: {t["content"]}')
        words += len(t["content"].split())
        if len(cur) >= target_turns and words > 350:
            docs.append("\n\n".join(cur))
            cur, words = [], 0
    if cur:
        docs.append("\n\n".join(cur))
    return docs


def main(path):
    meetings = [json.loads(l) for l in open(path)]
    # 1 medium, 1 long, from different product families for variety
    picks = sorted(meetings, key=lambda m: len(m["meeting_transcripts"]))
    mid = picks[len(picks) // 3]
    big = picks[len(picks) // 2]
    (OUT / "docs").mkdir(parents=True, exist_ok=True)

    manifest, seed = {}, {"persons": {}, "projects": {}, "services": {}, "concepts": {}}
    d0 = date(2026, 6, 1)
    doc_n = 0
    for mi, m in enumerate([mid, big]):
        speakers = sorted({t["speaker"] for t in m["meeting_transcripts"]})
        for s in speakers:
            eid = s.lower().replace(" ", "-")
            seed["persons"][eid] = {"type": "Person", "name": s, "aliases": [s]}
        for cid, aliases in CONCEPTS.items():
            seed["concepts"].setdefault(cid, {"type": "Concept", "name": cid, "aliases": aliases})
        chunks = chunk_meeting(m["meeting_transcripts"])[:5]
        mdate = d0 + timedelta(days=mi * 10)
        for ci, text in enumerate(chunks):
            doc_n += 1
            did = f"m{mi + 1}-{ci + 1:02d}"
            fname = f"{mdate.isoformat()}-meeting-{mi + 1}-{ci + 1:02d}.md"
            (OUT / "docs" / fname).write_text(text)
            manifest[did] = {"file": fname, "type": "RAW_TRANSCRIPT", "date": mdate.isoformat()}
            mdate += timedelta(days=1)

    (OUT / "manifest.json").write_text(json.dumps(manifest, indent=2))
    (OUT / "seed.json").write_text(json.dumps(seed, indent=2))
    print(f"{doc_n} docs from 2 meetings; speakers seeded: "
          f"{sum(len(v) for v in seed['persons'].values())}")


if __name__ == "__main__":
    main(sys.argv[1])
