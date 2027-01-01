//! `tks-mcp`: the MCP server of TKS Level 1 over stdio (JSON-RPC 2.0, one message per line), the port of `tks/mcp_server.py` and
//! `tks/mcp_daily.py`.
//!
//! Catalogues (`--tools`, 6): `daily` (the default: the 8 answerer tools), `owner` (the answerer tools, the owner's 4 writing tools and
//! the 3 read tools they take ids from: 15), `full` (the 21 task-shaped tools of the reference's daily catalogue and `tks_recall`: 22),
//! `spec` (one tool per operation plus `tks_poc_*`), `legacy` (the 17 proof-of-concept tools), `all` (spec + legacy). Every tool states
//! all 4 annotation hints (D29).
//! Arguments are validated against the tool's input schema (`minischema`); a failure is a JSON-RPC error whose `data` is the spec `Error`
//! envelope, code -32602 for `INVALID_REQUEST` and unknown tools, -32000 otherwise. A mutating daily or legacy tool called without an
//! `idempotency_key` gets one derived from the tool name and the arguments (`mcp-` + 40 hex of SHA-256), so the same call twice is one write.
//! Results: `structuredContent` is the operation result and the text block a short rendering (`render`); a client that negotiates a
//! protocol older than 2025-06-18 gets the whole result as JSON text instead.
//!
//! There is no authentication on stdio: the process that starts the server owns it; open the workspace read-only for an agent that must
//! not write.

mod catalogue;
/// The validator lives in `tks-schema` (shared with the tests that check real outputs against `spec/schemas/`).
use tks_schema::minischema;
mod render;
mod server;

pub use catalogue::{
    ArgMap, CATALOGUES, Catalogue, DAILY_TOOLS, HINTS, KEY_PATTERN, OWNER_TOOLS, RECALL_DESCRIPTION,
    SEARCH_DESCRIPTION, TOP_LEVEL_REFUSED, Tool, UnknownArgumentHint, advertised, hints, is_daily_family,
    named_tools, server_info, unknown_catalogue,
};
pub use minischema::{Issues, validate};
pub use render::{External, Renderers, TEXT_CAP, render};
pub use server::{MAX_LINE_BYTES, McpServer, PROTOCOL_VERSIONS, Session, instructions};
