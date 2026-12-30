# TKS conformance suite

Language-neutral test cases for the TKS core. The cases were recorded from and checked against a reference implementation; the Rust
implementation in `rust/` passes them (`cargo run -p conformance-rs -- --gate all`). Everything here is plain JSON.

```
conformance/
  README.md              this file
  MANIFEST.json          the reference pin: Unicode data version, sha256 of the modules used, PassConfig defaults, counts
  quarantine.json        cases a port is not required to reproduce (with the reason)
  rust-deviations.json   intended deviations of the Rust implementation, per case (section 6)
  cases/<function>.jsonl one JSON object per line, one file per function id
  scenarios/*.json       operation-level scenarios: poc-* (executable) and spec-* (contract transcripts)
  schemas_cases/manifest.json   every spec/examples/valid|invalid file with its schema, accept/reject, expected error code
  tools/corpusgen/lanterns.py   the deterministic generator of the synthetic corpus the `scale` cases use
```

## 1. Function cases

File `cases/<function>.jsonl`; every line is one case:

```json
{"id": "dates.resolve-3f9a01bc", "function": "dates.resolve", "origin": "recorded|authored",
 "input": {"raw": "1/15", "meta": {"date": "2026-12-10"}, "text": "...", "quote": "...", "direction": "future"},
 "expected": {"result": {"iso": "2027-01-15", "confidence": "high", "basis": "...", "...": "..."}},
 "compare": {"ignore_keys": ["layout_hints"]},
 "tags": ["boundary-date", "unicode"], "notes": "why this case exists"}
```

* `layer` (optional): `"level2"` marks a function of the tooling above the Level-1 contract (area `livews`: `pull.*`, `pull_state.*`,
  `html_to_text.*`). `conformance-rs` runs the ones it has an adapter for. Absent = Level 1.
* `id` = `<function>-<first 8 hex of sha256(canonical JSON of [function, input])>`. Stable across regenerations.
* `input` is an object of **named** parameters (the catalogue below); a parameter that is absent takes the documented default.
* `expected` is `{"result": <value>}` or `{"error": {"kind": "...", "python_type": "...", "message": "..."}}`. Only `kind` is compared
  (`invalid_value`, `invalid_type`, `out_of_range`, `missing_key`); `python_type` and `message` are informational (the
  reference's wording).
* `tags` (all lower case): `recorded` / `authored` (origin), `reference-generated` (authored input whose expected value was filled
  from the reference; reviewed), `unicode`, `crlf`, `nbsp`, `zwsp`, `zwj`, `combining`, `nfc`, `nfd`, `astral`, `rtl`, `cjk`, `empty`,
  `null-input`, `long`, `very-long`, `edge`, `error`, `boundary-date`, `leap`, `weekday-conflict`, `invalid-date`, `offsets`,
  `tolerance:0.001`, `tolerance:exact`, `unicode-version-sensitive`, `pinned-quirk` (see section 5).
* Files are ASCII: every non-ASCII character is a `\uXXXX` JSON escape (astral characters as a surrogate pair), so NBSP, ZWSP and CR
  survive any editor. Lone surrogates never occur.

### Function catalogue (input -> `expected.result`)

| function | input | result |
|---|---|---|
| `ids.fact_ids` | `subject, predicate, qualifiers{}, object, observed_at, source_doc, assertion_mode, valid_from` | `{fact_id, claim_key}` (sha256 hex[:24] of `\|`-joined fields; UTF-8 bytes, no escaping; `valid_from` null = `""`) |
| `ids.stable_id` / `ids.stable_hex` | `prefix, parts[], length?` (24..64) | string `<prefix>-<hex>` / hex; hashed text is the JSON array `[prefix, ...parts]`, compact, **ASCII-escaped (astral = surrogate pairs)**; parts are string/int/bool/null; floats, arrays, objects are `invalid_type` |
| `ids.clarification_id` | `surface` | 16 hex of sha256 of `surface.lower()` (UTF-8) |
| `textnorm.match_key` | `s` (null = "") | identity key: NFC(NFD(casefold(NFD(s)))), whitespace collapsed |
| `textnorm.loose_key` | `s`, `keep_apostrophes?` | fuzzy key: NFKD, marks dropped, casefold, apostrophes deleted (or separators), non-alphanumerics -> one space |
| `textnorm.collapse_ws`, `textnorm.normalize_newlines` | `s` | string |
| `textnorm.quote_in_text` | `quote, text` | bool (whitespace-insensitive, NFC, case-sensitive; empty quote false) |
| `textnorm.find_quote` | `text, quote, start?` | `null` or `{start, end}` (code point offsets in the original text) |
| `textnorm.from_char_offset` / `to_char_offset` | `text, index\|offset, unit` (`utf8`,`utf16`,`char`) | integer, or error `out_of_range` / `invalid_value` |
| `numeric.q3` | `x` | integer thousandths, round half up on the shortest decimal text (`tks/numeric.py`) |
| `numeric.qf` | `x, places` | `{numerator, places}` (no float in the result) |
| `dates.resolve` | `raw, meta{date,file,type,...}, text, quote, direction` | `null` or `{iso, confidence, basis, direction, direction_source, end, period}`; `basis` strings are stored data (exact) |
| `candidates.pair_score` | `a, b, person?` | `{score_q3, score_ref, reasons[]}` |
| `candidates.phonetic_key`, `candidates.levenshtein` | `s` / `a, b` | string / integer (code points) |
| `fold.resolve_slot` | `facts[], close_edges[[slot, valid_from]]` | `{status, winner, shadowed[], sides[], evidence[], dismissed[], decomposed_into[], conflicts[]}`; facts are referenced by `fact_id`; order of every list is part of the contract |
| `fold.resolve_set_slot` | `facts[]` | same shape. Ontology 3: decided PER MEMBER (subject, qualifiers, object), `shadowed + [winner]` = the live members ascending by `(valid_from, fact_id)` |
| `fold.resolve_set_state` | `facts[]` | `{live[], removed[], evidence[], dismissed[]}` fact ids: the live members ascending (the last is the winner), the retractions that took a member out (ascending), the facts that decide nothing (input order), JUNK-dismissed claims (multicard) |
| `ontology.cardinality` | `predicate` | `{known, cardinality, multi}` (multicard) |
| `ontology.table` | - | `{version, predicates[{id, cardinality, subject_types, object_types, object_kind, qualifiers (sorted), aliases}]}` in definition order (multicard) |
| `fold.resolve_slot_as_of` | `facts[], as_of, close_edges[]` | same shape |
| `chunker.chunk_document` | `text, config{overrides}, forced_breaks[]?` | the chunk plan (`chunks[]`, `outline[]`, `stats`, `meta_text`, `adopted_breaks`); `config` holds only the `PassConfig` fields that differ from `MANIFEST.json` -> `pass_config_defaults` |
| `retrieve.surface_vs_entity` | `surface, entity_id, type_guess, weak, registry[{entity_id,type,name,aliases[]}]` | `null` or `{kind, score_q3, score_ref, reasons[]}` |
| `ontology.slot_key`, `ontology.canonical_qualifiers` | `subject, predicate, qualifiers` / `qualifiers` | string / sorted `k=v` list |
| `search.tokenize`, `search.stem` | `text` / `token` | list of strings / string (`loose_key`, 99 stop words, no one-letter tokens; docs/INTERFACE.md 9.12) |
| `search.parse_query`, `search.expand_query` | `text` (+ `registry[{entity_id,name,aliases[]}]`) | `{units[{text, alternatives[[stem]], modes[phrase\|all]}], excluded[[stem]]}` |
| `search.part` | `tf, dl, total_dl, n_rows, df` | `{avgdl_q4, idf_q4, part_q4}` (integers: `quantise(x, 4)`; only `+ - * /` and `sqrt` produce them) |
| `search.rank` | `query, rows[{id,kind,body[],entity[],title[],context[]}], match?, registry?` | `[{id, kind, score_q4, complete}]` in result order |
| `search.window`, `search.overdue` | `due, due_end, after, before` / `status, due, due_end, as_of` | bool |
| `search.as_set`, `search.check_date`, `search.check_limit`, `search.check_offset` | argument value(s) | normalised value, or the error kind `INVALID_REQUEST` |
| `doccat.head_of`, `doccat.title_matches`, `doccat.doc_key` | `text` / `title, query` / `doc` | `{title, source_type}` / bool / string |
| `quotes.view_quote`, `quotes.quote_line`, `quotes.compact_tree` | `quote, max_chars?` / `quote, indent?, label?` / `value` | `{text, truncated, total}` (collapse whitespace, 400 code points, ` [...]`) / the `quote:` line or null / the value without `quote`, `quotes`, `quote_truncated` (retr3) |
| `retrieve.resolve_subject` | `registry[{entity_id,type,name,aliases}], text` | `{status: resolved\|ambiguous\|unresolved, entity_id, how, candidates[{entity_id, how, docs}]}` (retr3) |
| `ask.values` | `registry, docs{id:{date,type,text}}, facts[], staged[], commitments[], ask{subject, predicate, via_object?, as_of?, doc?, include_unconfirmed?, compact?}` | projection of `answer_with_unconfirmed`: status, subject_resolution, values (role, who, value, document, quote, flags), members, candidates, related, unconfirmed count (retr3) |
| `render.format_search`, `render.format_commitments`, `render.format_ask` | `result` (a JSON result) | the text view (retr3) |
| `store.readonly_open` | `mode` (current, wal_clean, wal_live, legacy, newer) | `{open: ok\|MIGRATION_REQUIRED\|SCHEMA_TOO_NEW, found?, required?, rows?, bytes_unchanged, sidecars_created}` (retr3) |

A `fact` object (fold input): `fact_id, subject, predicate, qualifiers[], object, valid_from ("" = unknown), assertion_mode,
source_fidelity, supersedes (null|"SLOT"|"SLOT:<key>"), slot_key, dismissed`.

### Comparison rules (normative; `conformance-rs` implements them)

1. JSON values are compared structurally: **objects unordered**, **arrays ordered**, strings exactly (code point equality, no
   normalisation), integers and booleans exactly, `null` only with `null`. A result never matches an error.
2. **Canonical JSON** (for hashing and for byte-wise comparison of whole files): UTF-8 or ASCII-escaped, keys sorted by code point, no
   whitespace (`,` and `:` separators), integers without exponent. Case files use the ASCII-escaped form; a port that re-serialises
   must not change any string.
3. **Numbers**: no float is compared. Scores are `score_q3` integers = `numeric.q3` (round half up on the shortest round-trip decimal
   text, ties away from zero, so 2.675 -> 2675 and 0.0005 -> 1). A port computes its score as a float, quantises with the same rule
   and compares the integer. `score_ref` is the reference float, informational (listed in `compare.informational`); a difference of one unit
   in the third decimal is a **failure** unless the case is tagged `tolerance:0.001`, in which case it is reported as a warning provided
   the band decision (`likely_variant` >= 0.85, `possible_variant` >= 0.60) is identical. Tag `tolerance:exact` means no tolerance.
   Reason strings contain numbers formatted by `numeric.fmt` (two decimals); they are compared exactly.
4. **Ignored keys**: `compare.ignore_keys` / `compare.informational` of a case are removed on both sides. Today: `score_ref` and
   `layout_hints` (the chunk field the POC added after the fixtures were recorded; not yet contract).
5. **Errors** compare `kind` only. Kinds: `invalid_value`, `invalid_type`, `out_of_range`, `missing_key`, `other`; since round 2 also `validation_error` (ontology `ValidationError` / `TypeConflict`), `decision_error` (triage `DecisionError`), `contract_error`, `config_error`, and the stable spec code of a `TksError` (`IDEMPOTENCY_MISMATCH`, `WORKSPACE_LOCKED`, ...) as the kind. Validators that REJECT (extract.validate_fact, commitments.validate_record, sources.*) return a result `{"rejected": "<reason class>"}` instead: the class names are contract, the POC's message wording is not.
6. **Time and process state**: no case reads the clock, the pid or the environment. Audit ids (they mix both) are removed from
   scenarios (`ignore_keys: ["audit_id"]`).
7. **Newlines**: text that enters the system is newline-normalised once (`normalize_newlines`: CRLF and lone CR -> LF; U+2028/2029/0085 are
   not newlines). `chunk_document` offsets are defined on normalised text; the raw-CRLF `chunker` case is quarantined.
8. **Offsets** are Unicode scalar values (code points) in the text as given. `from_char_offset`/`to_char_offset` convert at the boundary.

### Unicode and platform notes

The reference runs on **Python 3.9.25 with Unicode 13.0.0** (`MANIFEST.json`). The suite only uses characters assigned in
Unicode 13.0, so a newer Unicode database changes no expected value of a case that stays inside that repertoire. Functions whose result depends
on Unicode properties (tag `unicode-version-sensitive`, 139 cases): `textnorm.match_key` (NFD, casefold, NFC), `textnorm.loose_key` (NFKD,
`isalnum`, casefold, category `M*`), `textnorm.quote_in_text` / `find_quote` / `collapse_ws` (White_Space, NFC/NFD), `candidates.pair_score`,
`candidates.phonetic_key` and `retrieve.surface_vs_entity` (through `loose_key`), `dates.resolve` and `chunker.chunk_document` (`\s`,
`\d`, `\w`, `str.isspace`). Allowed tolerance: none for the shipped cases. A port may differ **only** for code points assigned after 13.0 (new scripts,
emoji added later, changed casing or category of such characters); when it does, add a case for the difference with its own tag, never edit an
existing expectation. Known areas where newer data differs from 13.0: new letters and digits (`isalnum`), new `Mn`/`Mc` marks, new case
pairs (casefold), new `White_Space` (none since 6.3), updated NFKD for compatibility characters. If the port's Unicode version is older than 13.0
the suite cannot pass and must say so.

Other platform notes: `str.lower()` / `casefold()` are locale independent (no Turkish rules); `\d` matches every Unicode `Nd` in Python, so
ports must restrict date digits to ASCII where the reference does; integers beyond 2^53 appear in `ids.stable_id` cases and
must stay exact.

## 2. Scenarios

`scenarios/*.json`, `scenario_format: 1`. Two kinds:

* **`poc-*` (`kind: reference-sdk`, executable)**. Setup: an empty workspace whose registry is `setup.seed` (a `seed.json`). Each step
  has `op` + `args` (the reference SDK `tks.api.TKS`: `ingest_doc, apply_response, ask, query, pending, resolve_clarification, correct,
  retype_entity, promote, answer_group, undo, queue, stats, harvest, rebuild_db`), the `spec_operation` it stands for, `expected`
  (`{result}` or `{error:{kind}}`, the POC's SDK shape), `semantic` (hand-written `[path, value]` pairs on `{result|error, state_after}`
  that **any** implementation must satisfy whatever its response shape) and `state_after`.
  `state_after` is the canonical logical state of `tks statedump`: entities, aliases, dismissed claims, clarification answers,
  retypes, auto decisions, external refs; sorted, no timestamps, no row ids. `rebuild_db` steps (`state_equals_step`) delete the database and
  replay the registry log: the state must be unchanged. A port implementing the spec API maps each `op` through its `spec_operation`, checks
  `semantic` and `state_after`, and may ignore `expected`.
* **Several workspaces and time (added 2026-12-09)**. A `poc-*` scenario may set `setup.workspaces` (`{name: {seed}}`): every handle is built from an explicit
  `Workspace` (no environment), each step names its workspace in `ws`, and `state_after` is the dict of the canonical state of EVERY workspace
  (`poc-two-workspaces`). `setup.start_time` (RFC 3339) starts a settable clock that all handles share; the step op `advance_clock {seconds}` moves it.
  Extra ops: `plan`, `next`, `heartbeat`, `submit_task`, `release`, `requeue`, `tasks_status` (the work-item protocol; a later step names the item and
  lease of an earlier `next` with `from_step` [+ `index`], so no opaque id appears in a file), `registry_lines` (number of lines of the registry log,
  to show that a replay wrote nothing), `prune_idempotency`. A step arg `idempotency_key` runs the facade call keyed and adds the spec `receipt`
  (`replayed`) to the result. A spec error is compared by its stable code (`error.kind`, e.g. `LEASE_EXPIRED`). A port maps `ws`, `from_step`,
  `advance_clock` and `registry_lines` onto its own harness; `expected` and `semantic` stay the contract.
* **`spec-*` (`kind: spec-contract`)**. The four transcripts of `spec/examples/scenarios` copied verbatim (`source_sha256` pins the source
  file), each step annotated with `reference: {status: "unsupported-by-reference", gaps[], closest_poc_op, reason, covered_by}`. The POC cannot
  run them as specified (documents, work items, leases, receipts, idempotency keys do not exist: gaps G01-G17, G22-G36); nothing is faked.
  `covered_by` names the executable step that exercises the same behaviour. A port that implements the spec API **must** replay these
  with their `expected_response` / `expected_error`; `state_after` is null (the reference cannot produce it).

## 3. Schema cases

`schemas_cases/manifest.json`: 1054 entries (2026-12-09, after the spec examples grew), one per file of `spec/examples/valid` (307, must be accepted) and `spec/examples/invalid` (747, must
be rejected), with `schema`, `def` (for `Common.json` definitions), `role` (`request|answer|object|common`), `sha256` of the example and, for
180 invalid examples, `expected_error`: `INVALID_REQUEST` for operation request schemas (error envelope), `SCHEMA_VIOLATION` for model answer
schemas (in-band issue of `tasks.submit` / `sources.answer`). The spec defines no per-variant code, so none is invented. A port validates each
example with its own JSON Schema 2020-12 engine against `spec/schemas` and must agree on accept/reject.

## 4. Reporting results

An implementation's runner writes a result file of this shape (`conformance-rs --out FILE`):

```json
{"reference": {"implementation": "rust", "unicode_version": "15.0.0"},
 "summary": {"function_cases": 1241, "function_pass": 1235, "function_fail": 0, "quarantined": 6, "failures": 0},
 "per_function": {"fold.resolve_slot": {"pass": 150, "fail": 0, "quarantined_pass": 0, "quarantined_fail": 0}},
 "cases": {"fold.resolve_slot-1a2b3c4d": {"function": "fold.resolve_slot", "status": "pass|fail|quarantined-pass|quarantined-fail|skipped",
                                          "actual": {...}, "diff": "at $.winner: expected ..., got ..."}},
 "schema_cases": {"spec/examples/valid/Alias.json": "pass"},
 "scenarios": {"executed": {...}, "unsupported": {...}}}
```

`actual` is stored when a case fails or its canonical JSON is at most 2000 bytes (otherwise `actual_sha256`). Exit non-zero on any non-quarantined
failure. Quarantined cases are reported but never fail a run. `skipped` is allowed only with a reason (a function the port does not
implement yet) and counts as a failure in the release gate.

## 5. Quarantine

`quarantine.json` maps case id -> `{function, kind, reason}`. Round 1 (6): two `dates.resolve` cases that pin an accident of the POC (a year token
outside 0001..9999 is silently ignored), the raw-CRLF `chunk_document` case (undefined input domain), and three `numeric.q3` cases that rely on
Python duck typing (bool, numeric strings). The reference still executes them and they must pass there. Cases tagged `pinned-quirk` that are not
quarantined are behaviours the port must reproduce even though they look accidental; changing one is a design decision, not a port bug.

## 6. Deviations and Rust-owned values

`conformance-rs` replaces parts of a case's `expected` from two files before it compares, and refuses to start (exit 2) when either
breaks a rule below.

* **`conformance/rust-deviations.json` `cases[]`: intended deviations** (a decision changed one value of a case). One entry per case
  id: `{"case": ID, "set": [{"pointer": "/result/...", "value": V, "decision": "LABEL"}], "notes": {"LABEL": "why"}}`. Each value is set
  at its RFC 6901 pointer into `expected`, in file order; a pointer that no longer exists leaves the case alone, so it fails rather than
  passes. Refused: a second entry for a case, an item without a decision, any other key, and an item that a later item of the same case
  shadows.
* **`rust/golden/rust-owned.json`: areas the Rust implementation owns.** `functions`: every case of the function compares against
  `golden.cases[<id>]` (the MCP tool catalogues). `pointers`: in every case of `function`, every value at a pointer matching the glob
  (`*` = one segment) compares against `golden.values[<key>]` (the `initialize` instructions of `mcp.session`). `conformance-rs
  --write-golden` writes `golden` from the build under test; the diff of that file is the review of a text change.

## 7. Adding cases

A case is one line of `cases/<function>.jsonl` in the format of section 1, with `origin: "authored"`, a `notes` saying why it exists,
and an `expected` value written by hand. Use invented names, `example.com` / `example.org` addresses and years 2029-2031. A new
function id needs an adapter in `rust/crates/conformance-rs/src/`.
