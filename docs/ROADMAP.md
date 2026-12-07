# Roadmap

## The gate: the real 50-doc run

Everything now funnels into one measurement: **corrections per 100 facts on the user's
own corpus**. Tooling is ready (`manifest` + `review checklist` + `review auto`), and the
phase-3 gates make it *more* honest than earlier runs (soft-link flags, conflict warnings,
and the omissions ledger are active — it will see errors earlier runs were blind to).

Steps:
1. Seed the real glossary (`seed.json`: people/services/projects/aliases — the one input
   that can't be generated).
2. Drop 50 real summaries + manifest (dates, types).
3. Extract (batched), apply, mark the checklist, score.
4. Decide: **< 5 GO** → v1 build · **5–15 TUNE** → digest/glossary iterations, re-measure ·
   **> 15 PIVOT** → fix capture upstream (transcripts/notes quality), not machinery.

## Before the run (small, recommended)

- [ ] **Model variance check** — corpus-gen through a second model, compare corrections/100.
      Retires "is extraction model-fragile" and informs model choice for the real run.
- [ ] **Predicate-gap ledger** — extend the extraction contract with `predicate_gaps`
      (claims mapping to no predicate), same ledger/harvest/digest pattern as unresolved
      surfaces. The real corpus will surface deferred concepts (ActionItem, Commitment,
      Risk) as gaps; this makes them countable instead of silently dropped.

## After GO

- [ ] Meeting provenance root: Outlook MCP ingest, non-knowledge filters, series grouping,
      invited/attended two-tier, summary→meeting linker (§3b design ready)
- [ ] `tks_capture` — "remember X" MCP tool (source: you); exercises you-in-the-loop daily
- [ ] Digests — what changed this week per project (one job over `ingested_at`)
- [ ] Review queue UX — contested adjudication + clarification answering as a habit surface
- [ ] Versioned type registry (schema in DESIGN §3a) — build when real types start multiplying
- [ ] Vector recall behind `RecallStore` — trigger: graph lookup demonstrably misses
- [ ] Golden-set CI — extractor_ver bumps must pass accumulated corrections

## After TUNE

- [ ] Corrections-digest iterations on real failures, glossary promotion passes,
      re-measure. No new subsystems until the number crosses 5.

## After PIVOT

- [ ] Upstream capture quality (raw transcripts / written post-meeting notes) becomes the
      project; downstream machinery waits.

## Explicitly deferred (design slots exist)

HTTP API (until a non-agent consumer) · incremental projection & GC (rebuilds are cheap)
· ontology governance (until the vocabulary sprawls) · independence-aware corroboration ·
multi-field time intervals · Other-capture tier · retention/pruning policy (before ~1M facts,
i.e., decades).
