# The TKS MCP tools (`tks mcp`)

`tks mcp --workspace DIR [--read-only] [--tools PROFILE]` serves the workspace over MCP: JSON-RPC 2.0 on stdio, one JSON object per
line in each direction. The server is the Rust crate `tks-mcp` (`rust/crates/tks-mcp`); `tks mcp` (`rust/crates/tks-cli/src/mcp.rs`)
opens the workspace lazily: `initialize`, `ping` and `tools/list` answer before the database is touched, reads use a read-only open
until the session's first write. There is no authentication on stdio; the process that starts the server owns it. Open the workspace
`--read-only` for an agent that must not write (its writing tools are then refused).

Schemas (draft 2020-12) for everything on this page:

| what | schema |
|---|---|
| `initialize` answer | `mcp/jsonrpc/initialize.result.schema.json` |
| `tools/list` answer | `mcp/jsonrpc/tools-list.result.schema.json` |
| `tools/call` answer | `mcp/jsonrpc/tools-call.result.schema.json` |
| any refusal | `mcp/jsonrpc/error.schema.json` |
| a tool's arguments | `mcp/tools/<tool>.input.schema.json` (`<tool>.legacy.input` for the legacy variant of a name) |
| a tool's `structuredContent` | `mcp/tools/<tool>.output.schema.json` (`tks_recall.full.output`, `tks_search.full.output` for `full: true`) |

## Profiles (`--tools`)

`--tools` takes one of `daily`, `owner`, `full`, `spec`, `legacy`, `all` (`CATALOGUES`, `tks-mcp/src/catalogue.rs`). Without
`--tools` the server uses **`daily`**. Any other name stops `tks mcp` with `unknown catalogue "<name>": one of daily, owner, full, spec, legacy, all`
(exit 2; the conformance adapter gives the same message, `tks_mcp::unknown_catalogue`).

The task-shaped tools form one family with three profiles. Every tool is listed byte for byte the same in each profile that has it;
only the set of tools and the `initialize` instructions differ.

| profile | tools | for |
|---|---|---|
| `daily` (default) | 8: `tks_recall`, `tks_search`, `tks_entity`, `tks_doc_diff`, `tks_commitments`, `tks_my_asks`, `tks_documents`, `tks_document` | an agent that answers questions |
| `owner` | 15: `daily` + `tks_query`, `tks_add_document`, `tks_review_next`, `tks_review_answer`, `tks_dismiss`, `tks_events`, `tks_undo` | the workspace owner: add documents, answer review questions, correct and undo |
| `full` | 22: `owner` + `tks_ask`, `tks_entities`, `tks_timeline`, `tks_history`, `tks_neighbours`, `tks_path`, `tks_stats` | every task-shaped tool (the reference implementation's `daily` catalogue plus `tks_recall`) |
| `spec` | 50: one tool per operation of `spec/mcp-tools.json` the dispatcher serves (42, named `tks_<group>_<verb>`), then `tks_poc_<verb>` for the 8 `poc.*` operations | clients written against the spec |
| `legacy` | 17 proof-of-concept tools: `tks_ask`, `tks_query`, `tks_search`, `tks_documents`, `tks_commitments`, `tks_entity`, `tks_entities`, `tks_timeline`, `tks_neighbours`, `tks_path`, `tks_ingest`, `tks_apply`, `tks_pending`, `tks_resolve`, `tks_correct`, `tks_harvest`, `tks_stats` | old clients |
| `all` | 67: `spec` then `legacy` | tests |

The order of `tools/list` is the order of the table (for `full`: `tks_recall`, `tks_ask`, `tks_query`, `tks_search`, `tks_entity`,
`tks_entities`, `tks_timeline`, `tks_history`, `tks_doc_diff`, `tks_neighbours`, `tks_path`, `tks_commitments`, `tks_my_asks`,
`tks_documents`, `tks_document`, `tks_add_document`, `tks_review_next`, `tks_review_answer`, `tks_dismiss`, `tks_events`, `tks_undo`,
`tks_stats`; `daily` and `owner` keep that order).

A call to a tool the profile does not list is refused like any unknown tool.

### How the schemas are made
- daily / owner / full: each tool is one L1 operation. Its input schema is the spec's request schema of that operation
  (`spec/mcp-tools.json`), cut to the keys the tool exposes and the operation takes (`OPS` in `tks-l1/src/ops.rs`), every `$ref`
  inlined, nested descriptions dropped, `actor` removed, and `idempotency_key` made optional. `tks_recall`'s schema and the `full`
  flag of `tks_search` are written in `catalogue.rs`. All of these schemas are closed (`additionalProperties: false`).
- spec: the spec request schema cut to the operation's keys, the id classes (`EntityId`, `DocId`, ...) widened to strings of 1 to 300
  characters, `$defs` kept. `tks_poc_*` schemas name the operation's keys with any value. Spec tools require `idempotency_key` on a
  write (no key is derived).
- legacy: `rust/crates/tks-mcp/data/legacy-tools.json`, unchanged. These schemas do not say `additionalProperties`, so unknown
  arguments are accepted and passed on. Eleven legacy names are also daily-family names with a different schema; their schemas are the
  `<tool>.legacy.input` variants. `tks_ask` drops `qualifiers`; `tks_query` adds `limit: 50` and `include: "doc"` unless given.
- MCP-1: some clients refuse a tool whose input schema has `oneOf`, `anyOf`, `allOf` or `not` at the top level. `tools/list` therefore
  folds a top-level combinator into one property list and appends the rule to the description (`tks_entity`: "Give exactly one of:
  `entity_id` or `surface`."). Calls are still checked against the unfolded schema, which is the one in `tks_entity.input.schema.json`.

### Answering guidance (`initialize.instructions`)
One text per profile: `daily` (the answerer tools only), `owner` (adds the review sentence), and one shared by `full`, `spec`, `legacy`
and `all` (names `tks_ask`, `tks_history`, `tks_timeline`). Each text names only tools its profile lists. The three texts are the
`enum` of `initialize.result.schema.json`.

## Protocol

| method | answer |
|---|---|
| `initialize` | `protocolVersion`: the client's when it is one of `2025-06-18`, `2025-03-26`, `2024-11-05`, else `2025-06-18`; `capabilities: {"tools": {"listChanged": false}}`; `serverInfo: {"name": "tks", "version": "0.7.0"}`; `instructions` |
| `ping` | `{}` |
| `notifications/...` | no answer |
| `tools/list` | `{"tools": [...]}`: `name`, `description`, `inputSchema`, `annotations`. No `outputSchema`, no paging |
| `tools/call` | see below |
| anything else | error -32601 `unknown method '<name>'` |

**Annotations (D29).** Every tool of every catalogue states all 4 MCP hints, false ones included: `readOnlyHint`, `destructiveHint`,
`idempotentHint`, `openWorldHint` (a client applies the MCP default to an absent hint: a write then reads as destructive and every
tool as open-world). A tool of an operation of `spec/mcp-tools.json` (daily family, spec and legacy tools alike) states them as that
entry does; `tks_recall` and `tks_poc_*` state them from the dispatcher's table (read-only when not mutating, destructive only for
`poc.prune_idempotency`, idempotent, never open-world). `tks_mcp::hints(operation)`.

Without `initialize` the newest protocol applies.

### Request lines
Every line gets exactly one answer, in order, except a blank line and a notification (`notifications/...`), which get none (D28):

| line | answer |
|---|---|
| not UTF-8, or not one JSON value (`{"id": 1`, prose, single quotes, trailing text) | error -32700 `parse error: ...`, `id` null |
| a JSON value that is not an object (a number, a string, `true`, `null`, an array) | error -32600 `invalid request: ...`, `id` null |
| a batch (a JSON array, empty or not) | error -32600 `invalid request: batches are not supported; ...`, `id` null: send one object per line |
| an object without a string `method` (missing, null, a number, an array) | error -32600 `invalid request: ...`, the object's `id` (null when it has none) |
| more than 2 MiB (2,097,152 bytes, without the newline) | error -32000 `TOO_LARGE: a request line is limited to 2097152 bytes (2 MiB); this line has <n>`, `data` the Error envelope with `code: "TOO_LARGE"`, `id` null |

The 2 MiB limit is the L1 `limits.request_bytes` (`workspace.describe`) and the HTTP request body limit (docs/api.md), as
`tks_mcp::MAX_LINE_BYTES`. The server reads an oversized line through to its newline without keeping it (memory stays bounded by the
limit) and then serves the next line. -32700 and -32600 carry no `data`. A line may end in `\r\n`; the last line needs no newline.

### `tools/call`
`params.name` is the tool, `params.arguments` its arguments (missing, null or empty: `{}`).

At protocol `2025-06-18` the result is `{"content": [{"type": "text", "text": ...}], "structuredContent": {...}}`:
- `structuredContent` is the operation result unchanged, except for `tks_recall` (its row index; with `full: true` the page itself),
  the daily-family `tks_search` (lean rows unless `full: true`) and the legacy `tks_ingest` (`prompt` replaced by `prompt_chars`). It is
  left out when the result is not a JSON object.
- the text block is a short rendering of the result, at most 2000 characters; for a writing tool the compact JSON of the result, cut to
  2000; for `tks_recall` its own rendering, cut at 12,000 bytes (the recall page's byte budget, `tks_recall::PAGE_BYTES`; the cut is at a
  character boundary and the `…` is inside the 12,000); for a lean `tks_search` its rendering, cut at 8000 characters. A cut text ends
  with `…`.

A client that negotiated `2025-03-26` or `2024-11-05` gets `{"content": [{"type": "text", "text": <the whole result as JSON, indent
1>]}` and no `structuredContent`; that text is not cut.

`isError` is never set. A failed call is a JSON-RPC error.

### Writes and idempotency
A writing tool of the daily family or of legacy (`tks_add_document`, `tks_review_answer`, `tks_dismiss`, `tks_undo`, `tks_ingest`,
`tks_apply`, `tks_resolve`, `tks_correct`) called without `idempotency_key` gets `mcp-` + the first 40 hex digits of the SHA-256 of
`[tool, arguments]` (sorted keys, the key itself excluded). The same call twice is therefore one write; the second answer has
`receipt.replayed: true`. A keyed write answers a `receipt`: `idempotency_key`, `replayed`, `audit_id` (`aud_` + 16 hex), `at`.

### Errors

| JSON-RPC code | when | `message` | `data` |
|---|---|---|---|
| -32602 | unknown tool; `arguments` not an object; arguments the input schema refuses; an operation refusing the request as `INVALID_REQUEST` | `INVALID_REQUEST: <message>` | the Error envelope, `code: "INVALID_REQUEST"` |
| -32000 | any other operation error (`NOT_FOUND`, `READ_ONLY`, `IDEMPOTENCY_MISMATCH`, `UNDO_BLOCKED`, ...) | `<CODE>: <message>` | the Error envelope |
| -32601 | unknown method | `unknown method '<name>'` | none |
| -32700 | a line that is not UTF-8 or does not parse (see Request lines) | `parse error: ...` | none |
| -32600 | a JSON value that is not an object (a batch array included); an object without a string `method` | `invalid request: ...` | none |
| -32000 | a request line over 2 MiB | `TOO_LARGE: ...` | the Error envelope, `code: "TOO_LARGE"` |

The Error envelope always has the seven keys `code`, `message` (at most 500 characters), `retryable`, `retry_after_seconds`, `issues`,
`docs`, `details` (null when empty). A schema refusal:
- message `<tool>: arguments do not match the input schema: <first issue>`;
- `issues`: up to 20 entries `{path, code: "SCHEMA_VIOLATION", severity: "error", message (at most 300 characters), fix: null}`;
- `details: {"tool": <name>}`;
- UA-1: when an argument is not one the tool takes, the message adds `; <tool> accepts: a, b, c` (or `; <tool> takes no arguments`)
  and, per unknown key that other tools of the profile take, `; '<key>' is an argument of <tools>`; `details` adds `accepted` (the tool's
  argument names) and `elsewhere` (per unknown key, the tools that take it).

An unknown tool: message `unknown tool '<name>'`, `details: {"tool": <name>}`, no issues.

### Limits
- Input: none in the server itself (no line or argument size limit); the schemas bound each argument (string lengths, list sizes,
  integer ranges). The spec's `limits.max_input_chars` / `max_result_chars` are not enforced.
- Output: the text block caps above; `structuredContent` is not cut by the server. The operations bound their own results:
  `tks_recall` pages at about 12 KB and 30 to 40 rows, `tks_entity` cuts a page at 18 KB unless `limits` lifts it, list tools take
  `limit` / `offset` or a cursor.

## The tools (daily, owner, full)

Each paragraph: purpose, arguments (required in **bold**), `structuredContent`. All are read-only unless marked *writes*.

**`tks_recall`** (daily, owner, full). Start here for a question in words: it runs the searches an answer needs and returns one page of
cited rows. Arguments: **`question`** (1 to 1000 characters), `as_of` (YYYY-MM-DD: only documents up to then), `limit` (1 to 40; a
value under 30 is raised to 30), `full` (boolean), `cursor` (the previous page's `page.next_cursor`, same question, as_of and limit).
Output (`tks_recall.output`): `question`, `as_of`, `page` (`rows`, `limit`, `more`, `cut`, and `number`, `remaining`, `next_cursor`
`p<N>.<offset>.<8 hex>`, `asked` when they apply), `answer` (slot rows), `groups` (per document: `doc_id`, `date`, `rows`), `also`
(documents that did not fit: `doc_id`, `date`, `rows`). Rows hold `kind` and ids, dates, `status`, `flags` and `later`; the claims and
quotes are in the text block. With `full: true` (`tks_recall.full.output`) the page itself: groups with `title` and `summary`, rows with
`claim`, `quote` and the other fields, plus `related` text when the workspace has it.

**`tks_search`** (daily, owner, full). Ranked word search over facts, staged facts, commitments and document titles; `"quoted"` is a
phrase, `-word` excludes. Arguments: **`text`**, `kind` (fact, staged, commitment, document), `since`, `until`, `doc`, `owner`,
`stated_by`, `status`, `predicate`, `limit`, `offset`, `compact`, `full`. Output (`tks_search.output`, lean): `query`, `total`,
`offset`, `truncated`, `next_offset` (when truncated), `relaxed` (when not every word matched), `text_fallback` (rows taken from
document text, first page only), `rows` (`kind`, `id`, `doc_id`, `date`, `text`, `flags`, and `event_date`, `record_kind`, `status`,
`due`, `subject`, `predicate`, `object`, `stated_by`, `owner`, `quote`, `also`, ... when set) and `docs` (doc id to title). With `full: true`
(`tks_search.full.output`): the `facts.search` result (`query`, `parsed`, `match`, `relaxed`, `total`, `total_complete`,
`limit_applied`, `offset`, `truncated`, `rows`, `index`).
Paging: pass `next_offset` as `offset` until a page has none. `next_offset` is `offset` + the page's rows - `text_fallback`: the
`text_fallback` rows (lines of document text for an identifier no row holds) come ahead of the search rows on the page at offset 0
only and are not in the search's offset space. Every search row is then on exactly one page, in the search's ranked order (ties
broken by kind, then id); the first page's `total` counts the `text_fallback` rows too.

**`tks_entity`** (daily, owner, full). The page of one entity, or for a phrase that is no entity its topic page. Arguments: exactly one
of **`entity_id`** or **`surface`**; `as_of`, `include_unconfirmed`, `compact`, `doc`, `revision`, `limits` (per-section caps:
`relations`, `actions`, `stale`, `decisions`, `risks`, `timeline`, `documents`, `related`, `rows_per_doc` 1 to 200, `bytes` 1000 to
10000000). Output (`tks_entity.output`), one of: the entity page (`entity`, `resolution`, `fact_counts`, `decisions`, `relations`,
`actions`, `actions_possibly_stale`, `actions_as_of`, `decision_records`, `risks`, `timeline`, `documents`, `related`, `counts`,
`doc_titles`, `truncated`); the surface page (`page: "surface"`, `surface`, `entity: null`, `resolution`, `variants`, `candidates`,
`documents`, `counts`, `truncated`); a provisional page; or, with `doc` and `revision`, the revision page (`page: "revision"`,
`query`, `entity`, `doc_id`, `current_revision`, `as_of`, `document_revision`).

**`tks_doc_diff`** (daily, owner, full). What changed between two versions of a document. Arguments: **`doc_id`**, `from_rev` (default
`to_rev - 1`), `to_rev` (default the current version), `include_rows`, `max_sections`, `offset`. Output: `doc_id`, `external_key`,
`current_revision`, `older`, `newer`, `text` (changed lines by section), and `rows` (facts and records added, withdrawn or changed) when
`include_rows` is set.

**`tks_commitments`** (daily, owner, full). Actions, decisions, risks and milestones with filters. Arguments: `text`, `kind`, `status`,
`owner`, `for_person`, `subject`, `due_after`, `due_before`, `overdue` (needs `as_of`), `as_of`, `since`, `until`, `doc`, `order`,
`group_by`, `limit`, `offset`, `compact`. Output: `commitments` (rows), `groups` (counts when `group_by` is given; the rows are then
empty), `total`, `limit_applied`, `offset`, `truncated`, `next_cursor`, `counts`, `order`.

**`tks_my_asks`** (daily, owner, full). What people asked the reader to do that is still open, most urgent first. Arguments: `person`
(default the workspace owner), `as_of` (default today), `include_done`, `include_stale`, `include_own` (default true),
`include_involved`, `include_lapsed`, `include_waiting`, `text`, `limit`, `cursor` (the previous `next_cursor`), `max_bytes`. Output:
`person`, `as_of`, `asks`, `counts` (per band), `total`, `collapsed`, `truncated`, `next_cursor`, `offset`, `own`, `listed`, and
`overdue_older` when set.

**`tks_documents`** (daily, owner, full). Find documents by title words, date range or kind. Arguments: `title`, `date_from`,
`date_to`, `kind`, `possible_hr`, `limit`, `offset`. Output: `items`, `total`, `limit_applied`, `offset`, `truncated`, `next_cursor`.

**`tks_document`** (daily, owner, full). One document's metadata, and its text with `include_text`. Arguments: **`doc_id`**,
`include_text`, `revision`. Output: `document`, `revision`, `text` (null without `include_text`), `chunks` (always null through MCP).

**`tks_query`** (owner, full). Everything known about an entity, surface or phrase. Arguments: **`text`**, `predicate`, `doc`,
`include_unconfirmed`, `limit`, `compact`. Output: `query`, `predicate`, `include_unconfirmed`, `include_weak`, `entities`, `facts`
(rows with `claim_key`, which `tks_dismiss` takes), `commitments`, `counts`, `truncated`, and `slot_values` when set.

**`tks_add_document`** (owner, full; *writes*). Add or revise a document; extraction runs later; the same text again is a no-op.
Arguments: **`external_key`**, **`text`**, **`fidelity`** (`DESIGN_DOC`, `RAW_TRANSCRIPT`, `STT_SUMMARY`, `DERIVED`), **`date`**,
`title`, `flags`, `idempotency_key`. Output: `document`, `created`, `revision_changed`, `chunks`, `receipt`, and `revision_diff` for a
revision.

**`tks_review_next`** (owner, full). The clarification questions worth answering now, with evidence and choices. Arguments: `kind`
(a group kind `person`, `service`, `project`, `team`, `concept`, `unknown`, `any`; `commitment`: the commitment corrections; `all`: one
review across kinds, ranked by payoff), `limit`, `offset`. Output: `questions` and `index` (the entries `tks_review_answer` takes).

**`tks_review_answer`** (owner, full; *writes* unless `dry_run`). Answer review questions. Arguments: **`index`** (entries from
`tks_review_next`), **`answers`** (`{id, choice, other}`), `dry_run`, `idempotency_key`. Output: `applied`, `skipped`, `unanswered`,
`errors`, `facts_promoted`, `owners_bound`, and `receipt` (not on a dry run).

**`tks_dismiss`** (owner, full; *writes*). Mark a claim wrong by its `claim_key`; later extractions of it stay dismissed. Arguments:
**`claim_key`**, **`reason`**, `idempotency_key`. Output: `dismissed` (the claim key), `receipt`.

**`tks_events`** (owner, full). The registry decisions with their event ids, newest first. Arguments: `status` (event kind),
`entity_id`, `limit`, `offset`. Output: `events`, `total`, `next_offset`.

**`tks_undo`** (owner, full; *writes*). Undo one registry decision by event id. Arguments: **`event_id`** (`^[a-z][a-z0-9]*-[0-9a-f]{1,64}$`),
`idempotency_key`. Output: `undone` and `receipt`, plus what the undo of that kind reports (`event_id`, `audit_id`, `message`,
`revert_id`, `restored`, `event_ids`, `rebind_needed`, ...).

**`tks_ask`** (full). The folded answer for one slot with the quote behind each value. Arguments: **`subject`**, **`predicate`**
(`uses`, `owns`, `reports_to`, `member_of`, `status`, `target_date`, `replaces`, `part_of`, `depends_on`, `related_to`), `as_of`,
`via_object`, `include_unconfirmed`, `compact`, `doc`, `revision`. Output: `status`, `slot`, `confirmed`, `subject_resolution`, and
per status `answer` / `as_of` / `why` (resolved), `sides` (contested), `evidence`, `members`, `candidates`, `values`, ...

**`tks_entities`** (full). Find entities by name, alias, login or a likely variant. Arguments: **`text`**, `types`, `limit`. Output:
`query`, `matches`, and `provisional` when the workspace has provisional entities.

**`tks_timeline`** (full). How a thing changed. Arguments: **`text`**, `docs`, `per_doc`, `since`, `until`, `compact`, `as_of`. Output:
`query`, `entity`, `headline`, `values`, `documents`, `counts`, `truncated`, and `as_of`, `history` when set.

**`tks_history`** (full). Change over time. Arguments: `view` (`slot`, `slips`, `owners`, `decisions`), `text`, `predicate`, `as_of`,
`since`, `until`, `doc`, `revision`, `only_changed`, `limit`, `offset`. Output by view: slot (`subject`, `predicate`, `as_of`,
`current`, `episodes`, `counts`, `total`, `offset`, `truncated`; `view: "slot"`), slips and owners (`view` `slips` or `owners`,
`changes`, ...), decisions (`view: "decisions"`, `decisions`, ...).

**`tks_neighbours`** (full). What an entity is connected to, every edge with its quotes. Arguments: **`entity`**, `depth`, `kinds`,
`include_staged`, `mentions`, `as_of`, `max_nodes`. Output: `entity`, `depth`, `nodes`, `edges`, `counts`, `truncated`, and
`resolution`, `as_of`.

**`tks_path`** (full). How two entities are related. Arguments: **`source`**, **`target`**, `max_hops`, `k`, `include_staged`,
`mentions`, `as_of`. Output: `source`, `target`, `max_hops`, `status`, `tier`, `paths`, and `resolution`, `as_of`.

**`tks_stats`** (full). Counts. No arguments. Output: `facts`, `staged`, `entities`, `pending`, `contested` (integers).

## spec, legacy, all
These catalogues reproduce the reference implementation and are meant for tests and old clients.

- `spec` lists the 42 tools of `spec/mcp-tools.json` whose operation the dispatcher has (`OPS`), in the spec's order, each with the
  spec's name, description and annotations and the cut request schema, then the 8 `tks_poc_*` tools. The other 21 spec tools
  (`tks_workspace_create`, `tks_workspace_open`, `tks_workspace_migrate`, `tks_workspace_verify`, `tks_workspace_export`,
  `tks_workspace_import`, `tks_documents_delete`, `tks_tasks_redo`, `tks_tasks_stale_guide`, `tks_facts_describe`,
  `tks_commitments_report`, `tks_entities_create`, `tks_entities_alias`, `tks_entities_merge_suggest`, `tks_clarifications_answer`,
  `tks_clarifications_stats`, `tks_clarifications_stale`, `tks_auto_log`, `tks_auto_review`, `tks_eval_score`, `tks_audit_tail`) are not
  listed. Results are the operation results; the spec's `outputSchema` of each tool is not sent and differs from what the code
  returns in many places (see `notes/mcp-mismatches.md`).
- `legacy` lists the 17 proof-of-concept tools (input schemas `schemas/mcp/tools/<tool>.input` for the 6 legacy-only names,
  `<tool>.legacy.input` for the 11 shared names). Results are the operation results unchanged (`tks_search` returns the full
  `facts.search` result, `tks_search.full.output`), except `tks_ingest`, whose `prompt` becomes `prompt_chars`.
- `all` is `spec` followed by `legacy`.
