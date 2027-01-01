# TotalRecall (TKS): a temporal knowledge store for one person

TKS reads the documents you work with (meeting summaries, mail threads, tickets, chat threads, design documents) and keeps what they
say as **facts** (who owns what, status, target dates, dependencies), **commitments** (actions, decisions, risks with owner, due date
and who asked) and an **entity registry** (people, services, projects, teams, concepts and their aliases). Every row keeps its verbatim
quote and the document revision it came from. Answers are computed when you ask: the newest eligible statement of a slot wins,
contested values are shown with both sides, and every answer carries its source sentence.

Search finds a sentence; it does not know whether a later document replaced it, which version of a design doc said it, or who it asks
to do what. TKS answers "who owns X now", "what was the plan on 1 November", "how often did this date slip" and "what did people ask
me to do this week", with the quote behind each answer.

A language model is used only at ingest, through prompts TKS renders and validates; everything after an accepted answer is
deterministic code. The model is pluggable (`tks agent` transports: a command, an HTTP endpoint, a file queue).

## Build

Rust 1.89 or later, no other system dependency (SQLite is bundled).

```bash
cd rust
cargo build --release          # target/release/tks
cargo test --workspace         # unit, class and conformance tests
```

## Run

```bash
echo '{"people": {"me": {"type": "Person", "name": "Ada Brook", "aliases": ["Ada"]}},
       "services": {"billing": {"type": "Service", "name": "Billing Service", "aliases": ["billing"]}}}' > seed.json   # you, and what you track
tks --workspace ~/tks-ws init --seed seed.json --owner me       # an empty workspace whose owner (policies.poc.owner) is you
tks agent --workspace ~/tks-ws add notes.md                     # one document
cp docs/examples/tks-agent.command-stdin.toml ~/tks-ws/tks-agent.toml && chmod 600 ~/tks-ws/tks-agent.toml   # then set argv
tks agent --config ~/tks-ws/tks-agent.toml run                  # extract it with the configured model transport
tks --workspace ~/tks-ws recall "who owns the billing migration?"
tks --workspace ~/tks-ws asks                                   # what people asked you to do, overdue first
tks --workspace ~/tks-ws entity "Billing Service"               # relations, open actions, decisions, timeline
tks --workspace ~/tks-ws history slips --since 2030-01-01       # every target-date change in a window
tks mcp --workspace ~/tks-ws                                    # stdio MCP server with the daily tools
tks serve --workspace ~/tks-ws                                  # HTTP API (docs/api.md), bound to 127.0.0.1
```

As a container (one writable instance per host, with a host lock; volumes, token, MCP, daily runs, backups):
[docs/container.md](docs/container.md).

```bash
docker compose up -d --build                                    # after creating the host lock file and secrets/tks_token
```

`tks` with no argument lists every command. `tks init ~/tks-ws` is the same as `tks --workspace ~/tks-ws init`. `asks` answers for
the workspace owner: without `--owner` at init, pass `--person ID` or set `"policies": {"poc": {"owner": "ID"}}` in
`~/tks-ws/workspace.json` (ID an entity of `seed.json`; docs/workspace-config.md). Example model-transport configurations are in
`docs/examples/` (the `[transport]` keys: docs/workspace-config.md section 9); without a transport, answer the prompts yourself with
`tks agent next` / `answer` (docs/sop/drain.md, procedure C). Undo files of the maintenance commands: docs/undo-files.md.

## Container

`docker build -t totalrecall .` builds a small non-root image of the `tks` server. [docs/container.md](docs/container.md) covers
running one instance per host (a fixed container name plus the host lock, a bind-mounted host file), the token secret, the volumes,
a read-only side-car, MCP through `docker exec -i`, daily runs and backups.

## Daily ingest and sources

`tks daily` runs an unattended ingest: it locks the workspace, backs it up, lists new items of every configured source, fetches the
ones an agent (or you) takes, adds and extracts them, and writes a short digest. Sources are configured in
`<workspace>/config/pull_sources.json`. TKS reads a **drop folder** of exported documents itself; every other source (a mailbox, a
ticket queue, a chat workspace) is a **source adapter**, an external command speaking the small JSON-lines protocol of
[spec/source-adapter.md](spec/source-adapter.md). Write an adapter for your systems in any language and name it in the
configuration; see [docs/sop/daily.md](docs/sop/daily.md) for the run procedure.

Organisation-specific words (your mail domain, your document tools, the word your team writes before a ticket number, the shapes of
your infrastructure identifiers) come from an optional **site profile**, a JSON file named by `TKS_SITE`
(`rust/crates/tks-site`; every key: [spec/site-profile.md](spec/site-profile.md)). Without one only the generic rules apply.

## Layout

| path | what |
|---|---|
| `rust/` | the implementation: a Cargo workspace whose `tks` binary is the CLI, the HTTP and MCP servers, the agent and the daily run |
| `spec/` | the interface: JSON schemas of the protocol, config and tool shapes (tested against the code), the source-adapter protocol, the site profile, OpenAPI, errors, DDL ([spec/README.md](spec/README.md)); `python3 spec/validate.py` checks it |
| `conformance/` | language-neutral function cases and scenarios the implementation is checked against ([conformance/README.md](conformance/README.md)) |
| `docs/` | the design overview ([docs/DESIGN.md](docs/DESIGN.md)), the API ([docs/api.md](docs/api.md)), MCP tools, workspace configuration, document format, word lists, design notes, the daily-run procedure, the container image ([docs/container.md](docs/container.md)), example configurations |
| `Dockerfile`, `compose.yaml`, `docker/` | the container image and its compose file ([docs/container.md](docs/container.md)) |

## Privacy

The repository holds code, the spec and synthetic tests only. A workspace holds your documents and its database; keep it out of any
repository (`.gitignore` refuses `*.db` and workspace directories). Pulled documents (`tks daily`) are screened by exclusion rules
(`config/excludes.toml`): a match, a `[secrets]` one included, is not written at all. Every other way in (`tks agent add`, `ingest`,
`run PATH`, and Level 1 `documents.put` over HTTP, MCP or the SDK) replaces each known secret shape (AWS access key id, private key
block, password / secret key / api key line, bearer token, and the workspace's own `[secrets]` patterns) with `[REDACTED]` before
anything is stored; only the count is reported.
