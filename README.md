# TKS PoC — Temporal Knowledge System, minimal proof

**Docs**: [docs/DESIGN.md](docs/DESIGN.md) — full system design (all 16 sections, amended
by everything the PoC taught) · [docs/DECISIONS.md](docs/DECISIONS.md) — decision log with
rationale and the live evidence behind each · [docs/ROADMAP.md](docs/ROADMAP.md) — the gate
(real 50-doc run), pre-run hardening, and the deferred list.

Measures the one number that decides go/tune/pivot: **corrections per 100 extracted facts**.

Zero dependencies (Python 3.12 stdlib + sqlite3). Extraction is LLM-only at ingest (§2);
everything downstream (fold, queries, review) is deterministic.

## Run

```bash
python3 -m unittest discover -s tests      # fold property tests + store contract (16 tests)
rm -f out/tks.db*
python3 -m tks.seed                        # entities + aliases from corpus/seed.json
python3 -m tks.extract prompts            # one prompt per corpus doc -> out/prompts/
#   ... run each prompt through any LLM, save raw responses to out/responses/<doc_id>.json ...
#   (or: TKS_MODEL=gpt-4o-mini OPENAI_API_KEY=... python3 -m tks.extract run)
# batch mode (multiple docs per LLM call):
#   python3 -m tks.extract prompts --batch 4   -> out/<corpus>/prompts/batch-XX.txt
#   save combined {"<doc_id>": {"facts": [...]}} to out/<corpus>/responses/batch-XX.json
# corpus selection: TKS_CORPUS=<dir> TKS_DB=<name.db> (defaults: corpus, tks.db)
python3 -m tks.extract apply               # validate + ingest -> out/extractions.json
python3 -m tks.ask --all                   # seed golden set: 12 questions
python3 -m tks.review auto                 # corrections/100 vs corpus/ground_truth.json
python3 -m tks.review checklist            # human-marking checklist (use with YOUR real docs)
python3 -m tks.ask --subject ingest-service --predicate owns            # single query
python3 -m tks.ask --object graviton --predicate uses                  # object-directed
```

## Phase 2 — core semantics completed (corpus-core: 4/4 golden, 0.0/100)

Built on top of the PoC core, all property/unit tested (24 tests):

- **Multi-cardinality set fold** (`member_of` multi): live set = time-aware latest
  effective event per member; `retracts: true` removals; HEDGED/CONDITIONAL removals
  gate out (remove nothing); re-join after retraction restores membership. Answer
  shape: SET with members + removed list.
- **Cross-slot decomposition** (partial invalidation): regional split facts carry
  qualifiers (`owns {region}`); apply rewrites `supersedes: SLOT` + qualifiers into a
  cross-slot edge on the unqualified slot; the fold closes it (`DECOMPOSED`, with
  pointers), as-of folds before the edge still resolve the old owner. via_object
  answers prefer the decomposition STRUCTURE over any single winner.
- **JUNK / claim-keyed dismissals**: append-only `events` table; dismissed claims are
  excluded from truth (winners, sides, corroboration) but kept for history — and any
  re-extraction of the same claim auto-inherits the dismissal.
- **Corrections digest (feed-forward, proven live)**: corpus failures -> digest rules
  (corpus/digest.json) injected into extraction prompts. The c2 regional-split failure
  (qualifiers flattened) was measured, written into the digest, and the re-extraction
  emitted correct qualifiers on the first retry. The loop is mechanical, not aspirational.

Phase-2 findings:
1. **Extractor qualifier-blindness is real**: the prompt showed `"qualifiers": {}` but
   never said when to use them — the model flattened a regional split. Fixed by digest,
   not by hope. v1 needs qualifier documentation per predicate from day one.
2. **Implicit fuzzy ER exists despite the strict-glossary prompt**: "Sink Enjin" was
   silently matched to sync-engine. Here the match was RIGHT; the risk is when it's
   wrong. v1 must confidence-gate fuzzy matches into soft links (§8.3), not silent binds.

## Phase 3 — correctness gates closed (33 tests, 4/4 golden)

The three self-found defects from the capability review, fixed and live-proven:

1. **Soft-contested degradation** (invariant 7 completed): ineligible evidence that
   DIFFERS from the winner no longer ships as a clean RESOLVED — the answer carries
   `warning.soft_contested` with the conflicting evidence listed.
2. **Soft links for fuzzy binds** (§8.3 implemented): the extractor must declare
   `subject_via`/`object_via` ("glossary"|"fuzzy") + `match_confidence` + the original
   `fuzzy_surface`. Confidence < 0.6 -> OMIT enforced at validation. Fuzzy binds land in
   a `soft_links` table and every answer built on one carries a `loose_match` badge:
   `"answer": "priya", "loose_match": [{"surface": "Sink Enjin", "confidence": 0.9}]`.
   Silent binds are structurally impossible now.
3. **Omissions ledger**: `unresolved_mentions` per doc -> `unresolved_mentions` table ->
   `python3 -m tks.review harvest` ranks surfaces for glossary promotion (the
   vocabulary-bootstrap feed the AMI leg motivated).

Live finding #2 (captured and closed in the same session): **qualifier hallucination** —
the model invented `{"scope": "migration"}`; the typed-signature gate rejected it
(fail-loud, fact dropped), a digest rule was authored, and the retry emitted a clean
unqualified fact. Gate + digest loop closed a *new* error class end-to-end.

## Phase 4 — the clarification queue (where the user answers)

The missing human touch point, now built and live-proven (Project Hydra demo):

- **Unresolvable surfaces** no longer vanish: each becomes a *clarification* with
  context (doc, frequency). **Fuzzy binds < 0.8 confidence** are queued for confirmation
  (>= 0.8 auto-bind with the `loose_match` badge).
- Surfaces: `clarify list` / `clarify export answers.json` (the user edits this file) /
  `clarify apply` / `clarify resolve "X" alias:<id>|new:<Type>:<id>|noise` / `clarify requeue`.
- Three answers, three registry actions: **alias** (append to glossary), **new entity**
  (create with type), **noise** (ignore-list, injected into prompts so the extractor
  stops asking). Every resolution names its docs (`clarify requeue`) for re-extraction.
- **Registry events are replayable**: resolutions append to `registry_log.jsonl`; seed
  replays it, so DB rebuilds keep user background (invariant #2 held — a flaw the demo
  itself caught: the first rebuild lost Hydra, because registry state wasn't yet
  re-playable. Fixed, not papered over.)

Live demo: unknown "Project Hydra" -> both facts OMITTED + queued -> user answers
new:Project -> glossary updated -> re-extraction recovered all facts INCLUDING
"kickoff next Monday" -> target_date 2026-10-12, which pass one had lost entirely.

## Phase 5 — SDK + MCP surface (the KB becomes a tool agents can call)

Three layers, one code path (`tks/api.py` — the TKS facade; CLI/MCP/HTTP all wrap it):

- **SDK**: `TKS.open(db, corpus)` -> `ingest_doc` / `apply_response` / `ask` /
  `pending` / `resolve_clarification` / `correct` / `harvest` / `stats`.
- **MCP server** (`python3 -m tks.mcp_server`, zero-dependency stdio JSON-RPC):
  `tks_ask` · `tks_ingest` · `tks_apply` · `tks_pending` · `tks_resolve` ·
  `tks_correct` · `tks_harvest` · `tks_stats`. Wire-tested: initialize, tools/list,
  tool calls round-trip cleanly.
- **Clarifications surface IN-BAND, not just as a file**: ingest/apply responses carry
  newly opened questions; `tks_pending` returns the whole inbox with human-phrased
  questions and options. Contested slots appear as `adjudicate` items with both sides
  and their claim_keys, so "junk the wrong side" is one `tks_correct` call. An agent
  in chat can relay the question, hear the answer, and resolve it — no file editing.

Wire example (corpus-gen): `tks_pending` -> *"Conflicting truth for courier|status|:
at risk (transcript) vs on track (summary). Which is right?"* with both claim_keys;
`tks_ask courier status` -> CONTESTED with provenance while unresolved.

## Results across corpora

| corpus | docs | facts | validation errors | corrections/100 | golden set |
|---|---|---|---|---|---|
| synthetic-12 (hand-authored) | 12 | 21 | 0 | 9.5 | 12/12 |
| corpus-gen (generated, GT'd, STT-garbled) | 22 | 23 | 0 | **4.3** | 14/14 |
| corpus-real (QMSum/AMI raw transcripts) | 10 | 0 | 0 | n/a (no GT) | n/a |
| corpus-core (phase-2 semantics) | 6 | 9 | 0 | 0.0 | 4/4 |

- **corpus-gen (the scored leg): 4.3/100 → GO band.** The one correction is a genuine
  mode judgment ("status is done as of today" OBSERVATION vs GT FORWARD_DECISION —
  arguable); the 2 misses are the OMIT rule dropping a CONDITIONAL claim (known recall
  cost) — and 2 apparent corrections turned out to be *ground-truth authoring bugs*
  (transposed `owns`), which the harness surfaced both times they occurred.
- **corpus-real (the robustness leg): zero yield, zero garbage.** Raw AMI transcripts
  with a personal-scale glossary + 5-predicate ontology extract nothing — every candidate
  surface (wood, titanium, chip sets, named humans) is unresolvable, so the OMIT rule
  abstains honestly instead of inventing junk. **This is the cold-start finding, quantified:
  ontology/glossary bootstrap dominates real-world yield.** Mike's real corpus will do
  better than AMI's 2001 product meetings (his summaries are structured, entities are his
  actual projects/people), but expect meaningful extraction only after the glossary and
  predicate set cover the corpus vocabulary — exactly the glossary-accumulation loop the
  design predicts.

## Decision thresholds

| corrections/100 | verdict |
|---|---|
| < 5  | GO — proceed to v1 (linker, digests, capture path) |
| 5–15 | TUNE — corrections digest / glossary / prompt, re-measure |
| > 15 | PIVOT — input-quality problem; fix upstream capture, don't build the rest |

**Small-sample caveat:** at PoC scale (21 facts) a single error swings ~5 points. The
number matters on YOUR 50 real docs, not this synthetic corpus.

## Synthetic corpus result (12 docs, glm-5.3-flash via relay)

- 21 facts ingested, 0 validation errors (schema/ontology/quote checks all held)
- golden questions: **12/12 pass** — supersession edges, the restatement trap (§5),
  as-of folds, fidelity ordering, same-day CONTESTED, ONLY_EVIDENCE (hedged/conditional),
  garbled-entity glossary resolution ("Data Plex" → dataplex), relative dates, honest
  NO_EVIDENCE.
- corrections: 2/21 = **9.5/100** → TUNE band:
  1. `d06`: spurious fact — "Falcon beta targets..." misread "beta" as a status claim
  2. `d08`: "remains in development **per the spec**" classified OBSERVATION, should be
     BACKGROUND_RESTATEMENT — the error class §5 exists to catch (harmless here because
     a later FORWARD_DECISION owned the slot; exactly the case where it would NOT be
     harmless is the corrections-digest's first entry)

## Portability contract

One schema, two engines. SQLite today (PoC), Postgres at prod scale. Rules held in code:
TEXT ISO timestamps (app-supplied), app-generated ids, no jsonb (aliases are a child
table), no booleans, no engine-specific SQL outside `tks/dialect.py` (one function:
`facts_live_between`). `tests/test_store.py` must pass unchanged against Postgres — that
suite IS the portability contract. Migration later = bulk copy + view rebuild.

## Deliberately faked (do not gold-plate)

No Outlook ingest · no summary→meeting linker · no fuzzy ER · no multi-cardinality ·
no JUNK/claim-key dismissal events · no digests/UI/recall. `supersedes: "SLOT"` is a
slot-level edge marker, not a fact-to-fact edge — upgrade path documented in the design.

## Design invariants honored

Facts append-only (INSERT OR IGNORE on content-hash id) · truth computed, never stored
(fold runs at query time) · mode gates eligibility before dates · UNKNOWN time never
wins · contested differing values shown, never coin-flipped · provenance (source, mode,
fidelity, span) on every answer.
