"""Extraction: prompt builder + schema/ontology validation + ingestion.

Modes of operation:
  prompts  — render one prompt per corpus doc to out/prompts/ (LLM-agnostic;
             used with any chat interface, incl. the workspace relay)
  apply    — parse raw LLM responses from out/responses/, validate against the
             ontology, ingest valid facts, report per-doc validation errors
  run      — one-shot against an OpenAI-compatible endpoint (env: TKS_MODEL,
             OPENAI_API_KEY, OPENAI_BASE_URL)

Extraction happens ONCE at ingest; nothing downstream calls an LLM (§2).
"""
from __future__ import annotations

import argparse
import json
import os
import re
import sys
import urllib.request
from pathlib import Path

from .paths import CORPUS, DB, OUT
from .ontology import (ASSERTION_MODES, validate_qualifiers, OBJECT_KIND_ENTITY, PREDICATES, STATUS_VALUES,
                       TIME_RESOLUTIONS, ValidationError, validate_object, validate_subject)
from .store import Store, fact_ids

EXTRACTOR_VER = "poc-1"

# ---------------------------------------------------------------------------
# Prompt
# ---------------------------------------------------------------------------

def build_prompt(doc_text: str, meta: dict, store: Store) -> str:
    preds = []
    for p in PREDICATES.values():
        sig = f"{p.id}({', '.join(p.subject_types)} -> {', '.join(p.object_types) or p.object_kind.upper()})"
        preds.append(f"  - {sig}  aliases: {', '.join(p.aliases)}")
    ents = store.query("SELECT entity_id, type_id, name FROM entities ORDER BY type_id, entity_id")
    ent_lines = "\n".join(f"  - {e['entity_id']} ({e['type_id']}) — {e['name']}" for e in ents)

    noise = store.ignore_surfaces_list()
    noise_section = ("## User-declared noise — these surfaces are NOT entities; never resolve them\n"
                     + "\n".join(f"- {s}" for s in noise) + "\n\n") if noise else ""
    digest_file = CORPUS / "digest.json"
    digest_section = ""
    if digest_file.exists():
        rules = json.loads(digest_file.read_text()).get("rules", [])
        if rules:
            digest_section = ("## Corrections digest — known past failures; do NOT repeat them\n"
                              + "\n".join(f"- {r}" for r in rules) + "\n\n")

    return f"""You are a knowledge extractor. Extract durable facts from the document below.

## Predicates (only these; subject/object must match the types shown)
{chr(10).join(preds)}

## Known entities (subjects and entity-objects MUST resolve to one of these, by id or alias)
{ent_lines}

## Assertion modes — classify each fact; this gates whether it can ever be current truth
- FORWARD_DECISION: announces a change or a new decision ("we will now...", "X takes over...", "decided today...", "locked: ...")
- OBSERVATION: states current state without announcing change ("X is...", "Y owns...")
- BACKGROUND_RESTATEMENT: restates an OLD decision as context ("as we decided last quarter...", "per the earlier decision...")
- HEDGED: speculative ("maybe", "might", "should probably")
- CONDITIONAL: gated on something ("if approved...", "unless...")

## Time rules (observed_at for this document: {meta['date']})
- valid_from = when the fact became established/true — almost always observed_at.
- Relative phrases that resolve a VALUE ("two weeks from now" as a target date): put the resolved date in "object"; valid_from = observed_at; time_resolution RELATIVE_RESOLVED.
- Relative phrases that date the establishment itself ("decided today", "since last quarter"): valid_from = resolved establishment date; RELATIVE_RESOLVED.
- Explicit establishment date in text -> EXPLICIT_DATE, valid_from = that date.
- No time cue -> DEFAULTED_TO_OBSERVED, valid_from = observed_at.
- Cannot resolve ("sometime next year") -> UNKNOWN, valid_from = null. UNKNOWN facts never win; prefer omitting them unless clearly load-bearing.

## Multi-cardinality (member_of) — teams are SETS
- Joins/being on a team: normal fact, no supersedes.
- Someone LEAVES / is removed from the team: emit the member_of fact with "retracts": true (this removes them). A hedged or conditional removal ("might also move off") still gets retracts:true — it will be gated.
- Do NOT use retracts for single-cardinality predicates (owner changes use supersedes).

## Supersession
Set "supersedes": "SLOT" ONLY when the text explicitly announces that this fact REPLACES the prior value of the same slot (change language: "now", "moving from X to Y", "takes over", "locked", "decided today"). A restatement or a plain state-of-the-world statement is NOT a supersession, no matter how recent.

{noise_section}{digest_section}## Hard rules
- "quote" MUST be a verbatim substring of the document.
- Never invent subjects/objects. If a surface form doesn't resolve to a known entity, OMIT the fact AND list the surface in "unresolved_mentions" (doc-level array).
- Entity matching: subject_via/object_via are "glossary" when the exact name/alias appears in the entity list. If you matched approximately (phonetic/partial similarity, e.g. "Sink Enjin" for Sync Engine), you MUST set matched_via "fuzzy", include match_confidence (0-1) and the original surface in fuzzy_surface. Confidence below 0.6: OMIT the fact entirely. NEVER silently bind an approximate match as if it were exact.
- status object must be one of: {sorted(STATUS_VALUES)}
- target_date object must be YYYY-MM-DD.
- Output STRICT JSON only (no markdown, no commentary):
{{"facts": [{{"subject": "...", "predicate": "...", "qualifiers": {{}}, "object": "...", "object_kind": "entity|value", "valid_from": "YYYY-MM-DD or null", "time_resolution": "...", "assertion_mode": "...", "supersedes": "SLOT" or null, "retracts": true or absent, "subject_via": "glossary", "object_via": "glossary", "match_confidence": null, "fuzzy_surface": null, "quote": "..."}}], "unresolved_mentions": ["..."]}}

## Document ({meta['file']}, type={meta['type']}, date={meta['date']})
\"\"\"{doc_text}\"\"\"
"""



def build_batch_prompt(docs: list[tuple[str, dict, str]], store: Store) -> str:
    """N docs in one call. Response: {"<doc_id>": {"facts": [...]}} — same fact schema."""
    sections = []
    for doc_id, meta, text in docs:
        sections.append(f'### Document id: {doc_id}  (type={meta["type"]}, date={meta["date"]})\n"""{text}"""')
    one = build_prompt("PLACEHOLDER", {"file": "x", "type": "x", "date": "x"}, store)
    head = one.split("## Document (")[0]
    head = head.replace(
        "## Time rules (observed_at for this document: x)",
        "## Time rules (observed_at = the date shown in each Document header; resolve relative phrases against THAT date)")
    return (head
            + "## Documents — extract facts for EACH document separately, keyed by its document id\n"
            + "\n\n".join(sections)
            + "\n\n## Output\nSTRICT JSON only: {\"<doc_id>\": {\"facts\": [ ... same per-fact schema as before ... ]}} "
              "with one entry per document id above (empty facts array if a document yields none).\n")

# ---------------------------------------------------------------------------
# Validation + apply
# ---------------------------------------------------------------------------

_WS = re.compile(r"\s+")


def _norm_ws(s: str) -> str:
    return _WS.sub(" ", s or "").strip()


def validate_fact(cand: dict, doc_text: str, meta: dict, store: Store) -> dict:
    """Validate one extracted candidate -> normalized fact dict. Raises ValidationError."""
    if not isinstance(cand, dict):
        raise ValidationError("fact is not an object")
    predicate = cand.get("predicate")
    if predicate not in PREDICATES:
        raise ValidationError(f"unknown predicate {predicate!r}")

    subject = validate_subject(predicate, cand.get("subject") or "", store.resolve_entity)
    obj = validate_object(cand, store.resolve_entity)

    # retracts (multi-cardinality removal) -> RETRACTION mode, BEFORE mode validation
    retracts = bool(cand.get("retracts"))
    if retracts:
        if PREDICATES[predicate].cardinality != "multi":
            raise ValidationError(f"retracts is only valid on multi-cardinality predicates, not {predicate}")

    raw_mode = cand.get("assertion_mode")
    mode = (raw_mode if retracts and raw_mode in ("HEDGED", "CONDITIONAL")
            else "RETRACTION" if retracts else raw_mode)
    if mode not in ASSERTION_MODES:
        raise ValidationError(f"bad assertion_mode {mode!r}")
    tres = cand.get("time_resolution")
    if tres not in TIME_RESOLUTIONS:
        raise ValidationError(f"bad time_resolution {tres!r}")
    valid_from = cand.get("valid_from")
    if tres == "UNKNOWN":
        valid_from = None
    else:
        if not (isinstance(valid_from, str) and re.fullmatch(r"\d{4}-\d{2}-\d{2}", valid_from)):
            raise ValidationError(f"time_resolution={tres} requires valid_from YYYY-MM-DD, got {valid_from!r}")

    quote = _norm_ws(cand.get("quote") or "")
    if not quote or _norm_ws(doc_text).find(quote) < 0:
        raise ValidationError(f"quote not found verbatim in doc: {quote[:60]!r}")

    supersedes = cand.get("supersedes")
    if supersedes == "SLOT":
        supersedes = "SLOT"
    elif isinstance(supersedes, str) and supersedes.startswith("SLOT:") and len(supersedes) > 5:
        supersedes = supersedes  # cross-slot decomposition edge
    else:
        supersedes = None

    quals = cand.get("qualifiers") or {}
    if not isinstance(quals, dict) or not all(isinstance(k, str) and isinstance(v, str) for k, v in quals.items()):
        raise ValidationError("qualifiers must be an object of string->string")
    quals = validate_qualifiers(predicate, quals)
    if retracts and quals:
        raise ValidationError("retracts on qualified slots not supported in PoC")

    # soft-match discipline (§8.3): fuzzy binds are DECLARED and confidence-gated, never silent
    svia = cand.get("subject_via", "glossary")
    ovia = cand.get("object_via", "glossary")
    for v in (svia, ovia):
        if v not in ("glossary", "fuzzy"):
            raise ValidationError(f"matched_via must be glossary|fuzzy, got {v!r}")
    conf = cand.get("match_confidence")
    fuzzy_surface = (cand.get("fuzzy_surface") or "").strip()
    if "fuzzy" in (svia, ovia):
        if not isinstance(conf, (int, float)) or not (0.0 <= conf <= 1.0):
            raise ValidationError("fuzzy match requires match_confidence in [0,1]")
        if conf < 0.6:
            raise ValidationError(f"fuzzy match confidence {conf} < 0.6: OMIT the fact instead")
        if not fuzzy_surface:
            raise ValidationError("fuzzy match requires the original surface in fuzzy_surface")
    else:
        conf = None

    object_entity_id = obj if cand.get("object_kind") == OBJECT_KIND_ENTITY and store.resolve_entity(obj) else None

    return {
        "subject": subject,
        "predicate": predicate,
        "qualifiers": quals,
        "object": obj,
        "object_entity_id": object_entity_id,
        "valid_from": valid_from,
        "valid_to": None,
        "observed_at": meta["date"],
        "ingested_at": meta["date"] + "T00:00:00Z",
        "assertion_mode": mode,
        "time_resolution": tres,
        "source_fidelity": meta["type"],
        "source_doc": meta["file"],
        "source_spans": [cand.get("quote") or ""],
        "extractor_ver": EXTRACTOR_VER,
        "supersedes": supersedes,
        "matched_via": {"subject": svia, "object": ovia, "confidence": conf},
        "fuzzy_surface": fuzzy_surface,
    }


def parse_response(raw: str) -> dict:
    """Strict-JSON with one recovery attempt: strip markdown fences / leading prose."""
    raw = raw.strip()
    try:
        return json.loads(raw)
    except json.JSONDecodeError:
        m = re.search(r"\{.*\}", raw, re.DOTALL)
        if not m:
            raise ValidationError("response contains no JSON object")
        return json.loads(m.group(0))


# ---------------------------------------------------------------------------
# Commands
# ---------------------------------------------------------------------------

def load_manifest():
    return json.loads((CORPUS / "manifest.json").read_text())


def doc_text(meta):
    return (CORPUS / "docs" / meta["file"]).read_text()


def cmd_prompts(batch: int = 1):
    PROMPTS = OUT / CORPUS.name / "prompts"; PROMPTS.mkdir(parents=True, exist_ok=True)
    store = Store(str(DB))
    if batch <= 1:
        for doc_id, meta in load_manifest().items():
            p = PROMPTS / f"{doc_id}.txt"
            p.write_text(build_prompt(doc_text(meta), meta, store))
            print(f"wrote {p}")
        return
    items = list(load_manifest().items())
    for bi in range(0, len(items), batch):
        docs = [(did, meta, doc_text(meta)) for did, meta in items[bi:bi + batch]]
        p = PROMPTS / f"batch-{bi // batch + 1:02d}.txt"
        p.write_text(build_batch_prompt(docs, store))
        print(f"wrote {p} ({len(docs)} docs)")


def cmd_apply():
    RESP = OUT / CORPUS.name / "responses"
    store = Store(str(DB))
    all_facts, errors = [], []
    batch_files = sorted(RESP.glob("batch-*.json"))
    batch_data = {}
    for bf in batch_files:
        try:
            batch_data.update(json.loads(bf.read_text()))
        except (ValidationError, json.JSONDecodeError) as e:
            errors.append({"doc": bf.name, "error": f"unparseable batch: {e}"})
    for doc_id, meta in sorted(load_manifest().items()):
        rf = RESP / f"{doc_id}.json"
        if not rf.exists() and batch_data:
            if doc_id not in batch_data:
                errors.append({"doc": doc_id, "error": "missing response file"})
                continue
            rf = None  # served from batch_data below
        text = doc_text(meta)
        try:
            obj = parse_response(rf.read_text() if rf else json.dumps(batch_data[doc_id]))
            cands = obj.get("facts", []) if isinstance(obj, dict) else []
        except (ValidationError, json.JSONDecodeError) as e:
            errors.append({"doc": doc_id, "error": f"unparseable: {e}"})
            continue
        for mention in (obj.get("unresolved_mentions") or []):
            if isinstance(mention, str) and mention not in store.ignore_surfaces_list():
                store.add_unresolved(doc_id, [mention], meta["date"] + "T00:00:00Z")
                store.open_clarification(mention, doc_id)
        for i, cand in enumerate(cands):
            try:
                fact = validate_fact(cand, text, meta, store)
            except ValidationError as e:
                errors.append({"doc": doc_id, "index": i, "error": str(e), "candidate": cand})
                continue
            fact["fact_id"], fact["claim_key"] = fact_ids(
                fact["subject"], fact["predicate"], fact["qualifiers"],
                fact["object"], fact["observed_at"], fact["source_doc"],
                fact["assertion_mode"], fact["valid_from"])
            # qualified replacement: supersedes the UNQUALIFIED slot that held this object
            if fact["supersedes"] == "SLOT" and fact["qualifiers"] and fact.get("object_entity_id"):
                unqual = store.query(
                    "SELECT DISTINCT slot_key FROM facts WHERE predicate=? AND object_entity_id=? "
                    "AND qualifiers_json='[]' LIMIT 3",
                    (fact["predicate"], fact["object_entity_id"]))
                if unqual:
                    fact["supersedes"] = "SLOT:" + unqual[0]["slot_key"]
            inserted = store.ingest_fact(fact)
            mv = fact.get("matched_via") or {}
            if inserted and "fuzzy" in (mv.get("subject"), mv.get("object")):
                conf = mv.get("confidence") or 0.0
                surface = fact.get("fuzzy_surface", "")
                store.add_soft_link(fact["fact_id"], surface,
                                    fact["object_entity_id"] or fact["object"],
                                    conf, fact["ingested_at"])
                if conf < 0.8:  # bound, but a human should confirm the identity
                    store.open_clarification(surface, doc_id, status="open",
                                             confidence=conf, entity_id=fact["object_entity_id"])
            fact["inserted"] = inserted
            fact["doc"] = doc_id
            all_facts.append(fact)
    (OUT / CORPUS.name / "extractions.json").write_text(json.dumps(all_facts, indent=2))
    (OUT / CORPUS.name / "validation_errors.json").write_text(json.dumps(errors, indent=2, default=str))
    print(f"ingested {len(all_facts)} facts; {len(errors)} validation errors -> out/validation_errors.json")


def cmd_run(model: str | None):
    model = model or "gpt-4o-mini"
    base = os.environ.get("OPENAI_BASE_URL", "https://api.openai.com/v1")
    key = os.environ.get("OPENAI_API_KEY")
    if not key:
        sys.exit("set OPENAI_API_KEY (and optionally OPENAI_BASE_URL, TKS_MODEL)")
    RESP = OUT / CORPUS.name / "responses"; RESP.mkdir(parents=True, exist_ok=True)
    store = Store(str(DB))
    for doc_id, meta in load_manifest().items():
        body = json.dumps({
            "model": model, "temperature": 0,
            "messages": [{"role": "user", "content": build_prompt(doc_text(meta), meta, store)}],
        }).encode()
        req = urllib.request.Request(f"{base}/chat/completions", data=body,
                                     headers={"Authorization": f"Bearer {key}",
                                              "Content-Type": "application/json"})
        resp = json.loads(urllib.request.urlopen(req).read())
        content = resp["choices"][0]["message"]["content"]
        (RESP / f"{doc_id}.json").write_text(content)
        print(f"{doc_id}: extracted")


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("cmd", choices=["prompts", "apply", "run"])
    ap.add_argument("--model")
    ap.add_argument("--batch", type=int, default=1)
    a = ap.parse_args()
    {"prompts": lambda: cmd_prompts(a.batch), "apply": cmd_apply,
     "run": lambda: cmd_run(a.model)}[a.cmd]()
