# TKS design overview

TKS is a single-user knowledge store over the documents a person works with. This file describes the architecture; the wire contract
is `spec/` (JSON schemas, `openapi.yaml`, `mcp-tools.json`, `errors.json`, the DDL, [the source-adapter protocol](../spec/source-adapter.md)),
and the conformance suite in `conformance/` pins the behaviour of the pure functions and the operations. Short notes on individual
rules are in [DECISIONS.md](DECISIONS.md).

## 1. The problem

Knowledge lives in meeting summaries, mail threads, tickets, chat threads and design documents that contradict each other over time.
Search finds a sentence; it does not know whether the sentence is still true, whether a later document replaced it, or who it asks to
do what. TKS keeps what the documents say as rows with their quote and source, and computes "what is true now", "what was known on day
D", "how did it change" and "what do I owe" at query time from those rows.

## 2. Principles

1. **Files are the source of truth; the database is a projection.** The documents (every revision), the manifest, the seed, the
   append-only registry log and the saved model answers rebuild the database to the same logical state (`tks rebuild`, `tks statedump`).
2. **A model runs only at ingest.** The core renders prompts and validates answers; an agent or a configured transport supplies the
   answers. Everything after an accepted answer (validation, reconcile, promotion, folds, retrieval, the review) is deterministic code.
3. **Facts are append-only with content-hash ids.** A fact's id includes its source, so the same claim from two documents is two facts
   (corroboration); a dismissal is an event keyed by the claim, so a re-extraction of the claim is dismissed too.
4. **Truth is computed, never stored.** No row holds "the current owner". The fold decides it per slot when asked; history, items and
   `as_of` reads are read-time computations.
5. **Every decision is data, flagged and reversible.** Human answers and automatic decisions are registry-log events with an envelope
   (`event_id`, `actor`, `decided_at`); an undo appends a revert event. Commitment corrections live in a sidecar with undo files.
6. **Uncertainty is shown.** Contested values are shown with both sides; unconfirmed rows are marked; every answer carries source,
   assertion mode, fidelity and quote.

## 3. Data flow

```
document (file, paste, source adapter)   tks agent add / documents.put  -> documents, document_revisions (a changed text is revision N+1)
  pass 0  chunker (code)                 tks-chunker                    -> chunks with stable ids; a revision reuses unchanged chunks
  pass 1  categorize (model)             one per document
  pass 2  extract (model)                per chunk: facts, commitment records, terms, entities
  pass 3  review (model, optional)       per chunk, by another answerer; adds, corrects, rejects
  links (model, optional)                replaces / part_of / depends_on / related_to between typed objects
  pass 4  reconcile (code)               tks-passes: reconcile, derived facts, owner / stated_by / due post-passes
          apply (code)                   tks-engine: facts | staged facts, commitments, clarifications
          promotion (code)               tks-autopromote, tks-review: staged facts move to facts when their names resolve
read side (code, query time)             fold, history, items, search, entity pages, asks, graph, documents.diff, recall
review (person, a few minutes a day)     review pack -> registry events / commitment corrections -> promotion again
```

Each model step is a **work item** (`tks-tasks`): `tasks.plan` creates them, `tasks.next` leases one (lease id, step token, attempts),
`tasks.submit` validates the answer and either accepts it or returns issue codes with fix instructions (three attempts, then
`needs_attention`). The reviewer of a document must not be the answerer of its extraction. Reconcile runs only for documents whose
inputs changed (`tks-incremental`: an input digest per document).

## 4. Storage

SQLite (`tks-store`, bundled; forward-only numbered migrations). Ids and timestamps are made by the application; every multi-row read
has a total order. Writes go through one facade under the workspace lock. Derived caches outside the database (search index, forms,
mentions, suggestion scores) are keyed by a code digest and never backed up.

| group | what it holds |
|---|---|
| documents | one row per document (id from its external key), every revision's dates and text hash, chunk reuse, which revision a row came from or was withdrawn in |
| knowledge | confirmed facts; staged facts waiting on a name, a type or a check; dismissals; term evidence |
| commitments | actions, decisions, risks, blockers, milestones, events with owner, addressee, stated_by, due, status, quote and project |
| registry | people, services, projects, teams, concepts, their aliases, retypes, external references |
| review | the clarification queue (one row per unknown surface, with suggestions and payoff), its audit |
| automatic decisions | flagged automatic aliases and entities with confidence, rule, evidence and touched rows |
| work | work items, leases, submissions, idempotency keys |

## 5. Ontology, time and the fold

Predicates, signatures and cardinalities are code (`tks-ontology`): `uses`, `owns`, `reports_to`, `member_of`, `status`, `target_date`,
and the relations `replaces`, `part_of`, `depends_on`, `related_to`. The validator rejects unknown qualifiers, wrong signatures and
quotes that are not verbatim. A slot is `(subject, predicate, canonical qualifiers)`.

Every fact carries a **time resolution** (`EXPLICIT_DATE`, `RELATIVE_RESOLVED`, `DEFAULTED_TO_OBSERVED`, `UNKNOWN`) and an **assertion
mode** (`FORWARD_DECISION`, `OBSERVATION`, `BACKGROUND_RESTATEMENT`, `HEDGED`, `CONDITIONAL`, `RETRACTION`). Dates without a year are
resolved by code against the right anchor (`tks-dates`), never by the model.

The fold per slot: only forward decisions and observations can win, an unknown time never wins; candidates are ordered by explicit
supersession edge, then source fidelity (`DESIGN_DOC > RAW_TRANSCRIPT > STT_SUMMARY > DERIVED`), then recency; different values
resolve only with an edge or when the winner succeeds the loser in time, otherwise the answer is `CONTESTED`. Answer shapes:
`RESOLVED`, `CONTESTED`, `DECOMPOSED`, `SET`, `ONLY_EVIDENCE`, `NO_EVIDENCE`.

## 6. Change over time

* **Known-by `as_of`**: a statement is known on day D when the revision that states it is dated on or before D.
* **Slot histories** (`tks-history`): the statements of a slot in time order form episodes (`initial`, `change`, `restated`); views
  `slot`, `slips`, `owners`, `decisions`.
* **Items**: a statement about a part, a phase or a milestone of a plan is a separate item with its own history.
* **Document revisions**: an edited document is revision N+1 of the same id; only changed chunks are asked again; rows the new text
  no longer supports are withdrawn and hidden unless asked for.

## 7. Entities and names

Unknown surfaces open clarifications. A deterministic matcher (`tks-candidates`, `tks-matcher`) suggests known entities with a score
band; nothing binds on a suggestion alone. Names are decided by the person (the daily review), by auto-promotion from definitions in
documents, by backlog rules for plural and spacing variants, and by identity anchors (`tks-anchors`: logins in mailboxes, numbered
work items, ticket ids, chat channels, configured service names, defined acronyms, plus the site profile's patterns). Each decision is
flagged and reversible.

## 8. Commitments and asks

Commitment records come from the extraction with owner, subject, due, status and quote. Code adds who stated the record and when, the
owner from a correspondence block's author, the addressee (who a mail or ticket asks) and due days. Generic repairs of stored rows
(duplicates, stale rows, noise) live in a reversible sidecar (`tks-commitment-fix`). `asks` (`tks-asks`) is the daily list of what
other people asked the owner to do, grouped so the copies and progress notes of one ask are one row, the newest record deciding its
status, banded overdue / due soon / upcoming / undated. An ask whose item states a deadline with a consequence ("confirm within 7
days, after which it is reassigned to ...") is due on that deadline (counted from the item's creation) and says to whom and when it
escalates; a later message that reports the escalation marks it escalated (D47). Who asked is the writer of the sentence, else the
sender of its message or item (D46).

## 9. The bounded review

The daily review (`tks-review`, `tks-triage`) is one list across kinds: registry questions and commitment corrections. Only items
whose answer changes something the owner reads are admitted (their asks, the current value of a slot of a known entity, the owner of
an open record, the top of an entity page), at most 20 a day. Promotion after an answer goes through the promotion gate: a staged
fact is confirmed only if it passes the checks a fresh statement would.

## 10. Surfaces

One operation dispatcher (`tks-l1`, the `<group>.<verb>` operations of the spec) under every surface: the HTTP server (`tks-http`,
loopback only unless a token is configured), the MCP server (`tks-mcp`, stdio; a daily catalogue of task-shaped tools, `--tools all`
for every operation), the SDK (`tks-sdk`) and the command line (`tks-cli`). `tks recall` (`tks-recall`) answers a question in words
with cited rows.

## 11. The agent and the daily run

`tks agent` (`tks-agent`) calls the core only through the contract: `add`, `next` / `answer` (an agent session acts as the model),
`run` / `drain` (a configured model transport: command, HTTP, file queue), `review`. `tks daily` is the unattended ingest: a run lock
with stale takeover and resume, a verified backup, candidates per configured source (the drop folder or a source adapter), the
agent's take / drop (an automated item is judged by one rule: kept when it is addressed to the owner with an instruction, D47), `add`, the model steps, a closing backup, pull marks only for sources handled completely, a digest of at most 15
lines (its "Act on" leads with asks that escalate soon or were escalated, D47), and a recall check through the MCP server. Its procedure is [sop/daily.md](sop/daily.md).

## 12. Extension points

| point | where | what a deployment supplies |
|---|---|---|
| model transport | `tks-agent.toml` `[transport]` | a command, an HTTP endpoint or a file queue that answers prompts |
| sources | `config/pull_sources.json` `sources` | source adapters ([protocol](../spec/source-adapter.md)) and drop folders |
| MCP read policy | `tks pull mcp-read --policy FILE` / `TKS_MCP_POLICY` | the servers, tools and read actions an adapter may call |
| exclusions | `config/excludes.toml` ([spec/pull-config.md](../spec/pull-config.md)) | keys, ids, phrases, subjects, topics and secret patterns never ingested |
| site profile | `TKS_SITE` (`tks-site`, [spec/site-profile.md](../spec/site-profile.md)) | mail domains, document-tool and ticket-system names, ticket-id and record words, away, artifact and ticket-field words, meeting-bridge hosts, identifier shapes, anchor patterns, queue kind, machine-author label |
| pre-run check | the daily procedure's `guard` | a command that exits 0 when the sources' credentials are valid |
| workspace policies | `workspace.json` `policies` | owner, roles, review size, pass settings |
