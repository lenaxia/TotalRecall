# The Level-1 API: operations, HTTP transport, idempotency, errors

Level 1 is one function: `call(operation, request) -> result | error`. `operation` is `<group>.<verb>` (`documents.put`), `request`
a JSON object, `result` a JSON object, `error` the error envelope. The Rust dispatcher (`tks_l1::Dispatcher::call`,
`rust/crates/tks-l1/src/ops.rs`) implements it; the HTTP server (`tks-http`), the MCP tools and the SDK (`tks-sdk`: in-process
`Tks` and HTTP `Client`, both implementing `tks_sdk::Api`) are transports over it and add nothing to the request or the result.

Schemas (JSON Schema 2020-12) are in `schemas/api/`:

| file | what |
|---|---|
| `common.schema.json` | shared definitions (key types, dates, cursor, idempotency key, receipt, document, error codes); a library |
| `error.schema.json` | the error envelope |
| `ops/<op>.request.schema.json` | the request of each of the 50 operations: exactly the keys the dispatcher accepts |
| `ops/<op>.response.schema.json` | the result of each operation |
| `http/reply.schema.json` | one HTTP answer (status, content type, Retry-After, body) as the conformance case `http.exchange` records it |

## 1. Transport (HTTP)

`rust/crates/tks-http/src/server.rs`. The server answers HTTP/1.1 with keep-alive, one thread per connection (at most 256; more are
answered `RATE_LIMITED` 429 with `Retry-After: 1` and closed). The checks run in this order:

1. `GET /healthz` answers `200 {"ok": true}` without authentication. Every other method is `INVALID_REQUEST` (400): every operation
   is `POST /v1/<group>.<verb>` (a query string is ignored).
2. A peer that is not loopback is `UNAUTHENTICATED` (401) unless the server was started with `allow_non_loopback`.
3. With a bearer token configured, a missing or wrong `Authorization: Bearer <token>` is `UNAUTHENTICATED` (constant-time compare; the
   token is never echoed or logged).
4. Host rule (DNS-rebinding protection): a server WITHOUT a token answers only requests whose `Host` header is a loopback name
   (`localhost`, `127.x.y.z`, `[::1]`, with or without a port); any other Host is `FORBIDDEN` (403). A request without a Host header
   passes.
5. Rate limit (off by default): more than `rate_limit_per_minute` requests from one address in 60 s is `RATE_LIMITED` (429,
   `Retry-After: 5`).
6. A path outside `/v1/` is `NOT_FOUND` (404). An unknown operation under `/v1/` reaches the dispatcher and is `UNSUPPORTED` (501,
   `details.operation`).
7. Body: `Content-Length` is required when there is a body; `Transfer-Encoding` (chunked) is refused (`INVALID_REQUEST`, connection
   closed); a declared length over 2 MiB (2,097,152 bytes) is `TOO_LARGE` (413) before anything is parsed (the body is read and
   dropped, up to 16 MiB, so the client can read the answer); a body that does not arrive within the read timeout (10 s) is
   `INVALID_REQUEST`. The head is limited to 32 KiB.
8. `Content-Type`, when present on a non-empty body, must be JSON (`application/json`, any `application/*+json`, parameters allowed),
   else `INVALID_REQUEST`.
9. Strict JSON (`rules::parse_strict_json`): an empty or whitespace-only body is `{}`; not UTF-8, a byte-order mark, `NaN` /
   `Infinity`, a number beyond the float range, an unpaired surrogate escape, trailing text, or nesting deeper than 127 is
   `JSON_PARSE` (422); an object that names a key twice is `INVALID_REQUEST` with `details.path` = the key. The JSON value `null` is
   accepted and means `{}`; any other non-object is `INVALID_REQUEST` ("the request must be a JSON object").
10. The operation runs. 200 with the result object, or the error envelope with the status of its code (section 5). A result whose
    serialisation exceeds 4 MiB is replaced by `TOO_LARGE` (413).

Every reply has `Content-Type: application/json; charset=utf-8`, `Cache-Control: no-store`, `Server: tks`, a `Date`, no CORS header,
and `Retry-After: <seconds>` when the envelope's `retry_after_seconds` is > 0. The body is never wrapped: success is the L1 result,
failure the L1 envelope (`http/reply.schema.json`). The server refuses to START on a non-loopback address unless both
`allow_non_loopback` and a token are given; there is no TLS (terminate it in front).

The store is used from one thread (`tks-http/src/owner.rs`, `Owner`): calls queue in arrival order. With a call deadline, a call that
waited too long gets `INTERNAL` (retryable, `retry_after_seconds` 1) and is skipped if it had not started; one that had started runs
to completion, and a retry with the same idempotency key replays its result. A panic inside a call is `INTERNAL`.

The SDK client (`tks-sdk/src/client.rs`) speaks only `http://HOST:PORT`, sends the token as `Authorization: Bearer`, and reports a
failure below the contract (connection refused, timeout, a body that is not JSON, an answer over 8 MiB) as code `TRANSPORT`
(retryable; not in the registry, never sent by a server): retry with the SAME idempotency key.

## 2. Requests

Rules of the dispatcher (`call_on`, ops.rs), in order:

1. An operation not in the OPS table is `UNSUPPORTED` with `details.operation`.
2. The request must be an object (`null` = `{}`).
3. Unknown keys: every key must be a required or optional key of the operation, or `idempotency_key` / `actor` on a mutating one.
   Otherwise `INVALID_REQUEST`, `details.path` = the first unknown key (sorted), `details.unknown` = all of them. So `idempotency_key`
   sent to a read-only operation is refused.
4. A required key that is absent OR null is `INVALID_REQUEST` (`missing required key "k"`, `details.path`).
   Then the request rules every operation shares (`tks-l1/src/rules.rs`, D25/D26): every null value is dropped (null is the same
   as leaving the key out, for every key of every operation), `limit` is checked (below), and `actor` becomes an `ActorRef`.
5. A mutating operation without `idempotency_key` is `INVALID_REQUEST` (when `Dispatcher.require_keys` is on: the default of
   `tks_sdk::OpenOptions`; the conformance harness turns it off and adds keys itself). A key that is not 8..128 characters of `[A-Za-z0-9._:-]` is `INVALID_REQUEST`.
6. A mutating operation on a read-only workspace is `READ_ONLY` (403).
7. The handler checks the types and values of its keys (the request schemas carry them, with `x-source`).

Every refusal names the offending key in `details.path` (`limit`, `date_from`, `actor.id` for a nested key), whichever layer
refused it: the dispatcher, a handler, the HTTP duplicate-key check or an MCP tool's input schema. The same request is refused with
the same code and `details.path` through the dispatcher, HTTP, MCP and the SDK (class test `class_every_refusal_names_its_key_the_same_way`).

**null.** An optional key sent as `null` is the same as leaving it out, everywhere (`documents.get` `revision: null` is the current
revision, `registry.events` `limit: null` the default, `facts.query` `include: null` the default `doc`: bare rows are `include: ""`).
The MCP tools drop null arguments the same way before their input schema.

**limit (one rule).** On every operation that takes `limit`, it is an integer from 1 to the operation's maximum: 50 for
`entities.search`, 500 for `facts.history`, 200 for `documents.list`, `facts.query`, `facts.search`, `commitments.query`,
`commitments.asks`, `clarifications.queue`, `clarifications.pack` and `registry.events`. Absent (or null) is the operation's default.
0, a negative number, a number above the maximum, a fraction, a boolean and a string are all `INVALID_REQUEST` with `details.path`
`limit` and a `fix` hint; a value is never lowered silently, so a page never holds fewer rows than asked without saying why. (The
MCP tool schemas already carried these maxima; the dispatcher used to lower a larger value to the maximum on most operations and
refuse it on two.)

**actor.** Every mutating operation takes `actor`, an `ActorRef`: `{"id": ..., "kind"?: "human" | "agent" | "script" | "system",
"on_behalf_of"?: ...}` (id and on_behalf_of 1..128 characters), or the id alone as a string (read as `{"id": ...}`). Any other value
is `INVALID_REQUEST` naming `actor`, `actor.id`, `actor.kind`, `actor.on_behalf_of` or the unknown key `actor.<k>`. The actor is
recorded, never hashed: the receipt names it (section 3), the registry events the call writes carry its id as their `actor` (else
the workspace actor `TKS_ACTOR`, else `local`), `clarifications.apply_pack` and `poc.answer_group` record it as the decision's
actor (else as before), and `tasks.submit` reads its id as who wrote the answer when that is not the lease holder.

How the handlers read values, by the common definitions the schemas use:

| definition | what the code accepts |
|---|---|
| `flag` | any JSON value, read with Python truthiness (`false`, `null`, `0`, `""`, `[]`, `{}` are false). Send a boolean. |
| `bool_or_null` | `true`, `false` or `null`; anything else is refused (the spec-shaped read views) |
| `string` / `string_or_null` | a string (or null); another type is refused |
| `loose_text` | read as text; another type is converted or treated as absent, never refused |
| `any` / `ignored` | never refused; `ignored` keys are accepted and not read (see notes/api-mismatches.md) |
| `limit_1_50` / `limit_1_200` / `limit_1_500` | `limit`: an integer from 1 to 50 / 200 / 500, or null; anything else is refused |
| `limit_clamped` | `facts.timeline` `docs` / `per_doc` (not `limit`): integer >= 1 or null, lowered to the view's bound |
| `offset` | integer >= 0 or null |
| `cursor` | `o<offset>` as returned in `next_cursor`, `""` or null; it wins over `offset` |
| `date_opt` | `YYYY-MM-DD` that is a real date, `""` or null |
| `doc_spec` | a document id or title words, a list of them, or null |
| set (`kind`, `status` of facts.search / commitments.query) | a comma-separated string or a list; values trimmed and case-insensitive, each from the allowed list |

The op table (generated from the OPS table; `?` marks a result key that is not always present; "inferred" results are documented from
the recorded outputs because the engine crate builds them on several paths):

<!-- ops:begin (generated by tools/gen_api.py) -->
| operation | writes | shape | required | optional | result (top-level keys) | errors besides INVALID_REQUEST |
|---|---|---|---|---|---|---|
| `workspace.capabilities` | no | spec | - | - | `spec_version`, `supported_majors`, `storage_schema_version`, `ontology_version`, `implementation`, `operations`, `poc_shaped`, `extensions`, `work_item_kinds`, `limits` | - |
| `workspace.stats` | no | poc | - | - | `facts`, `staged`, `entities`, `pending`, `contested` | - |
| `documents.put` | yes | spec | `external_key`, `text`, `date` | `fidelity`, `title`, `flags`, `doc_id`, `revision` | `document`, `created`, `revision_changed`, `chunks`, `revision_diff`?, `receipt`? | BAD_DATE, DOCUMENT_KEY_CONFLICT, DOCUMENT_TEXT_CONFLICT, IDEMPOTENCY_MISMATCH, READ_ONLY, TOO_LARGE |
| `documents.get` | no | spec | `doc_id` | `include_text`, `include_chunks`, `revision` | `document`, `revision`, `text`, `chunks` | NOT_FOUND |
| `documents.revisions` | no | spec | `doc_id` | `include_text` | `doc_id`, `external_key`, `current_revision`, `revisions`, `flags`? | NOT_FOUND |
| `documents.list` | no | spec | - | `title`, `date_from`, `date_to`, `kind`, `fidelity`, `source_type`, `possible_hr`, `flags_any`, `with_rows`, `state`, `limit`, `cursor`, `offset` | `items`, `total`, `limit_applied`, `offset`, `truncated`, `next_cursor` | - |
| `documents.flag` | yes | spec | `doc_id` | `add`, `remove` | `document`, `receipt`? | IDEMPOTENCY_MISMATCH, NOT_FOUND, READ_ONLY |
| `tasks.plan` | yes | spec | - | `doc_ids`, `kinds`, `priority` | `by_kind`, `created`, `existing`, `receipt`?, `work_item_ids` (inferred) | IDEMPOTENCY_MISMATCH, READ_ONLY |
| `tasks.get` | no | spec | `work_item_id` | `include_prompt` | `work_item` (inferred) | NOT_FOUND |
| `tasks.next` | yes | spec | `worker` | `kinds`, `doc_id`, `doc_ids`, `exclude_doc_ids`, `max_items`, `lease_seconds`, `guide_version`, `reclaim_own` | `empty_reason`, `items`, `receipt`?, `waiting`? (inferred) | IDEMPOTENCY_MISMATCH, READ_ONLY, WORKER_LIMIT |
| `tasks.heartbeat` | yes | spec | `work_item_id`, `lease_id` | `extend_seconds` | `lease`, `receipt`? (inferred) | IDEMPOTENCY_MISMATCH, LEASE_EXPIRED, LEASE_MISMATCH, READ_ONLY |
| `tasks.submit` | yes | spec | `work_item_id`, `lease_id`, `response` | `step_token`, `guide_version` | `accepted`, `attempts_left`, `attempts_used`, `effects`, `issues`, `next_work_item_ids`, `receipt`?, `state`, `warnings`, `work_item_id` (inferred) | IDEMPOTENCY_MISMATCH, LEASE_EXPIRED, LEASE_MISMATCH, READ_ONLY, REVIEWER_NOT_INDEPENDENT, STEP_MISMATCH, STEP_TOKEN_MISMATCH, VALIDATION_FAILED, WORK_ITEM_STATE |
| `tasks.release` | yes | spec | `work_item_id`, `lease_id`, `reason` | `note` | `attempts`, `receipt`?, `state`, `work_item_id` (inferred) | IDEMPOTENCY_MISMATCH, LEASE_EXPIRED, LEASE_MISMATCH, READ_ONLY |
| `tasks.requeue` | yes | spec | `work_item_id` | - | `attempts`, `receipt`?, `state`, `work_item_id` (inferred) | IDEMPOTENCY_MISMATCH, NOT_FOUND, READ_ONLY, WORK_ITEM_STATE |
| `tasks.status` | no | spec | - | `doc_id`, `doc_ids` | `attention`, `documents` (inferred) | NOT_FOUND |
| `tasks.reconcile` | yes | spec | - | `doc_ids`, `derive`, `auto_promote`, `dry_run` | `dry_run`?, `documents`?, `documents_reconciled`, `facts_stored`, `facts_staged`, `records_stored`, `records_merged`, `derived_facts`, `clarifications_opened`, `owners_unverified`, `owners_fixed_by_layout`, `auto_decisions`, `issues`, `complete`, `receipt`? | IDEMPOTENCY_MISMATCH, READ_ONLY, UNSUPPORTED |
| `facts.ask` | no | poc | `subject`, `predicate` | `as_of`, `via_object`, `include_unconfirmed`, `include_weak`, `doc`, `compact`, `include_history`, `revision` | `confirmed`, `corroborated_only`?, `members`?, `removed`?, `slot`, `status`, `subject_resolution`, `unconfirmed`, `values`, `answer`?, `as_of`?, `corroboration`?, `history`?, `single_source`?, `why`?, `related_rows`?, `related_rows_note`?, `evidence`?, `doc_scope`?, `revision_scope`?, `headline`?, `note`? (inferred) | - |
| `facts.query` | no | poc | `text` | `predicate`, `include_unconfirmed`, `include_weak`, `doc`, `limit`, `include`, `compact`, `include_history` | `commitments`, `counts`, `entities`, `facts`, `include_unconfirmed`, `include_weak`, `predicate`, `query`, `slot_values`?, `truncated` (inferred) | - |
| `facts.search` | no | spec | `text` | `kind`, `since`, `until`, `doc`, `owner`, `stated_by`, `status`, `unconfirmed`, `predicate`, `possible_hr`, `match`, `limit`, `offset`, `detail`, `include_weak`, `compact`, `include_history` | `limit_applied`, `match`, `offset`, `parsed`, `query`, `relaxed`, `rows`, `slot_values`?, `total`, `total_complete`, `truncated`, `note`?, `index`? (inferred) | - |
| `commitments.query` | no | spec | - | `text`, `kind`, `status`, `owner`, `stated_by`, `subject`, `for_person`, `unresolved_owner`, `has_owner`, `has_due`, `due_after`, `due_before`, `overdue`, `as_of`, `since`, `until`, `doc_id`, `doc`, `include_unconfirmed`, `include_weak`, `order`, `group_by`, `with_rows`, `limit`, `offset`, `cursor`, `compact`, `include_history` | `commitments`, `counts`, `groups`, `limit_applied`, `next_cursor`, `offset`, `order`, `total`, `truncated` (inferred) | - |
| `commitments.asks` | no | spec | - | `person`, `as_of`, `include_done`, `include_stale`, `include_own`, `include_involved`, `include_lapsed`, `include_waiting`, `text`, `limit`, `cursor`, `max_bytes` | `as_of`, `asks`, `collapsed`, `counts`, `next_cursor`, `offset`, `own`, `person`, `total`, `truncated` (inferred) | - |
| `entities.get` | no | poc | - | `entity_id`, `surface`, `as_of`, `include_unconfirmed`, `limits`, `compact`, `doc`, `revision` | `actions`?, `actions_as_of`?, `actions_possibly_stale`?, `counts`?, `decision_records`?, `decisions`?, `doc_titles`?, `documents`?, `entity`, `fact_counts`?, `related`?, `relations`?, `resolution`?, `risks`?, `timeline`?, `truncated`?, `as_of`?, `current_revision`?, `doc_id`?, `document_revision`?, `now`?, `page`?, `query`?, `candidates`?, `surface`?, `variants`? (inferred) | NOT_FOUND |
| `entities.search` | no | poc | `text` | `types`, `limit`, `include_weak` | `matches`, `query` (inferred) | - |
| `facts.timeline` | no | poc | `text` | `docs`, `per_doc`, `include_unconfirmed`, `since`, `until`, `compact`, `as_of`, `history` | `counts`, `documents`, `entity`, `headline`, `history`?, `query`, `truncated`, `values`, `as_of`? (inferred) | - |
| `facts.history` | no | spec | - | `view`, `text`, `predicate`, `as_of`, `since`, `until`, `doc`, `revision`, `only_changed`, `include_unconfirmed`, `limit`, `offset` | `as_of`, `counts`, `current`?, `episodes`?, `offset`, `predicate`?, `subject`, `total`, `truncated`, `doc_scope`?, `changes`?, `since`?, `until`?, `view`?, `items`?, `decisions`? (inferred) | - |
| `documents.diff` | no | spec | `doc_id` | `from_rev`, `to_rev`, `include_rows`, `max_sections`, `offset` | `current_revision`, `doc_id`, `external_key`, `newer`, `older`, `rows`?, `text` (inferred) | NOT_FOUND |
| `graph.neighbourhood` | no | poc | `entity` | `depth`, `kinds`, `include_staged`, `mentions`, `as_of`, `max_nodes` | `counts`, `depth`, `edges`, `entity`, `nodes`, `truncated`, `as_of`? (inferred) | NOT_FOUND |
| `graph.path` | no | poc | `source`, `target` | `max_hops`, `include_staged`, `mentions`, `k`, `as_of` | `max_hops`, `paths`, `source`, `status`, `target`, `tier` (inferred) | NOT_FOUND |
| `graph.export` | no | poc | - | `format`, `include_staged`, `mentions`, `as_of` | `counts`?, `edges`?, `format`, `nodes`?, `graphml`? (inferred) | - |
| `clarifications.queue` | no | poc | - | `kind`, `min_docs`, `limit`, `offset` | `items`, `next_cursor`, `totals` | - |
| `clarifications.pack` | no | spec | - | `kind`, `min_docs`, `limit`, `offset` | `questions`, `index`, `focus`?, `open`? | - |
| `clarifications.apply_pack` | yes | spec | `index`, `answers` | `dry_run` | `applied`, `skipped`, `unanswered`, `errors`, `facts_promoted`, `owners_bound`, `receipt`? | IDEMPOTENCY_MISMATCH, READ_ONLY |
| `facts.dismiss` | yes | poc | `claim_key`, `reason` | - | `dismissed`, `receipt`? (inferred) | IDEMPOTENCY_MISMATCH, NOT_FOUND, READ_ONLY |
| `facts.restore` | yes | poc | `claim_key` | `reason` | `event_ids`, `receipt`?, `restored`, `revert_id` (inferred) | IDEMPOTENCY_MISMATCH, NOT_FOUND, READ_ONLY |
| `entities.retype` | yes | poc | `entity_id`, `new_type` | - | `entity_id`, `new`, `old`, `receipt`? (inferred) | IDEMPOTENCY_MISMATCH, READ_ONLY |
| `clarifications.undo` | yes | poc | - | `decision_id`, `last` | `undone`, `audit_id`?, `receipt`? | IDEMPOTENCY_MISMATCH, NOT_FOUND, READ_ONLY, UNDO_BLOCKED |
| `auto.run` | yes | poc | - | `dry_run`, `doc_ids`, `min_confidence`, `full` | `candidates`, `applied`, `flagged`, `skipped`, `evaluated`, `dry_run`, `reevaluated`, `held`, `scanned_docs`, `changed_docs`, `receipt`? | IDEMPOTENCY_MISMATCH, READ_ONLY |
| `auto.revert` | yes | poc | `decision_id`, `reason` | - | `undone`, `audit_id`, `receipt`? | IDEMPOTENCY_MISMATCH, NOT_FOUND, READ_ONLY, UNDO_BLOCKED |
| `entities.split` | yes | poc | `entity_id`, `new_entity_id`, `name`, `type`, `aliases`, `reason` | `evidence`, `dry_run`, `allow_unspecific` | `event`?, `moved`, `note`?, `rebind_needed`?, `rebound`, `receipt`?, `split_id`?, `created`?, `dry_run`?, `missing`? (inferred) | ENTITY_EXISTS, IDEMPOTENCY_MISMATCH, READ_ONLY |
| `entities.alias_remove` | yes | poc | `entity_id`, `aliases`, `reason` | `dry_run` | `event`, `missing`, `receipt`?, `removal_id`?, `removed`, `unbound`, `dry_run`? (inferred) | IDEMPOTENCY_MISMATCH, READ_ONLY |
| `registry.undo` | yes | poc | `event_id` | `force` | `entity_id`?, `event_id`, `receipt`?, `removal_id`?, `restored`?, `revert_id`?, `undone`, `audit_id`?, `message`?, `deleted`?, `rebind_needed`?, `split_id`? (inferred) | IDEMPOTENCY_MISMATCH, NOT_FOUND, READ_ONLY, UNDO_BLOCKED, UNSUPPORTED |
| `registry.events` | no | poc | - | `status`, `entity_id`, `include_reverted`, `limit`, `offset` | `events`, `next_offset`, `total` (inferred) | - |
| `poc.ingest_doc` | yes | poc | `text`, `source`, `date` | `doc_id`, `doc_type` | `doc_id`, `meta`, `pending`, `prompt`, `receipt`? (inferred) | IDEMPOTENCY_MISMATCH, READ_ONLY |
| `poc.apply_response` | yes | poc | `doc_id`, `response` | - | `doc_id`, `ingested`, `pending`, `receipt`?, `staged` (inferred) | IDEMPOTENCY_MISMATCH, READ_ONLY |
| `poc.pending` | no | poc | - | - | `items` | - |
| `poc.resolve_clarification` | yes | poc | `surface`, `action` | - | `receipt`?, `requeue`, `resolved` (inferred) | IDEMPOTENCY_MISMATCH, READ_ONLY |
| `poc.answer_group` | yes | poc | `members`, `answer` | - | `action`, `entity_id`, `audit_id`, `promoted`, `owners`, `subjects`, `message`, `receipt`? | IDEMPOTENCY_MISMATCH, READ_ONLY |
| `poc.harvest` | no | poc | - | - | `surfaces` | - |
| `poc.prune_idempotency` | yes | poc | - | `days` | `pruned`, `receipt`? | IDEMPOTENCY_MISMATCH, READ_ONLY |
| `poc.promote` | yes | poc | - | - | `promoted`, `rejected`, `still_open`, `held`?, `receipt`? | IDEMPOTENCY_MISMATCH, READ_ONLY |
<!-- ops:end -->

Mutating operations also take `idempotency_key` (required) and `actor` (an `ActorRef` or its id as a string; section 2).

Request rules that span keys: `tasks.next` and `tasks.status` take `doc_id` or `doc_ids`, not both; `entities.get` takes exactly one
of `entity_id` / `surface` (non-empty); `clarifications.undo` takes exactly one of `decision_id` / `last` (1..20); `facts.history`
view `slot` (the default) needs `text`; `commitments.query` `overdue: true` needs `as_of`; `tasks.reconcile` `auto_promote` set to a
falsy value other than null is `UNSUPPORTED` (the workspace policy always runs).

`workspace.capabilities` reports what the server implements: `operations` (spec-shaped), `poc_shaped`, `extensions` (`poc.*`),
`work_item_kinds`, `limits` (`request_bytes` 2,097,152, `document_chars` 1,048,576, `idempotency_key` [8, 128]), `spec_version`
`1.0.0-draft.1`, `implementation` `tks-rust`. Every operation of the table is served (none is `pending`); operations of
`spec/openapi.yaml` that are not in the table answer `UNSUPPORTED`.

## 3. Results

A result is a JSON object. A mutating operation called with an `idempotency_key` adds `receipt`:

```json
{"idempotency_key": "ex-2030-0001", "replayed": false, "audit_id": "aud_9f2c4e1a7b3d5068", "at": "2030-03-04T09:00:00Z",
 "actor": {"id": "night-batch", "kind": "script"}}
```

`actor` is present when the call that made the effect named one: it is stored with the key, so a replay names the first call's
actor even when the retry names another (D25).

`audit_id` is `aud_` + the first 16 hex of sha256 of the canonical JSON `["audit", operation, key, request_sha256]`, so it is the
same on a replay. A result carries a receipt only when that call was keyed, and then its own (a dry run of `entities.split` /
`entities.alias_remove` is not keyed and has none); `registry.events` is read-only; `poc.prune_idempotency` is a write (it needs a
key and is refused on a read-only workspace) that stores nothing under it.
Documents (`documents.put` / `get` / `flag`) have the fixed shape `common.schema.json#/$defs/document`: `doc_id`, `external_key`,
`fidelity`, `date`, `title`, `possible_hr` (always false now), `flags` (sorted), `revision`, `state` (`active`). No operation returns
document text except `documents.get` / `documents.revisions` with `include_text`. `documents.get` and `documents.list` show a
document the same way (D30): the title is the manifest `title`, else the title of the document file's head; the revision, date and
title are those of the revision the database holds, never a revision a put has written to the files but not committed (D12). `possible_hr` is a plain flag: `documents.put` accepts it and stores
no such flag, and the `possible_hr` argument of `documents.list` and `facts.search` is accepted (a boolean) and ignored.

## 4. Idempotency

`rust/crates/tks-workspace/src/idempotency.rs`, called through `Tks::keyed` (tks-engine facade) by every mutating handler except
`poc.prune_idempotency`. Every operation records its key under its own name, so one key used on two operations is two keys:

* No key: the call runs, nothing is stored, no receipt (only possible with `require_keys` off).
* First use of `(operation, key)`: the call runs; its result (as JSON) and the sha256 of the canonical request are stored; the
  receipt says `replayed: false`.
* Same key, same request: the stored result is returned with `replayed: true` and `at` = the first call's time; nothing runs again,
  and the read caches are not refreshed.
* Same key, different request: `IDEMPOTENCY_MISMATCH` (409), `details` `{operation, idempotency_key}`; nothing runs.
* A failed call stores nothing: retry with the same key.
* Retention: a key older than `policies.retention.idempotency_days` (default 7) counts as unused and is overwritten;
  `poc.prune_idempotency {days?}` deletes the old ones.
* The hash covers the request as sent WITHOUT `idempotency_key` and `actor` (canonical JSON, null values dropped), for every
  operation: a retry that only adds or changes `actor`, or adds a null key, replays (its receipt names the first call's actor); one that changes any other field (a `reason`, `dry_run`, the text) is
  `IDEMPOTENCY_MISMATCH`. `documents.put` and `poc.ingest_doc` store the text with meeting-bridge credentials redacted, and the
  hash is still of the text as sent.
* The effect and the stored key are one transaction (`Tks::keyed_atomic`: an error restores the store and the registry log) for
  `facts.dismiss`, `facts.restore`, `registry.undo`, `entities.split`, `entities.alias_remove` and `clarifications.apply_pack`; the
  other writes store the key after the effect succeeded (`Tks::keyed`).

## 5. Errors

Every failure is the envelope of `error.schema.json`, all seven properties always present:

```json
{"code": "INVALID_REQUEST", "message": "unknown request key(s): colour", "retryable": false, "retry_after_seconds": null,
 "issues": [], "docs": null, "details": {"path": "colour", "unknown": ["colour"]}}
```

* `message`: never empty (the code when there is no text), at most 500 characters, the code's own text (the reference's Python
  exception class prefixes are gone). An unexpected failure is `INTERNAL` with `unexpected <kind>` only.
* `retryable`: the registry flag of the code.
* `retry_after_seconds`: integer or null (the HTTP `Retry-After`).
* `issues`: `ValidationIssue` objects (path, issue code, severity, message, fix hint) for a rejected answer; `[]` otherwise.
* `docs`: always null today.
* `details`: an object or null. Keys in use: `path` (the offending request key of every refusal, section 2), `unknown`, `operation`,
  `pending`, `idempotency_key`, `doc_id`, `event_id`, `decision_id`, `audit_id`, `fix`; an MCP schema refusal also has `tool` (and
  `accepted` / `elsewhere` for an unknown argument).

The registry (`tks_core::ErrorCode`, identical to `spec/errors.json`, checked by a unit test in tks-core):

<!-- codes:begin (generated by tools/gen_api.py) -->
| code | HTTP | retryable | category | issue code |
|---|---|---|---|---|
| `INVALID_REQUEST` | 400 | no | request | no |
| `VALIDATION_FAILED` | 422 | no | validation | no |
| `UNAUTHENTICATED` | 401 | no | auth | no |
| `FORBIDDEN` | 403 | no | auth | no |
| `READ_ONLY` | 403 | no | state | no |
| `NOT_FOUND` | 404 | no | request | no |
| `WORKSPACE_EXISTS` | 409 | no | state | no |
| `WORKSPACE_LOCKED` | 423 | yes | state | no |
| `IDEMPOTENCY_MISMATCH` | 409 | no | request | no |
| `SCHEMA_TOO_NEW` | 409 | no | state | no |
| `MIGRATION_REQUIRED` | 409 | no | state | no |
| `MIGRATION_FAILED` | 500 | no | internal | no |
| `UNSUPPORTED_BACKEND` | 400 | no | request | no |
| `INVALID_POLICY` | 422 | no | validation | no |
| `TOO_LARGE` | 413 | no | limits | no |
| `RATE_LIMITED` | 429 | yes | limits | no |
| `UNSUPPORTED` | 501 | no | request | no |
| `PRIVACY_BLOCKED` | 403 | no | state | no |
| `SOURCE_UNAVAILABLE` | 503 | yes | state | no |
| `LEASE_EXPIRED` | 409 | no | state | no |
| `LEASE_MISMATCH` | 409 | no | state | no |
| `WORK_ITEM_STATE` | 409 | no | state | no |
| `STEP_MISMATCH` | 409 | no | state | no |
| `STEP_TOKEN_MISMATCH` | 409 | no | state | no |
| `REVIEWER_NOT_INDEPENDENT` | 409 | no | state | no |
| `DOCUMENT_TEXT_CONFLICT` | 409 | no | state | no |
| `DOCUMENT_KEY_CONFLICT` | 409 | no | state | no |
| `WORKER_LIMIT` | 429 | yes | limits | no |
| `ENTITY_EXISTS` | 409 | no | state | no |
| `SLUG_TAKEN` | 409 | no | state | no |
| `DECISION_CONFLICT` | 409 | no | state | no |
| `AGENT_ANSWER_REJECTED` | 403 | no | state | no |
| `UNDO_BLOCKED` | 409 | no | state | no |
| `ALREADY_REVERTED` | 409 | no | state | no |
| `ALREADY_DISMISSED` | 409 | no | state | no |
| `NOT_DISMISSED` | 409 | no | state | no |
| `BAD_DATE` | 422 | no | validation | no |
| `IMPORT_REJECTED` | 422 | no | validation | no |
| `NOT_EMPTY` | 409 | no | state | no |
| `INTERNAL` | 500 | yes | internal | no |
| `SCHEMA_VIOLATION` | 422 | no | validation | yes |
| `JSON_PARSE` | 422 | no | validation | yes |
| `BAD_TYPE` | 422 | no | validation | yes |
| `QUOTE_NOT_VERBATIM` | 422 | no | validation | yes |
| `UNKNOWN_PREDICATE` | 422 | no | validation | yes |
| `BAD_ENUM_VALUE` | 422 | no | validation | yes |
| `BAD_QUALIFIER` | 422 | no | validation | yes |
| `ENDPOINT_TYPE_CONFLICT` | 422 | no | validation | yes |
| `ENTITY_ID_MISMATCH` | 422 | no | validation | yes |
| `DATE_UNRESOLVABLE` | 422 | no | validation | yes |
| `TIME_REQUIRES_DATE` | 422 | no | validation | yes |
| `RETRACTS_NOT_MULTI` | 422 | no | validation | yes |
| `STATUS_VALUE_INVALID` | 422 | no | validation | yes |
| `NOISE_SURFACE` | 422 | no | validation | yes |
| `TABLE_ROWS_UNCOVERED` | 422 | no | validation | yes |
| `COVERAGE_PROOF_MISMATCH` | 422 | no | validation | yes |
| `TERM_DEFINITION_MISSING` | 422 | no | validation | yes |
| `EXPANSION_NOT_IN_TEXT` | 422 | no | validation | yes |
| `CHUNK_LABEL_UNKNOWN` | 422 | no | validation | yes |
| `RANGE_INVALID` | 422 | no | validation | yes |
| `DERIVED_FROM_UNKNOWN` | 422 | no | validation | yes |
| `SCORE_RANGE` | 422 | no | validation | yes |
| `EMPTY_OBJECT` | 422 | no | validation | yes |
| `EMPTY_ANSWER` | 422 | no | validation | yes |
| `OWNER_UNVERIFIED` | 200 | no | validation | yes |
| `DUPLICATE_ITEM` | 200 | no | validation | yes |
| `UNKNOWN_KEYS` | 200 | no | validation | yes |
<!-- codes:end -->

Issue codes (the last column) appear inside `issues`; three of them (`OWNER_UNVERIFIED`, `DUPLICATE_ITEM`, `UNKNOWN_KEYS`) have HTTP
status 200 because they are warnings, never an envelope code: `OpError::new` asserts it in debug builds, and if one ever reached an
envelope it would be sent as 422 (`ErrorCode::envelope_status`), never as a 200 (D26).

## 6. Checking real outputs

`tools/check_api_recorded.py` validates every recorded result of `conformance/cases/l1.session+r2.jsonl` and
`l1.scale_session+r2.jsonl` against `ops/<op>.response.schema.json`, every recorded request against `ops/<op>.request.schema.json`
(the ones the code refused with INVALID_REQUEST must fail), the `http.exchange` replies against `http/reply.schema.json`, and the
existing `spec/schemas` against the same recordings. notes/api-integration.md names the Rust tests that should do the same on live
outputs.
