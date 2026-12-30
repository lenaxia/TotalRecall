# TKS interface spec (schema-first)

Normative, language-independent definition of the TKS core interface. Start with `docs/INTERFACE.md`.

| path | what |
|---|---|
| `schemas/*.json` | JSON Schema 2020-12, one per object and per operation payload (normative) |
| `openapi.yaml` | OpenAPI 3.1 HTTP binding (RPC style, `POST /v1/<group>.<verb>`) |
| `mcp-tools.json` | MCP tool catalogue (name, schemas, hints, size limits) |
| `errors.json` | error registry with machine-readable fix hints |
| `ddl/sqlite.sql`, `ddl/postgres.sql` | logical storage schema and invariants |
| `sdk/python.pyi`, `sdk/rust_traits.rs.txt` | typed SDK signatures (generated from the schemas) |
| `examples/valid`, `examples/invalid`, `examples/scenarios` | one valid and one invalid example per schema; end-to-end transcripts |
| `validate.py` | `python3 spec/validate.py` validates everything and checks cross-file consistency |
| `tools/` | authoring aid: `python3 spec/tools/gen_spec.py` regenerates schemas, examples, openapi, mcp tools, SDK stubs from compact definitions. The generated files are the normative artifacts. |
