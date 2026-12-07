# Decision Log

Architecture decisions made during the design review and PoC, with rationale and the
evidence that motivated them. Newest-relevant-first within sections.

## Storage & platform

- **D1 — Postgres for prod, SQLite everywhere (including prod until proven otherwise).**
  Portable-subset schema (TEXT ISO timestamps app-supplied, app-generated ids, no jsonb
  where a table works, no engine-specific SQL outside `dialect.py`). DynamoDB/Neptune/KB
  rejected: the three-store split loses transactional rebuilds and buys scale a personal
  corpus will never need. Migration = bulk copy; the store contract test is the portability
  guarantee. *Trigger to revisit:* concurrent ingest+query, service deployment, >1M chunks.
- **D2 — No graph engine.** Recursive CTEs over a rebuilt edges table; depth-limited,
  predicate-scoped traversals only. A second engine is a measured-scale decision.
- **D3 — pgvector when recall ships, as a pluggable rebuildable view** (`RecallStore`:
  None | SqliteVec | PgVector). v1 ships graph-facts-only.
- **D4 — Don't import DynamoDB single-table discipline.** Key/GSI pre-materialization is
  compensation for a restricted access model; Postgres indexes give the same read path
  lazily. Pre-materialize *structure* (edges, links, resolutions), keep *truth* dynamic.

## Resolution semantics

- **D5 — One pure fold per cardinality family; types never leak into it.** Single fold
  inputs closed to (cardinality, qualifiers, mode, fidelity, recency, explicit edge).
  Set fold for multi. All orderings property-tested as total orders; resolution is
  order-independent. Rationale: a probabilistic component must never define truth.
- **D6 — Earn-or-contest (STAGE 2 amendment).** Differing objects resolve only via an
  explicit edge or temporal succession; fidelity-beats-recency conflicts stay CONTESTED.
  Closes the "refinement silently loses to an old design doc" hole.
- **D7 — Cross-slot decomposition edges.** A qualified replacement supersedes the
  unqualified slot that held the object; closed slots answer DECOMPOSED with structural
  pointers. Partial invalidation is structural (decompose / precision-edge / scoped
  retraction), never a fold "partial" operator.
- **D8 — Implicit interval closing.** valid_to is usually unknown; a superseded fact's
  interval closes at the winner's valid_from — but only for a temporal successor (see D6).
- **D9 — Dismissed claims are not evidence.** All-dismissed slot → NO_EVIDENCE, not
  ONLY_EVIDENCE; rejected claims never appear as corroboration.
- **D10 — Soft-contested degradation.** Ineligible evidence conflicting with the winner
  downgrades the answer with a visible flag. Fixes the mode-misclassification silent
  failure (a mis-gated decision would otherwise serve stale truth confidently).

## Identity & correctness gates

- **D11 — Fact identity includes source.** Content-hash idempotency would collapse
  repeated claims and make corroboration counting impossible. claim_key (source-free)
  exists for dismissal inheritance.
- **D12 — Fuzzy binds are declared, never silent** (§8.3 implemented after a live catch:
  the model silently bound "Sink Enjin"→sync-engine under a strict-glossary prompt).
  <0.6 omit; 0.6–0.8 bind+confirm-queue; ≥0.8 bind+badge on answers.
- **D13 — Qualifier permissions enforced at write** — live-caught qualifier hallucination
  (`scope: migration`); the gate rejects fail-loud and the digest teaches the fix.
- **D14 — Versioned type registry (entity_types + append-only versions + pinned
  entities)** so old entities stay interpretable under their original definitions.
  Rules: writes pin/validate current-vs-pinned per §3a; no auto-migration; registry
  edits are replayable log events.

## Corrections & feed-forward

- **D15 — Corrections route by kind**: glossary append (identity), corrections digest +
  extractor_ver + golden set (behavior), claim-keyed JUNK (wrong claims), clarification
  queue (unknown entities). Prompt-injection is for patterns; slot-specific corrections
  never enter prompts.
- **D16 — Claim-keyed dismissals.** JUNK keyed to the claim (source-free hash) so
  re-extractions under any extractor_ver auto-inherit. Replaces fact-scoped corrections
  that would resurface on re-ingest.
- **D17 — Registry edits are replayable events** (`registry_log.jsonl` beside the corpus;
  seed replays). Caught live: the first DB rebuild lost a clarified entity.
- **D18 — The digest loop is the learning mechanism, proven twice live** (regional-split
  qualifier flattening; qualifier hallucination). Golden set turns each correction into
  extractor CI.

## Surfaces

- **D19 — SDK facade → MCP → (deferred) HTTP.** One code path under all surfaces. MCP
  chosen as the second surface because the consumer is agent-first; clarifications
  surface in-band (`tks_pending`) so agents can relay questions mid-conversation. MCP
  implemented hand-rolled (zero-dep) pending reconsideration if client compatibility
  demands the official SDK.
- **D20 — CLI stays thin over the SDK.** No surface reimplements truth.

## Evaluation

- **D21 — Corrections-per-100-facts is the deciding metric**; golden questions are the
  end-to-end check. Thresholds: <5 GO, 5–15 TUNE, >15 PIVOT (input-quality problem →
  fix capture upstream). Known caveats: small n; single model; harness must police the
  operator too (it caught three ground-truth authoring bugs during the PoC).
- **D22 — Lazy, demand-driven backfill.** NO_EVIDENCE answers are the extraction
  scheduler for history; never bulk-extract a corpus nobody queries yet.
