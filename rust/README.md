# TKS: the Rust workspace

This directory holds the implementation: a Cargo workspace whose `tks` binary is the command line, the HTTP and MCP servers, the
agent (`tks agent`) and the daily ingest (`tks daily`). The behaviour is pinned by the shared cases in [`../conformance/`](../conformance/README.md)
and the interface in [`../spec/`](../spec/README.md).

| crate | what |
|---|---|
| `conformance-rs` | Runs conformance/cases/*.jsonl and the scenarios against the Rust crates and writes a result file; applies the intended deviations and the Rust-owned golden values; the ratchet against conformance-baseline.json. |
| `tks-agent` | Level 2 of TKS: config, model transports, the drain with crash resume, the pipeline, the next / answer queue, add, the review loop, and the unattended daily run. Talks to Level 1 only through tks-sdk. |
| `tks-anchors` | Provisional entities from identity anchors: structured identifiers whose identity is certain (logins, numbered work items, ticket ids, ticket queues, channels, the site profile's anchor patterns, configured service names, document-defined acronyms) become provisional entities in a reversible workspace sidecar, used for retrieval, grouping and graph expansion only; never a fact subject, never promoted onto. |
| `tks-asks` | Asks addressed to the reader and the my-open-asks view. |
| `tks-autopromote` | Flagged, reversible auto-promotion of surfaces from definitions found in documents. Port of tks/autopromote.py. |
| `tks-backup` | Workspace maintenance in Rust: `tks check` and `tks backup | verify | restore | backups`: consistent, verifiable backups with the reference's backup.json. |
| `tks-candidates` | Pair-level surface matching: normalisation, phonetic key, edit distance, difflib port, pair scoring, surface classification. |
| `tks-chunker` | Pass-0 structure detection and chunking. |
| `tks-cli` | The `tks` command line: init, serve (HTTP), mcp (stdio), statedump, rebuild, clarify, passes, read commands, maintenance (restate, rebind-facts, staged recheck, precheck), merge, split, alias_guard. |
| `tks-commitment-fix` | Commitment corrections: generic repairs of stored commitment rows in a reversible sidecar; plan / apply / undo / reapply, import-review, pack / answer. |
| `tks-core` | TKS core types: stable error codes (spec/errors.json) and the neutral fault kinds of pure functions. Also the modules ids, pyval (Python value semantics) and pyjson (json.dumps bytes), the crates tks-ids, tks-pyval and tks-pyjson until simp-c (SC-1); numeric, the crate tks-numeric until simp-d (SD-1). |
| `tks-dates` | Date resolution: anchors, year choice, resolve, resolve_field. M1 skeleton: helpers done, parsing not yet. Also the module items, the crate tks-items until simp-c (SC-1). |
| `tks-engine` | Engine functions that need the store: registry replay (seed), extract apply, commitments apply / eval / staged_with_suggestions / rebind, rebuild. |
| `tks-history` | Change over time and the views a manager opens: known-by as_of, slot histories with episodes, slips, owner history, decision chains, documents.diff, the revision page, entity and surface pages, the timeline. |
| `tks-http` | The loopback HTTP RPC server of TKS Level 1: `POST /v1/<group>.<verb>` over any `tks_sdk::Api`, spec error envelope, bearer token, limits, graceful shutdown. Port of tks/http_server.py. |
| `tks-incremental` | Incremental, drift-free reconcile: input digests, the union of foreign batch entries, stamps, close_replaced, the read-cache refresh hook |
| `tks-l1` | Level 1 as a library: the `<group>.<verb>` operation dispatcher over the Rust engine with the spec error envelope. No transport: HTTP, MCP and the SDK are built on top. |
| `tks-matcher` | Registry-level matching. |
| `tks-mcp` | The MCP server of TKS Level 1 over stdio (JSON-RPC 2.0, newline-delimited), the port of tks/mcp_server.py and tks/mcp_daily.py: the daily, spec, legacy and all catalogues over any tks_sdk::Api. |
| `tks-ontology` | Predicates, assertion modes, fidelity, qualifier rules and slot keys; the tables are generated from the spec. Also the modules fold and rules, the crates tks-fold and tks-rules until simp-c (SC-1). |
| `tks-owner-rule` | The owner validity rule and the pure helpers of tks/owner_fix.py: an owner is not evidence unless the text says so. |
| `tks-passes-cli` | The multi-pass command line (`tks passes`, port of tks/cli/passes.py) as a library: run on a Workspace with its own output streams; and the argparse-tree parser of the CLIs. |
| `tks-passes` | The deterministic back half of the multi-pass pipeline: reconcile (pass 4), derived facts, the sidecars, the batch files. |
| `tks-pull` | The pull side of the daily run: make_doc (text policy, header lines, the exclusion screen), html_to_text, pull_state and known_ids, the sources of pull_sources.json, the source-adapter protocol client (tks-source/1), the built-in design-document drop folder, chat keys, a read-only stdio MCP client under a policy; plus a Python-`re`-compatible engine, zoneinfo offsets and a small TOML reader. |
| `tks-recall` | Question-shaped retrieval over the read operations (tks_recall, tks recall), with its recall.* read sources in one table (READ_SOURCES, recall.about among them), and the lean MCP search rows. |
| `tks-registry` | The registry log as events and the registry decisions split, alias removal and merge (ED-2), with the confirmed-fact rebind (facts.rs, SF-1). Reference tks/registry_log.py, registry_events.py, registry_apply.py splits / alias removals, split.py, alias_guard.py (merge has none): envelope, ids, reverts, the order hazard, migration |
| `tks-review` | The decision side above the passes engine: incremental reconcile_and_apply, the backlog rules and settle, the workspace rebuild (build_db), and the bounded review (review_bound, review_pack) |
| `tks-sdk` | The Rust SDK of TKS Level 1: one `Api` trait, an in-process `Tks` facade over the engine and an HTTP `Client` that implement it, typed requests and results, the spec error type. |
| `tks-search` | Read side of the TKS: tokens and stems, the query grammar and registry expansion, the BM25 corpus, argument checks, document head and title matching. |
| `tks-site` | The site profile: the organisation-specific words, mail domains and identifier shapes a deployment adds to the generic rules (read once from the JSON file named by TKS_SITE; empty by default). |
| `tks-store` | Storage: the portable Store trait (domain operations over a handful of SQL primitives), the SQLite implementation (rusqlite, bundled), a feature-gated PostgreSQL sketch, forward-only migrations. Also the module statedump, the crate tks-statedump until simp-c (SC-1). |
| `tks-tasks` | The work-item protocol: leases, attempts, idempotent submit, and the multi-pass state machine it drives. |
| `tks-textnorm` | TKS text semantics: newlines, whitespace, Unicode keys, quotes, code point offsets; the source-kind test (`kind`, from tks-sources since SP-1). |
| `tks-threads` | Structure-based rows of thread documents: status counts, field-change notices, target dates, table rows, corrections, action-item lists and dated item statuses read from the layout of a ticket, chat or meeting text, and the conditional and owner-role repairs of extracted records. Pure. |
| `tks-triage` | The review queue of clarifications: groups, impact, decisions with audit and undo, packs, markdown round trip, post-apply promotion and re-binding. Port of tks/triage.py. Also the module promote_gate, the crate tks-promote-gate until simp-c (SC-1). |
| `tks-validate` | Validation of extracted facts and commitment records: no store, no model; the registry is the EntityRegistry seam. |
| `tks-workspace` | The Workspace handle (manifest, policies, clock, lock, fingerprint), the registry log and idempotency keys. |

## Install and use: the `tks` binary, HTTP, MCP and the SDK

### Install

```bash
cargo install --path rust/crates/tks-cli          # the release profile: one binary `tks`, needs Rust 1.89+; the shipped build is
                                                  # `cargo build --profile dist --bin tks` (fat LTO, smaller)
tks                                               # prints the usage of every subcommand (exit 2)
```

### Quickstart

```bash
# 1. a workspace: workspace.json, corpus/ (seed.json, manifest.json, docs/, registry log), out/tks.db
echo '{"persons": {"priya": {"type": "Person", "name": "Priya Raman", "aliases": ["Priya Raman", "Priya"]}},
       "services": {"sync-engine": {"type": "Service", "name": "Sync Engine", "aliases": ["Sync Engine"]}}}' > seed.json
tks init ~/tks-ws --seed seed.json   # [--policies policies.json]: the workspace's policies, checked, every key kept

# 2. serve it (loopback only, no token needed) ...
tks serve --workspace ~/tks-ws                    # http://127.0.0.1:8765   (--bind 127.0.0.1:0 picks a free port)
# ... put a document in
curl -s -H 'Content-Type: application/json' -X POST http://127.0.0.1:8765/v1/documents.put -d '{
  "external_key": "notes/sync.md", "date": "2026-12-01", "fidelity": "STT_SUMMARY", "idempotency_key": "quickstart-put-0001",
  "text": "Sync review.\n\nPriya Raman owns Sync Engine.\n"}'

# 3. run the model steps (Level 2, `tks agent`): lease work items, ask a model, submit, reconcile
cat > agent.toml <<EOF
state_dir = "$HOME/tks-agent-state"
[client]
mode = "http"
url = "http://127.0.0.1:8765"
[transport]
type = "command"          # or queue | fixture | http (docs/examples/)
command = ["my-llm-cli", "--json"]
EOF
chmod 600 agent.toml
tks agent --config agent.toml run notes/                 # ingest files, drain every work item, reconcile, write a report

# 4. ask and search: the same knowledge base through every door
tks ask   --db ~/tks-ws/out/tks.db --corpus ~/tks-ws/corpus priya owns            # CLI
tks search "sync engine" --db ~/tks-ws/out/tks.db --corpus ~/tks-ws/corpus
curl -s -H 'Content-Type: application/json' -X POST http://127.0.0.1:8765/v1/facts.ask -d '{"subject": "priya", "predicate": "owns"}'     # HTTP
curl -s -H 'Content-Type: application/json' -X POST http://127.0.0.1:8765/v1/facts.search -d '{"text": "sync engine"}'
```

MCP (an agent that speaks the Model Context Protocol over stdio; the client starts the process):

```json
{"mcpServers": {"tks": {"command": "tks", "args": ["mcp", "--workspace", "/home/me/tks-ws", "--read-only"]}}}
```

SDK (a Rust program; see `cargo doc -p tks-sdk --open`):

```rust
use tks_sdk::{ApiExt, Client, Tks, OpenOptions};
use tks_sdk::ops::FactsAskRequest;

let tks = Tks::open("/home/me/tks-ws", &OpenOptions::default())?;                // in process ...
let client = Client::new("http://127.0.0.1:8765")?.with_token(token);              // ... or over HTTP: the same `Api`
let a = client.run(&FactsAskRequest { subject: "priya".into(), predicate: "owns".into(), ..Default::default() })?;
```

### Architecture

```
 Level 2 (wrappers: they ask models; `tks agent` / `tks daily`)          Level 1 (this directory: never calls a model)
 -------------------------------------------------------------            ---------------------------------------------
  tks-agent  --- HTTP: POST /v1/<group>.<verb> ------------------------>  tks-http::Server  (threads per connection, limits, auth)
  an LLM agent --- MCP over stdio -------------------------------------->  tks-mcp::McpServer (22 daily tools; spec, legacy, poc)
  a Rust program --- tks-sdk::Client (HTTP)  or  tks-sdk::Tks (in process)       |  `dyn tks_sdk::Api`: call(operation, JSON) -> JSON | TksError
                                                                                 v
                                                                    tks-http::Owner: ONE thread owns the store, calls queue
                                                                                 v
                                                  tks-sdk::Tks  ->  tks-l1::Dispatcher  (operation table, request checks, error envelope)
                                                                                 v
                                      tks-engine / tks-tasks / tks-passes / tks-triage / tks-autopromote / tks-search  (the engine)
                                                                                 v
                                                       tks-store (SQLite, forward-only migrations)  +  tks-workspace (files, lock, clock, keys)
```

Every door ends in `Dispatcher::call`; none of them adds behaviour. `tests/transports.rs` of `tks-cli` runs one table of calls (every operation of the dispatcher, 50 today, with writes, replays and failures) through
the SDK, HTTP and MCP and requires equal answers.

### Configuration reference

`tks serve --workspace DIR [options]` (flags may also be written `--name=value`; an unknown flag is an error):

| flag | default | meaning |
|---|---|---|
| `--bind ADDR:PORT` (or `--host` + `--port`) | `127.0.0.1:8765` | where to listen; port `0` picks a free port, printed on the first stderr line |
| `--token-env VAR` | `TKS_HTTP_TOKEN` | environment variable holding the bearer token; an explicitly named variable that is unset is an error |
| `--token-file FILE` | | file holding the token; must not be readable by group or others (mode 0600) |
| `--allow-non-loopback` | off | allow a bind beyond loopback; this AND a token are required, the server refuses to start otherwise |
| `--read-only` | off | open the database read-only: every writing operation is `READ_ONLY` (403) |
| `--passes-config JSON` | `{}` | overrides of the work-item configuration (`{"relations": 1}`, chunk sizes); `TKS_PASSES_<NAME>` variables apply first |
| `--no-require-keys` | off | accept writing calls without an `idempotency_key` (legacy scenarios only) |
| `--rate-limit-per-minute N` | 0 (off) | per client address; `RATE_LIMITED` with `Retry-After: 5` |
| `--read-timeout-secs N` | 10 | time to receive one request (head and body) after its first byte |
| `--idle-timeout-secs N` | 60 | a silent keep-alive connection is closed after this |
| `--call-timeout-secs N` | 30 (0 = none) | longest wait for one operation; a call that outlives it answers `INTERNAL` (retryable), a queued call is skipped, a running one finishes and a retry with the same key replays it |
| `--max-connections N` | 256 | more are answered `RATE_LIMITED` and closed |
| `--grace-secs N` | 10 | how long SIGTERM / SIGINT wait for requests in flight |
| `--log-requests` | off | one stderr line per request: method, path without query, status, milliseconds; never a body, a header or a token |
| `--clock-file FILE` | wall clock | TESTS ONLY: the workspace clock is read from FILE (one timestamp), so a harness can lapse leases |

Fixed limits: request body 2 MiB (`TOO_LARGE` 413; the rest of a larger body is read and dropped so the client sees the answer), response 4 MiB (`TOO_LARGE`),
request head 32 KiB, `documents.put` text 1 MiB. Requests: `POST /v1/<operation>` with a JSON object (an empty body is `{}`); `GET /healthz` answers `{"ok":true}`
without authentication; anything else is `INVALID_REQUEST`. Every answer has `Cache-Control: no-store`; the status of an error is the `http_status` of
`spec/errors.json` (one test per code), `Retry-After` is set when the error carries `retry_after_seconds`.

`tks mcp --workspace DIR [--read-only] [--tools daily|owner|full|spec|legacy|all] [--list-unsupported] [--passes-config JSON] [--no-require-keys] [--clock-file FILE]`:
`daily` (default, SB-1) is the 8 answerer tools (`tks_recall`, `tks_search`, `tks_entity`, `tks_doc_diff`, `tks_commitments`, `tks_my_asks`,
`tks_documents`, `tks_document`); `owner` adds the 4 writing tools (`tks_add_document`, `tks_review_answer`, `tks_dismiss`, `tks_undo`) and
the 3 read tools they take ids from (`tks_query`, `tks_review_next`, `tks_events`); `full` is the 22 task-shaped tools, `tks_recall` first
(`tks-mcp/src/catalogue.rs`). The 3 profiles list each tool with the same entry and answer a call the same way; a
profile's texts name only its own tools (`class_every_tool_named_in_a_profile_text_is_in_the_profile`). `spec` lists the 69 tools of `spec/mcp-tools.json` whose
operation the workspace serves (`workspace.capabilities`); `legacy` is the 12 tools of the first MCP server; `all` adds them to the `tks_poc_*` extension tools. A failed call is a JSON-RPC error (-32000, message
`CODE: text`, the spec `Error` object in `error.data`). Inputs over a tool's `max_input_chars` are `TOO_LARGE`.

The workspace itself (`workspace.json`): `location`, `policies` (`privacy.blocked_flags`, `auto_promotion`, `lease`, `retention.idempotency_days`
default 7, ...), `poc` (corpus and out directories). Environment read by the command line only: `TKS_HTTP_TOKEN`, `TKS_PASSES_*`, and for the older commands
`TKS_CORPUS`, `TKS_DB`, `TKS_AUTO`, `TKS_DERIVE`, `TKS_LEASES`, `TKS_SOURCES*`, `TKS_ACTOR`; `TKS_SITE` names the site profile (`tks-site`), the one environment variable a library reads.

### Security notes

* **Loopback by default, no TLS.** The server binds `127.0.0.1`. Beyond loopback it needs `--allow-non-loopback` and a bearer token and refuses to start without both; there is no
  unauthenticated mode on another address. TLS is not built in: terminate it in a proxy or use an SSH tunnel; the SDK client speaks plain `http://` only.
* **Token.** `Authorization: Bearer <token>`, compared in constant time, from an environment variable or a 0600 file, never from an argument, never in a URL, a log line or an error body.
* **A token-less loopback server is hardened against the browser.** A body needs `Content-Type: application/json` (a web page cannot send that cross-origin without a preflight, and there is no
  CORS answer), and a `Host` header that is not a loopback name is `FORBIDDEN` (DNS rebinding). Chunked request bodies are refused.
* **stdio MCP has no authentication.** Whoever starts `tks mcp` owns the workspace with that process's privileges. Use `--read-only` for an agent that must not write. The MCP server never
  returns document text unless the operation does (`documents.get` with `include_text`).
* **Blocked flags.** A document carrying a flag the owner names in `privacy.blocked_flags` / `safety.blocked_flags` is withheld from outside lookups and non-local model transports
  by Level 2; Level 1 never sends text anywhere itself (it has no network or model code). The `possible_hr` flag is accepted on input and dropped.
* **Safe writes.** Writing calls carry idempotency keys (replay = no second effect, same key with another request = `IDEMPOTENCY_MISMATCH`); every public mutating operation is one transaction.
* **One writer per workspace.** A writable `tks serve` and a writable `tks mcp` take the exclusive advisory lock `<out_dir>/.workspace.lock` (`flock`) at start and hold it until they exit
  (SIGTERM / SIGINT, or end of stdin for MCP); the file then names the holder (`{"pid", "kind"}`). A second writable `tks serve` / `tks mcp` on the same workspace does not wait: it exits 2
  at once with one line, ``error: WORKSPACE_LOCKED: <lock path> is held by a writable `tks serve` (pid N); ...``. `--read-only` (or `read_only: true` in `workspace.json`) takes no lock, so
  read-only servers and MCP sessions run beside the writer (they open the database read-only and see its committed writes). The lock is advisory and per open file description, released
  by the kernel when the process dies (a SIGKILLed server leaves no stale lock; its leftover holder record is ignored and cleared by the next holder).
  * The **CLI maintenance commands** that write (`merge`, `split`, `alias_guard`, `rebind-facts`, `staged`, `precheck` apply / undo, `commitments fix` apply / undo, `commitments prune`,
    `passes links`, `tks backup`, ...) take the same lock with their existing wait (60 or 120 s; `tks backup --lock-timeout`, default 30 s) and work as before while no server runs.
    While a writable server holds the lock they wait that long and then fail with `WORKSPACE_LOCKED` without touching the workspace; stop the server first (or write through it).
  * **`tks agent` with an in-process client** (`[client] mode = "inprocess"`, the default) does not hold the lock for its life: its own post-passes, `redo` and commitment fixes take
    it per step from the same process, and `tks daily` starts several `tks agent` processes one after another, so a lifetime lock would refuse the daily run's own steps. Instead it
    refuses at start, with `WORKSPACE_LOCKED` naming the server's pid, when a live writable `tks serve` / `tks mcp` holds the lock: use `[client] mode = "http"` (or `--url`) to talk to
    that server. **`tks daily begin`** refuses the same way (`{"locked": true, ...}`, exit 3) instead of its backup and fixes timing out later; the run's own lock is
    `out/.daily.lock` (one run at a time) and its steps take `.workspace.lock` one at a time, so a daily run never waits for itself. The http client and `tks daily`'s
    recall check (`tks mcp --read-only`) are not refused.
* **One writer per host (opt-in).** The workspace lock is per workspace: two containers with different volumes, or a container and a native
  process on another path, both run. `--host-lock FILE` (or `TKS_HOST_LOCK=FILE`; empty = none) makes a writable `tks serve` / `tks mcp` also take an exclusive
  non-blocking `flock` on FILE for its life, after the workspace lock. A second writable server on ANY workspace naming the same file (same inode: the same path, a
  hard link, or one host file bind-mounted into several containers) exits 2 at once with ``error: HOST_LOCKED: FILE is held by another writable TotalRecall on this
  host (`tks serve`, workspace W, pid N in its own pid namespace, hostname H); ...``. `--read-only` sessions take none. FILE must already exist as a regular file and is
  never created, so a missing bind mount (docker then makes a directory) fails loudly instead of locking a container-private file. Put it on a LOCAL filesystem (e.g.
  `/run/lock/totalrecall.lock` via `tmpfiles.d`): over NFS `flock` is emulated with byte-range locks or, with `nolock` / `local_lock`, silently client-local. Like the
  workspace lock it is released by the kernel on SIGKILL and gone after a reboot. Container wiring: `-e TKS_HOST_LOCK=/run/tks/host.lock -v
  /run/lock/totalrecall.lock:/run/tks/host.lock` (see `sprint/evidence/singleton-proposal.md`). In-process `tks agent` / `tks daily` do not check it yet.
* **Resource limits** above; a slow client is cut off after the read timeout; at most `--max-connections` connections.

### Development guide

```bash
cd rust
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings      # pedantic lints, no unwrap / expect / panic outside tests
cargo test --workspace                                                                # unit, class-level, integration and doc tests
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps -p tks-sdk -p tks-http -p tks-mcp     # rustdoc with compiled examples
cargo run -p conformance-rs -- --gate all                                              # the shared cases (conformance/cases)
cargo run -p conformance-rs -- --baseline conformance-baseline.json                    # the ratchet: per-function pass counts may not fall
cargo run -p conformance-rs --bin scenarios-rs -- --repo .. --l1                       # the executable scenarios through the dispatcher
```

**Disk and time.** A debug test build of the whole workspace (`cargo test --workspace --no-run`) is 8.0 GB of `target/debug` with
the dev profile of `Cargo.toml` (line tables only, none for dependencies); with full debuginfo it was 29 GB and filled a 30 GB disk.
Keep about 10 GB free for it (13 GB with a release build beside it). Running the whole suite takes ~25 min on 16 cores: while you work, run the crates you touch (`cargo test -q -p <crate>`) and
leave `--workspace` for the final check. Panics and `RUST_BACKTRACE=1` still name file:line; for a debugger session, build the crate with
full debuginfo: `CARGO_PROFILE_DEV_DEBUG=2 cargo test -p <crate>`. `conformance-rs --gate all` takes ~7 min in a debug build and
writes nothing into the checkout except `rust/conformance-results/` (ignored); the scale cases' generated corpora live under
`$TMPDIR/tks-conf-run-*` and are removed when it exits (`$TKS_CONF_PYTHON` names the interpreter when `python3` is not in
`/usr/bin:/bin`).

Every bug fix lands with a class-level regression test (`class_<what it guarantees>`): several synthetic variants that differ in
wording, names, dates, document kind and position, plus near misses that must not trigger the fix. Test data is invented
(names, `example.com` / `example.org` addresses, years 2029-2031).

**How to add an operation** (an operation is one row in `tks-l1` and everything else follows):

1. The operation in `spec/` (its request and result schemas, `mcp-tools.json` when it is a tool).
2. `crates/tks-l1/src/ops.rs`: an `OpDef` in `OPS` (required keys, optional keys, whether it writes, `Spec` or `Poc` shape) and an arm in `handle`.
3. `crates/tks-sdk/src/ops.rs`: a line in the `requests!` table and, if its result has a stable shape, a `result!` type. `every_operation_of_the_dispatcher_has_a_typed_request_with_the_same_keys` fails until you do.
4. MCP: nothing, when the operation is in `spec/mcp-tools.json`; an extension operation (`poc.*`) becomes a `tks_poc_*` tool by itself.
5. HTTP: nothing (`POST /v1/<operation>`).
6. A line in the table of `crates/tks-cli/tests/transports.rs` (it fails if an operation of `OPS` is missing) and, for new behaviour, a scenario or a conformance case.
