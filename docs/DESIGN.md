# TKS — Temporal Knowledge System: Full Design

> A personal knowledge base that ingests AI meeting summaries, transcripts, design docs,
> emails, and Slack, and answers **what is currently true, what was true as of a date, and
> why** — handling supersession as things change over time.
>
> Scope: single user. Not multi-tenant, no access control, no compliance/erasure. Self-hosted,
> SQLite (PoC) → Postgres (prod), zero cloud dependencies required.
>
> This document is the complete design, incorporating everything learned from the PoC
> (see `docs/DECISIONS.md` for the decision log and `docs/ROADMAP.md` for what remains).

---

## 1. The problem, and why not plain RAG

Plain RAG retrieves text by semantic similarity with no notion of whether a statement is
still true. BM25/hybrid improves *which chunk you find*, not *whether it's current*. The
three requirements:

1. **Temporal relevance** — never serve an old statement as current.
2. **Supersession** — new info must *invalidate* superseded facts, not just rank below them.
3. **Entity/multi-hop** — connect facts about the same thing across many docs over time.

Approach: a **bitemporal knowledge graph as an evolving world model**, fed by an
extraction pipeline, with vector search demoted to a recall aid. Related work:
Graphiti/Zep, Microsoft GraphRAG, LightRAG — this design differs by making supersession
**one deterministic function** over append-only facts rather than per-edge LLM judgments.

## 2. The spine (load-bearing decisions)

1. **An append-only fact store is the source of truth.** Graph, vectors, and any
   projection are disposable rebuildable views.
2. **Rebuilding views never calls an LLM.** Extraction happens once at ingest; its
   output (facts) is what's stored. Re-running the extractor later appends facts under a
   new `extractor_ver`; old facts are never mutated.
3. **Supersession is a small set of pure functions** — one fold per cardinality family —
   fully determined by stored fields, property-tested.
4. **Truth is computed, never stored.** "Current state of a slot" does not exist as a row
   anywhere; it is the fold's output at query time.
5. **Everything upstream of truth is stored as data**: meeting links, entity resolutions,
   alias decisions, clarification answers, registry edits — so improving any of them is a
   re-run, never a destructive edit.

## 3. Storage

### 3.1 Engine: SQLite now, Postgres later — one schema

Portable-subset rules (see DECISIONS D1):

- timestamps: **TEXT ISO-8601 UTC, app-supplied** (no `now()` defaults, no `timestamptz`)
- ids: **app-generated** (content hashes for facts, slugs/UUIDv7 for entities)
- **no jsonb columns where a table is more honest** (aliases/pinned ids are child tables)
- no booleans; no engine-specific SQL outside `tks/dialect.py`
- interval overlap uses a portable predicate, not GiST range indexes:
  `valid_from < :end AND (valid_to IS NULL OR valid_to > :start)`
- `tests/test_store.py` **must pass unchanged against Postgres** — that suite *is* the
  portability contract. Migration later = bulk copy + view rebuild.

### 3.2 Tables

```sql
facts(
  fact_id TEXT PRIMARY KEY,     -- sha256(normalized fact + source) => idempotency
  claim_key TEXT NOT NULL,      -- sha256(subject|predicate|quals|object), source-free
  subject TEXT NOT NULL,        -- resolved entity id
  predicate TEXT NOT NULL,      -- canonical predicate id
  qualifiers_json TEXT NOT NULL,
  slot_key TEXT NOT NULL,       -- subject|predicate|canonical-quals — the unit supersession competes over
  object TEXT NOT NULL,         -- entity id or literal value
  object_entity_id TEXT,
  valid_from TEXT,              -- EVENT time, best estimate (null => UNKNOWN, never wins)
  valid_to TEXT,                -- null = believed current (superseded slots close implicitly)
  observed_at TEXT NOT NULL,    -- RELIABLE: meeting/email/message timestamp
  ingested_at TEXT NOT NULL,
  assertion_mode TEXT NOT NULL, -- §5
  time_resolution TEXT NOT NULL,
  source_fidelity TEXT NOT NULL,
  source_doc TEXT NOT NULL,
  source_spans_json TEXT,       -- char ranges -> join key to retrievable text
  extractor_ver TEXT NOT NULL,
  supersedes TEXT               -- "SLOT" (same slot) | "SLOT:<slot_key>" (cross-slot decomposition)
);

entities(entity_id, type_id, name)
entity_aliases(entity_id, alias)             -- the glossary (L1 resolution)
entity_type_versions(type_id, version, supersedes, extends, display_name,
                     attributes_schema, resolution_strategy, allowed_predicates,
                     compat, change_note)    -- versioned type registry (designed, §3a)
events(event_id, kind, claim_key, reason, created_at)          -- JUNK dismissals
soft_links(fact_id, surface, entity_id, confidence, created_at) -- declared fuzzy binds
unresolved_mentions(doc, surface, created_at)                  -- omissions ledger
clarifications(id, surface, first_doc, status, entity_id, kind, confidence, resolved_at)
ignore_surfaces(surface, created_at)                           -- user-declared noise
registry_log.jsonl                                             -- replayable registry edits (corpus-side)
```

Idempotency: `INSERT OR IGNORE` on `fact_id`. A fact's identity **includes its source**,
so the same claim from two meetings is two facts — corroboration is a source *set* with a
same-document independence rule.

## 3a. Entity types & the versioned type registry

Type an entity only when the type changes how it's resolved, filtered, or traversed;
everything else is a generic `Concept`. PoC types: `Person` (pinned to an identity *set*:
emails, Slack ids, Exchange identities), `Meeting` (provenance root), `MeetingSeries`,
`Document`, `Project` (soft id + aliases), `Service` (soft id + aliases), `Concept`.
Deliberately *not* types: Milestone (a qualified `target_date`/`status` over time),
Attendee (the `attended` relation), Decision/ActionItem/Risk (facts first; promote only if
they grow attributes — **ActionItem promotion is expected early in real use**).

**Type-object pattern, versioned** — types are registry *data*, not code:

```sql
entity_types(type_id PK, current_version INT, created_at)         -- stable identity + pointer
entity_type_versions(type_id, version, supersedes, extends,       -- append-only; INSERT-only grants
                     display_name, extends frozen per version,
                     attributes_schema jsonb-schema, resolution_strategy,
                     allowed_predicates, compat, change_note, PK(type_id, version))
entities(entity_id PK, type_id, type_version, attributes, pinned_ids, aliases,
         FK (type_id, type_version) -> entity_type_versions(type_id, version))
```

Five semantic rules:

1. Writes validate against the entity's **pinned** version, never current.
2. Reads resolve the pinned version — an entity created under `project.v2` renders with
   v2's schema forever.
3. New facts validate against **current** type versions.
4. Traversal/instanceof uses type ids (current hierarchy); the pinned hierarchy is kept
   for audit.
5. No auto-migration. Bulk re-versioning is an explicit, logged job driven by `compat`.

Hard rule: **types never leak into supersession.** The fold's inputs are closed
(§6); types govern identity, validation, and traversal only.

Resolution dispatches on a declared `resolution_strategy` per type:
`PINNED` (Person: identity-set/email match), `SOFT_ALIAS` (Project/Service),
`TEMPORAL_ROOT` (Meeting).

## 3b. Meeting as provenance root (Outlook MCP) — designed, not yet built

A `Meeting` entity is the root facts hang off; every fact from a meeting inherits its
`observed_at` and attendees. Learned-from-real-calendar-data rules:

- **Filter non-knowledge entries** before they become roots: all-day/OOO/OOF, personal
  blocks, canceled, holds. A meeting is a root only if it has real content attached.
- **Recurring meetings have two levels**: Outlook `seriesId` is a calendar artifact (one
  daily standup appeared under four seriesIds in one week). `CalendarSeries` = what
  Outlook gives; `MeetingSeries` = the logical meeting (grouped by subject + organizer +
  time slot; auto-group only clear matches, soft links otherwise).
- **1:1 rule**: subject `1:1 <alias>/mikekao` → `about` that Person; or "1:1" + exactly
  two attendees → the other attendee. One-off 1:1s set `about` on the occurrence.
- **People pin to identity sets** (email/Slack/all Exchange identities) — attendee emails
  give typo-proof ground truth and the attendee-scoped candidate set for resolution.
- **Invited ≠ attended**: `invited[]` (calendar, always reliable) vs `attended[]`
  (only on positive evidence: join logs, voice count, user correction). Never downgrade
  on silence. ER candidate sets prefer `attended`, fall back to `invited` with a
  confidence penalty — a no-show invitee must never win a name resolution.
- **Summary → meeting linking** ("a wrong link is worse than no link"): exact calendar id
  → Zoom id → scored match (time + subject + attendee overlap) with threshold AND margin;
  otherwise a **synthetic Meeting** built from the summary (lower time confidence). Links
  stored as data with `method`/`score`/`linkerVersion`; re-linkable.

## 4. Ontology (predicates)

Small curated canonical set + typed signatures, validated at write (rejects extraction
garbage cheaply, no second LLM call):

```
uses        (Service|Project -> Service|Concept)  single
owns        (Person -> Service|Project)           single      qualifiers: {region}
reports_to  (Person -> Person)                    single
member_of   (Person -> Project)                   multi       (set semantics, §6b)
status      (Project|Service -> VALUE)            single
target_date (Project|Service -> DATE)             single
```

- Cardinality decides *what supersedes what*: `single` → new value replaces; `multi` →
  set semantics (adds − scoped retractions); qualified-single → one winner per qualifier.
- Slot = `(subject, predicate, qualifiers)` — canonicalized into `slot_key`.
- Qualifier keys are **permissioned per predicate**; unknown qualifiers are rejected at
  write (this gate caught real model hallucination in testing).
- **`Other`/raw-phrase capture** (designed): an extraction that maps to no predicate is
  never silently dropped — captured for promotion. Complement: `predicate_gaps` in the
  extraction contract (planned) — claims that map to no predicate surface in the harvest
  report, feeding ontology growth the same way unresolved surfaces feed the glossary.

## 5. Time & assertion mode

Failure to avoid: *"As we decided last quarter we use X; going forward we'll move to Y."*
Naive dating makes the restatement outrank the decision.

```text
TimeResolution:   EXPLICIT_DATE | RELATIVE_RESOLVED | DEFAULTED_TO_OBSERVED | UNKNOWN
AssertionMode:    FORWARD_DECISION | BACKGROUND_RESTATEMENT | OBSERVATION | HEDGED
                  | CONDITIONAL | RETRACTION (structural, multi slots only)
```

- `observed_at` is reliable; `valid_from` is a best estimate (when the fact became
  established — almost always observed_at, unless the text dates establishment itself).
- **Mode gates winning before any date comparison.** Restatements/hedges/conditionals
  corroborate but never win. Relative phrases resolve a *value* into `object`; the
  establishment date stays observed_at.
- **No silent default dates**: no cue → `DEFAULTED_TO_OBSERVED` (visible);
  unresolvable → `UNKNOWN` (never a winner).
- Known error direction: a misclassified decision (FORWARD → BACKGROUND) serves stale
  truth silently — mitigated by rule 7 below (soft-contested degradation) and by the
  corrections digest.

## 6. The supersession folds

### 6a. Single / qualified-single (`resolve_slot`)

```text
STAGE 0 — eligibility: mode gates first. ELIGIBLE = {FORWARD_DECISION, OBSERVATION}.
          UNKNOWN time never wins. JUNK-dismissed claims are excluded everywhere
          (winners, sides, corroboration) but kept for history.
STAGE 1 — descending lexicographic key:
          (has_edge, edge_recency, fidelity, recency, factId)
          has_edge dominates; with an edge newer wins; without, fidelity then recency.
          factId is DISPLAY ORDER ONLY.
STAGE 2 — differing objects resolve only if the winner EARNED it:
            RESOLVED  iff (explicit edge) OR (winner temporally succeeds loser)
            CONTESTED otherwise (genuine tie, or older-higher-fidelity beating newer)
```

Amendments learned in review:

- **Implicit interval closing**: a superseded fact's interval closes at the winner's
  `valid_from` (valid_to is usually unknown). If an *older, higher-fidelity* fact beats a
  newer one on fidelity alone, intervals genuinely conflict → CONTESTED. Refinement
  without an edge can never silently lose to fidelity.
- **Cross-slot decomposition edges**: `supersedes = "SLOT:<target_slot>"` closes the
  target slot as of the edge's `valid_from` (rule: a qualified replacement supersedes the
  unqualified slot that held the same object). Facts in a closed slot remain as history.
- **`DECOMPOSED` answer**: a fully closed slot answers with pointers to the decomposing
  qualified slots, whose resolutions are the structural answer ("Bob (EMEA), Alice
  (Americas) — previously: Alice (unqualified, until Jun)").
- **Soft-contested degradation (invariant 7)**: ineligible evidence (hedges,
  restatements) that *differs* from the winner downgrades the answer —
  `warning.soft_contested` with the conflicting evidence listed. Never a clean serve of
  possibly-stale truth.
- All-dismissed slot → `NO_EVIDENCE` (rejected claims are not evidence).

### 6b. Multi-cardinality (`resolve_set_slot`)

Live set = time-aware latest **effective event** per member: eligible adds and winnable
retractions (`RETRACTION` mode) sorted by `(valid_from, factId)`; the latest event per
member decides membership. Hedged/conditional removals gate out (remove nothing);
a re-join after a retraction restores membership. Answer shape: `SET` with live members,
removed members, and corroborate-only evidence.

## 7. Source fidelity

One field feeding the fold: `DESIGN_DOC > RAW_TRANSCRIPT > STT_SUMMARY > DERIVED`.

- A casual Slack line or STT summary should not silently overrule a design doc just by
  being newer — only an explicit supersession edge should.
- Where transcript and summary both exist, extract from the transcript (higher fidelity,
  half the calls).
- Accept the ceiling: where only a summary exists, that's the best fidelity available.

## 8. Entity resolution

Three cheap layers:

1. **Surface normalization (glossary)**: alias table + canonical ids. Recurring STT
   garbles get *promoted* into the alias table (append-only, with provenance and
   evidence counts). Improving the glossary is data + a re-run, never an edit.
2. **Identity, type-scoped, context-scoped**: resolve against the entity list first
   (exact), then the meeting's attendee set / series history. Person pins to identity
   sets via email — typo-proof ground truth for the most important type.
3. **Confidence-gated fuzzy matching (soft links)**: approximate matches are **declared**
   (`matched_via: glossary|fuzzy`, `match_confidence`, `fuzzy_surface`) — never silent.
   `conf < 0.6` → omit. `0.6–0.8` → bind + queue for user confirmation.
   `≥ 0.8` → bind with a `loose_match` badge on every answer built on it. Wrong
   fuzzy binds are reversible (drop the link); wrong merges never happen silently.

Resolution is stored as data keyed to the fact (span → resolved id), so improving the
resolver is a re-run. **Clarification queue**: unresolvable surfaces open queue items
("What is 'Project Hydra'?"); user answers alias-of / new-entity / noise; resolutions
append to a replayable registry log and name their docs for re-extraction.

## 9. Retrieval & answering

- Vector search is a **recall hint only** — which slots to look at. It cannot do "as of".
- Chunks link back to facts via `source_spans`; chunks backing no fact are narrative
  context, never the source of an asserted answer.
- Answers are grounded on folded facts; chunk text is citation evidence. A citation check
  (NLI, not string match) verifies the generated claim matches the backing fact.
- **Answer shapes**: `RESOLVED` · `CONTESTED` (both sides + sources) · `HISTORICAL`
  (as-of fold) · `DECOMPOSED` (structural split) · `SET` (multi membership) ·
  `ONLY_EVIDENCE` (claims exist, none may win) · `NO_EVIDENCE` (honest abstention —
  never a fallback to the model's own guess). Every answer carries provenance: source,
  mode, fidelity, span, corroboration count, single-source label, soft-contested
  warnings, loose-match badges.
- **"As of" names its axis**: `valid_from` (what became true then) vs `observed_at`
  (what I knew then). Both folds exist; queries pick.

## 10. Hallucinations & honesty

The store faithfully keeps what the extractor produced, including mistakes. Detection is
simple; uncertainty is *visible*:

- **Corroboration count** per claim (same-document doesn't count twice); single-source
  claims labeled.
- **CONTESTED** rather than guess; **soft-contested** rather than clean-serve; **fuzzy
  bind badges** rather than silent identity.
- **You-in-the-loop**: noticing something wrong appends a JUNK/RETRACTION — keyed by
  `claim_key`, so re-extractions of the same claim auto-inherit the dismissal. No
  mutation, full history preserved.

## 11. Corrections & feed-forward

Corrections are classified by kind; each has its own channel:

| Kind | Channel | Mechanism |
|---|---|---|
| Identity/garble | **glossary** | alias append → automatic on next ingestion |
| Extraction behavior | **corrections digest** | rules injected into every prompt (`corpus/digest.json`); promote to `extractor_ver` + golden-set test when it outgrows prompting |
| Wrong claim | **claim-keyed dismissal** | JUNK event; re-extracted equivalents auto-dismissed at ingest |
| Unknown entity | **clarification queue** | user answer → registry action → doc re-queue |
| Registry edits | **registry log** | replayable jsonl beside the corpus; rebuilds keep user background |

**The golden set closes the loop**: every human correction is a regression-test
candidate; extractor_ver bumps must pass the golden set. Corrections become CI for the
extractor, not prompt advice.

## 12. Extraction pipeline

- **Extraction happens once at ingest**; everything downstream is deterministic.
- Contract: schema-constrained JSON per doc; validated on 8+ gates (predicate known,
  subject/object resolve, signature match, qualifier permissions, mode/time enums,
  verbatim quote span, retracts-only-on-multi, fuzzy-match declaration).
- **Corrections digest + noise list + ontology + glossary slice** injected per prompt.
- Batch mode: N docs per call, responses keyed by doc id.
- **Throughput levers**: cheap pre-filter (most docs yield zero facts), tiered models by
  doc class, queue with recent-first priority, one extraction per meeting (transcript
  only), targeted re-extraction only (extractor upgrades are selective migrations).
- **Backfill on demand**: don't extract history upfront — a `NO_EVIDENCE` answer is the
  extraction scheduler for that topic's historical docs.
- **Extraction quality is the scaling limit**: at ~20 meetings/week the corpus is
  decades from storage limits; the corrections rate is the number that matters.

## 13. Surfaces

One code path (`tks/api.py`), three surfaces:

1. **SDK** — `TKS.open(db, corpus)` → `ingest_doc`, `apply_response`, `ask`, `pending`,
   `resolve_clarification`, `correct`, `harvest`, `stats`.
2. **MCP server** (`tks.mcp_server`, zero-dep stdio JSON-RPC) — `tks_ask`, `tks_ingest`,
   `tks_apply`, `tks_pending`, `tks_resolve`, `tks_correct`, `tks_harvest`, `tks_stats`.
   Clarifications surface **in-band**: ingest responses carry new questions and
   `tks_pending` returns the whole inbox (unknown entities, fuzzy confirms, contested
   slots with claim_keys) so an agent can relay questions mid-conversation and resolve
   them. HTTP API deferred until a non-agent consumer exists.
3. **CLI** — seed / extract (prompts|apply|run --batch) / ask / review (auto|checklist|
   harvest) / clarify (list|export|apply|resolve|requeue) / pending.

## 14. Implementation status

| Area | Status |
|---|---|
| Fact store, folds (single/multi), bitemporal, dismissal, soft links, ledger, clarifications | **built + tested** (41 tests: fold properties, store contract, phase-2/3 semantics, SDK/MCP) |
| Extraction pipeline (prompt, gates, batch, digest, noise list) | **built + tested** |
| Surfaces: CLI, SDK, MCP (stdio) | **built + wire-tested** |
| Versioned type registry | designed (§3a), not built |
| Meeting provenance root, Outlook ingest, linker, attended/invited | designed (§3b), not built |
| Vector recall, `Other` capture, `predicate_gaps`, digest automation, digests UI, capture tool, HTTP API, GC | designed, deferred |

## 15. Honest limits

- **Correctness is best-effort** — LLM extraction from lossy summaries. The system tracks
  *what you believed and why* and flags uncertainty; it does not know ground truth.
- **Echo chamber**: repetition across meetings looks like corroboration; treat it as weak.
- **Summary information loss**: audio→ASR→summarizer dropped nuance before ingestion.
- **Cold start is ontology/glossary-bound** (measured: raw AMI transcripts yield zero
  facts, zero garbage, on an unmapped vocabulary). Bootstrap tooling is the yield lever.
- **The review loop is behavioral**: corrections, adjudications, and digest authoring
  assume a recurring human pass. It is the system's single point of failure and no schema
  can enforce it.

## 16. Evaluation

Methodology: authored ground truth vs extractions → **corrections per 100 facts**;
golden question set for end-to-end behavior. Thresholds: **< 5 GO · 5–15 TUNE ·
> 15 PIVOT** (input-quality problem; fix capture upstream, not machinery).

| corpus | docs | facts | validation errors | corrections/100 | golden set |
|---|---|---|---|---|---|
| synthetic-12 (hand-authored) | 12 | 21 | 0 | 9.5 | 12/12 |
| corpus-gen (generated, STT-garbled, GT'd) | 22 | 23 | 0 | 4.3 | 14/14 |
| corpus-real (QMSum/AMI raw transcripts) | 10 | 0 | 0 | abstention-perfect | — |
| corpus-core (phase-2 semantics) | 6 | 12 | 0 | 0.0 | 4/4 |

Known caveats: small n (one error swings 4–5 points); single model tested; the real
deciding number comes from the user's own 50 documents.
