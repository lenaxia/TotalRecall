# TKS interface spec (schema-first)

Language-independent definition of the TKS interfaces. Start with [docs/api.md](../docs/api.md) (Level-1 operations, HTTP),
[source-adapter.md](source-adapter.md) (the source-adapter protocol), [docs/mcp-tools.md](../docs/mcp-tools.md) (MCP tools),
[pull-config.md](pull-config.md), [site-profile.md](site-profile.md), [docs/workspace-config.md](../docs/workspace-config.md) and
[docs/document-format.md](../docs/document-format.md).

The per-area schemas `schemas/<area>/*.schema.json` (`adapter`, `config`, `doc`, `mcp`, `api`) follow the code and are tested
against what it really reads and writes (`validate_files.py`, and the `spec_*` tests of the Rust crates). The flat
`schemas/*.json`, `openapi.yaml`, `mcp-tools.json` and `sdk/` are the earlier schema-first design: they also describe operations the
server does not serve (it answers `UNSUPPORTED`), and where they disagree with an area schema, the area schema is the one the code
implements.

| path | what |
|---|---|
| `schemas/*.json` | JSON Schema 2020-12, one per object and per operation payload (normative) |
| `schemas/cli/*.schema.json` | the JSON answers of `tks daily postpass` and `tks agent redo` (D55, D56); tested like the other area schemas |
| `openapi.yaml` | OpenAPI 3.1 HTTP binding (RPC style, `POST /v1/<group>.<verb>`) |
| `mcp-tools.json` | MCP tool catalogue (name, schemas, hints, size limits) |
| `errors.json` | error registry with machine-readable fix hints |
| `ddl/sqlite.sql`, `ddl/postgres.sql` | logical storage schema and invariants |
| `sdk/python.pyi`, `sdk/rust_traits.rs.txt` | typed SDK signatures (generated from the schemas) |
| `examples/valid`, `examples/invalid`, `examples/scenarios` | one valid and one invalid example per schema; end-to-end transcripts |
| `validate.py` | `python3 spec/validate.py` validates everything and checks cross-file consistency |
| `tools/` | authoring aid: `python3 spec/tools/gen_spec.py` regenerates schemas, examples, openapi, mcp tools, SDK stubs from compact definitions. The generated files are the normative artifacts. |
