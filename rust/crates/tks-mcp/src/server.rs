//! The JSON-RPC loop and the MCP methods of `tks/mcp_server.py` (`handle`, `Session`, `tool_result`, `main`).

use crate::catalogue::{Catalogue, server_info};
use crate::minischema;
use crate::render::{Renderers, cap, render};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::io::{BufRead, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tks_core::ErrorCode;
use tks_sdk::{Api, TksError};

/// Protocol versions this server speaks, newest first (`structuredContent` exists from 2025-06-18).
pub const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

// RC-4, AG-1: the answering guidance every client reads at `initialize` (general rules, no example of any data set). AG-1: read the
// full text of the top documents, the newest included; answer every part, newest state first; no absence claim unread. SB-1: each
// profile's text names only tools it lists (the slot sentence and the review sentence are the parts that name other tools).
macro_rules! guidance_head {
    () => {
        "TKS: a personal knowledge store of facts, commitments and entities from documents; every answer carries its quote. \
Start a question with tks_recall: it runs several searches and returns cited evidence. Then read the full text (tks_document with \
include_text) of the 3 to 5 most relevant documents, always including the newest one on the topic, and answer every part of the question \
(facts, decisions, dates, owners, reasons, current status), newest state first. Before calling an item open, overdue or absent, read the \
newest document on it and the later rows on it (tks_recall `later`, or tks_search with `since`). Give a `doc` filter only for a document the question names. "
    };
}
macro_rules! guidance_tail {
    () => {
        "Keep tks_recall's default limit (its page is sized by bytes, and a smaller \
limit is raised). A question that asks for a list, several items, an owner, a date, what changed or about several sources: read every group of \
the page and its `newest status` lines, then read the next page (tks_recall with the page's `cursor`) or call tks_recall again for each \
subject or document a part of the question names (`also matched` lists documents that did not fit); a row marked [closed by ...], \
[updated by ...] or [newer state in ...] is not the current state, and a `later on <object>` line or mark is other news of that \
object, not that row's state, and an `other item:` line is another item's row; a document diff shows only what changed, so read that document's \
other rows for what still stands. When nothing on point comes back, say \"not found\" and what you searched; do not state that a fact \
does not exist."
    };
}
macro_rules! slot_full {
    () => {
        "Use tks_ask / tks_history / tks_timeline for one slot's value and how it changed. "
    };
}
macro_rules! slot_answer {
    () => {
        "For one slot's value and how it changed, read the `answer` of tks_recall (the newest value, then every value with when it was stated). "
    };
}
macro_rules! review {
    () => {
        " tks_review_next lists the questions only the owner can answer."
    };
}
/// The guidance of `full` and of the reference's catalogues (`spec`, `legacy`, `all`), unchanged.
const INSTRUCTIONS: &str = concat!(guidance_head!(), slot_full!(), guidance_tail!(), review!());
/// SB-1: the `owner` profile's guidance (no `tks_ask` / `tks_history` / `tks_timeline`).
const INSTRUCTIONS_OWNER: &str = concat!(guidance_head!(), slot_answer!(), guidance_tail!(), review!());
/// SB-1: the `daily` profile's guidance (the answerer tools only).
const INSTRUCTIONS_DAILY: &str = concat!(guidance_head!(), slot_answer!(), guidance_tail!());

/// The `initialize` instructions of the catalogue `which`.
#[must_use]
pub fn instructions(which: &str) -> &'static str {
    match which {
        "daily" => INSTRUCTIONS_DAILY,
        "owner" => INSTRUCTIONS_OWNER,
        _ => INSTRUCTIONS,
    }
}

/// A recall asked with `full: true` (RC-14): its structuredContent is the page itself, not the row index. A render key, never sent to
/// a backend, so not one of `tks_recall::READ_SOURCES` (D3F-2).
const RECALL_FULL: &str = "facts.recall.full";
/// The render key of a lean `tks_search` result (RC-1): rendered by `tks_recall::render_search`. Never sent to a backend, so not one
/// of `tks_recall::READ_SOURCES` (D3F-2).
const SEARCH_LEAN: &str = "facts.search.lean";
/// The text block of a recall or lean search (its own rendering, longer than the reference's cap of the other tools).
const LEAN_TEXT_CAP: usize = tks_recall::SEARCH_TEXT_CAP;

/// What one client negotiated. Without an `initialize` the newest protocol applies.
#[derive(Debug)]
pub struct Session {
    protocol: AtomicUsize,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            protocol: AtomicUsize::new(0),
        }
    }
}

impl Session {
    /// The client's version when this server speaks it, else the newest (MCP lifecycle).
    pub fn negotiate(&self, requested: Option<&Value>) -> &'static str {
        let i = requested
            .and_then(Value::as_str)
            .and_then(|r| PROTOCOL_VERSIONS.iter().position(|p| *p == r))
            .unwrap_or(0);
        self.protocol.store(i, Ordering::Relaxed);
        PROTOCOL_VERSIONS[i]
    }

    #[must_use]
    pub fn protocol(&self) -> &'static str {
        PROTOCOL_VERSIONS[self.protocol.load(Ordering::Relaxed)]
    }

    /// `structuredContent` is in the protocol (2025-06-18 and later)
    #[must_use]
    pub fn structured(&self) -> bool {
        self.protocol() >= "2025-06-18"
    }
}

fn lean_cap(text: &str) -> String {
    lean_cap_at(text, LEAN_TEXT_CAP)
}

fn lean_cap_at(text: &str, n: usize) -> String {
    tks_textnorm::clip_ellipsis(text, n)
}

/// D28: `text` cut to at most `n` bytes at a character boundary, ending with `…` (3 of the `n` bytes) when it is cut. The recall text
/// block is held to `tks_recall::PAGE_BYTES`, a byte budget (the page is sized by bytes when it is built), so it is cut by bytes too.
fn clip_bytes(text: &str, n: usize) -> String {
    if text.len() <= n {
        return text.to_string();
    }
    let mut end = n.saturating_sub('\u{2026}'.len_utf8());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\u{2026}", &text[..end])
}

/// D28: the longest request line `serve` reads, in bytes, without its newline: 2 MiB, the same limit as the L1 `limits.request_bytes`
/// and the HTTP request body (docs/api.md, docs/mcp-tools.md "Request lines"). A longer line is answered `TOO_LARGE` and skipped
/// without being held in memory.
pub const MAX_LINE_BYTES: usize = 2 * 1024 * 1024;

/// A JSON-RPC error without `data` (the framing refusals -32700 / -32600, and -32601).
fn rpc_error(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// D28: the answer to a line of more than [`MAX_LINE_BYTES`] bytes (`n` bytes): -32000 with the `TOO_LARGE` envelope, id null (the line
/// is not read, so its id is unknown).
fn too_large(n: usize) -> Value {
    let e = TksError::new(
        ErrorCode::TooLarge,
        format!("a request line is limited to {MAX_LINE_BYTES} bytes (2 MiB); this line has {n}"),
    );
    json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32000, "message": format!("{}: {}", e.code, e.message), "data": envelope(&e)}})
}

/// D28: the next line of `input` into `buf` (without its newline), reading at most `max` bytes of it into memory. `None` at the end of
/// the input; `Some(Err(n))` for a line of `n > max` bytes, which was read through to its newline and dropped (`buf` empty).
fn read_bounded(
    input: &mut impl BufRead,
    buf: &mut Vec<u8>,
    max: usize,
) -> std::io::Result<Option<Result<(), usize>>> {
    buf.clear();
    let mut seen = 0usize;
    let mut any = false;
    loop {
        let chunk = match input.fill_buf() {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if chunk.is_empty() {
            break;
        }
        any = true;
        let newline = chunk.iter().position(|b| *b == b'\n');
        let take = newline.unwrap_or(chunk.len());
        if seen.saturating_add(take) <= max {
            buf.extend_from_slice(&chunk[..take]);
        } else {
            buf.clear();
        }
        seen = seen.saturating_add(take);
        input.consume(take + usize::from(newline.is_some()));
        if newline.is_some() {
            break;
        }
    }
    if !any {
        return Ok(None);
    }
    Ok(Some(if seen > max { Err(seen) } else { Ok(()) }))
}

/// An MCP server over one backend and one catalogue.
pub struct McpServer {
    api: Arc<dyn Api>,
    which: &'static str,
    renderers: Renderers,
}

impl std::fmt::Debug for McpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpServer")
            .field("catalogue", &self.catalogue().which)
            .finish_non_exhaustive()
    }
}

fn bad(message: String, tool: &Value) -> TksError {
    let mut e = TksError::new(ErrorCode::InvalidRequest, message);
    e.details = Some(json!({"tool": tool}));
    e
}

/// The request key a schema issue is about, written as the dispatcher writes `details.path`: the pointer `/actor/id` as `actor.id`, and
/// for an unknown or missing property the property itself.
fn issue_key(pointer: &str, message: &str) -> String {
    let mut parts: Vec<String> = pointer
        .split('/')
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect();
    for lead in ["unknown property ", "missing required property "] {
        if let Some(q) = message.strip_prefix(lead) {
            parts.push(q.trim_matches(|c| c == '\'' || c == '"').to_string());
        }
    }
    parts.join(".")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::with_capacity(64), |mut acc, b| {
        let _ = write!(acc, "{b:02x}");
        acc
    })
}

/// The envelope with the reference's key order and `details` null when empty.
fn envelope(e: &TksError) -> Value {
    let mut env = e.envelope();
    if let Some(m) = env.as_object_mut()
        && m.get("details")
            .is_some_and(|d| d.as_object().is_some_and(Map::is_empty))
    {
        m.insert("details".into(), Value::Null);
    }
    env
}

impl McpServer {
    /// `which` is one of [`crate::CATALOGUES`]; `None` for another name.
    #[must_use]
    pub fn new(api: Arc<dyn Api>, which: &str) -> Option<Self> {
        Some(Self {
            api,
            which: crate::catalogue::CATALOGUES.iter().find(|c| **c == which)?,
            renderers: Renderers::default(),
        })
    }

    /// The renderers of the other port packages (history, revision page, my asks).
    #[must_use]
    pub fn with_renderers(mut self, r: Renderers) -> Self {
        self.renderers = r;
        self
    }

    #[must_use]
    pub fn catalogue(&self) -> &'static Catalogue {
        // `new` accepted the name, so the catalogue exists; an empty one only if the compiled-in spec failed to parse
        Catalogue::get(self.which).unwrap_or_else(|| Catalogue::empty())
    }

    /// `Catalogue.request`: (operation, request) of a call, or `INVALID_REQUEST` (unknown tool, arguments the schema refuses).
    pub fn request(&self, name: &Value, args: &Value) -> Result<(&'static str, Value), TksError> {
        let Some(tool) = name.as_str().and_then(|n| self.catalogue().tool(n)) else {
            let shown = tks_core::pyval::py_repr(name);
            return Err(bad(format!("unknown tool {shown}"), name));
        };
        let Some(a) = args.as_object() else {
            return Err(bad("arguments must be a JSON object".into(), name));
        };
        // D26: a null argument is the same as leaving it out, as the dispatcher reads it
        let a: &Map<String, Value> = &a
            .iter()
            .filter(|(_, v)| !v.is_null())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let args = &Value::Object(a.clone());
        let errs = minischema::validate(args, &tool.schema);
        if !errs.is_empty() {
            let issues: Vec<Value> = errs
                .iter()
                .take(20)
                .map(|(p, m)| {
                    json!({"path": p, "code": "SCHEMA_VIOLATION", "severity": "error", "message": m.chars().take(300).collect::<String>(), "fix": null})
                })
                .collect();
            let first = issues[0]["message"].as_str().unwrap_or_default().to_string();
            let mut e = bad(
                format!("{}: arguments do not match the input schema: {first}", tool.name),
                name,
            );
            // UA-1: an argument the tool does not take is refused, and the refusal names what it takes and which tools take that key
            // (a key outside the advertised properties, whichever issue the schema reports for it: `unknown property`, or a `oneOf`
            // that no branch matches)
            if let Some(hint) = self.catalogue().unknown_argument_hint(tool, a) {
                e.message.push_str(&hint.text);
                e.details =
                    Some(json!({"tool": name, "accepted": hint.accepted, "elsewhere": hint.elsewhere}));
            }
            // D26: the refusal names the argument in `details.path`, as the dispatcher does (`actor.id`, `limit`)
            if let Some(m) = e.details.as_mut().and_then(Value::as_object_mut) {
                // the order the dispatcher refuses in: an unknown argument first, then a missing one, then the first other issue
                let first = errs
                    .iter()
                    .find(|(p, m)| p.is_empty() && m.starts_with("unknown property "))
                    .or_else(|| {
                        errs.iter()
                            .find(|(p, m)| p.is_empty() && m.starts_with("missing required property "))
                    })
                    .unwrap_or(&errs[0]);
                // a rule over several arguments (a root `oneOf`: exactly one of two) names the first, as the dispatcher does
                let key = Some(issue_key(&first.0, &first.1))
                    .filter(|k| !k.is_empty())
                    .or_else(|| {
                        tool.schema
                            .pointer("/oneOf/0/required/0")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    });
                if let Some(k) = key {
                    m.insert("path".into(), json!(k));
                }
            }
            e.issues = issues;
            return Err(e);
        }
        let mut req = tool.args.apply(a);
        if self.catalogue().derive_keys.contains(&tool.name)
            && !req.get("idempotency_key").is_some_and(tks_core::pyval::truthy)
        {
            let rest: Map<String, Value> = a
                .iter()
                .filter(|(k, _)| *k != "idempotency_key")
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let canon = tks_core::pyjson::Dumps::default()
                .sorted(true)
                .dumps(&json!([tool.name, rest]));
            let key = format!("mcp-{}", &hex(&Sha256::digest(canon.as_bytes()))[..40]);
            req.insert("idempotency_key".into(), json!(key));
        }
        Ok((tool.operation, Value::Object(req)))
    }

    /// One tool call -> (operation, result).
    pub fn dispatch(&self, name: &Value, args: &Value) -> Result<(&'static str, Value), TksError> {
        let (op, mut req) = self.request(name, args)?;
        // RC-3: a recall is several read operations, run here
        if op == tks_recall::OPERATION {
            // RC-14: `full` keeps every field of the rows in structuredContent (default: the rows by id; the text has the claims)
            let full = req
                .as_object_mut()
                .and_then(|m| m.shift_remove("full"))
                .is_some_and(|v| v == Value::Bool(true));
            let empty = Map::new();
            let result = tks_recall::recall(&*self.api, req.as_object().unwrap_or(&empty))?;
            return Ok((if full { RECALL_FULL } else { op }, result));
        }
        // RC-1: the daily search answers lean rows unless `full` is set
        if crate::catalogue::is_daily_family(self.which) && name.as_str() == Some("tks_search") {
            let full = req
                .as_object_mut()
                .and_then(|m| m.shift_remove("full"))
                .is_some_and(|v| v == Value::Bool(true));
            // ST-4: an identifier only document text holds is found there
            let result = tks_recall::status::search_fallback(&*self.api, &req, self.api.call(op, &req)?);
            return Ok(if full {
                (op, result)
            } else {
                (SEARCH_LEAN, tks_recall::lean_search(&result))
            });
        }
        let mut result = self.api.call(op, &req)?;
        if name.as_str() == Some("tks_ingest")
            && let Some(m) = result.as_object_mut()
            && m.contains_key("prompt")
        {
            let p = m.shift_remove("prompt").unwrap_or(Value::Null);
            let n = p.as_str().map_or(0, |t| t.chars().count());
            m.insert("prompt_chars".into(), json!(n));
        }
        Ok((op, result))
    }

    /// `tool_result`: `structuredContent` + a short text, or the JSON text alone for a client older than 2025-06-18.
    #[must_use]
    pub fn tool_result(&self, op: &str, result: Value, session: &Session) -> Value {
        if !session.structured() {
            return json!({"content": [{"type": "text", "text": tks_core::pyjson::dumps_indent(&result, 1)}]});
        }
        let recall = op == tks_recall::OPERATION || op == RECALL_FULL;
        let text = if recall {
            // RC-13: the page is sized by bytes when it is built; this only guards the text block
            clip_bytes(&tks_recall::render(&result), tks_recall::PAGE_BYTES)
        } else if op == SEARCH_LEAN {
            lean_cap(&tks_recall::render_search(&result))
        } else if tks_l1::op_def(op).is_some_and(|d| d.mutating) {
            cap(&tks_core::pyjson::dumps_compact(&result, false))
        } else {
            render(op, &result, &self.renderers)
        };
        let mut out = json!({"content": [{"type": "text", "text": text}]});
        if op == tks_recall::OPERATION {
            out["structuredContent"] = tks_recall::index(&result);
        } else if result.is_object() {
            out["structuredContent"] = result;
        }
        out
    }

    /// One JSON-RPC message -> its answer (`None` for a notification). D28: a message without a string `method` is -32600.
    pub fn handle(&self, msg: &Value, session: &Session) -> Option<Value> {
        let id = msg.get("id").cloned().unwrap_or(Value::Null);
        let Some(method) = msg.get("method").and_then(Value::as_str) else {
            return Some(rpc_error(
                &id,
                -32600,
                "invalid request: `method` must be a string",
            ));
        };
        let params = msg.get("params").filter(|p| tks_core::pyval::truthy(p));
        match method {
            "initialize" => {
                let v = session.negotiate(params.and_then(|p| p.get("protocolVersion")));
                return Some(json!({"jsonrpc": "2.0", "id": id, "result": {
                    "protocolVersion": v, "capabilities": {"tools": {"listChanged": false}}, "serverInfo": server_info(),
                    "instructions": instructions(self.which)}}));
            }
            "ping" => return Some(json!({"jsonrpc": "2.0", "id": id, "result": {}})),
            m if m.starts_with("notifications/") => return None,
            "tools/list" => {
                return Some(
                    json!({"jsonrpc": "2.0", "id": id, "result": {"tools": self.catalogue().listing()}}),
                );
            }
            "tools/call" => {
                let empty = Value::Object(Map::new());
                let p = params.unwrap_or(&empty);
                let name = p.get("name").cloned().unwrap_or(Value::Null);
                let args = p
                    .get("arguments")
                    .filter(|a| tks_core::pyval::truthy(a))
                    .unwrap_or(&empty);
                return Some(match self.dispatch(&name, args) {
                    Ok((op, result)) => {
                        json!({"jsonrpc": "2.0", "id": id, "result": self.tool_result(op, result, session)})
                    }
                    Err(e) => {
                        let code = if e.code == "INVALID_REQUEST" {
                            -32602
                        } else {
                            -32000
                        };
                        json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": format!("{}: {}", e.code, e.message), "data": envelope(&e)}})
                    }
                });
            }
            _ => {}
        }
        let shown = tks_core::pyval::py_repr(&Value::String(method.to_string()));
        Some(rpc_error(&id, -32601, &format!("unknown method {shown}")))
    }

    /// D28: one request line (its bytes, without the newline) -> its answer. A blank line and a notification get none; a line that is
    /// not UTF-8 JSON is -32700, a JSON value that is not an object (a batch array included: batches are not supported) is -32600, both
    /// with id null.
    pub fn handle_line(&self, line: &[u8], session: &Session) -> Option<Value> {
        let Ok(text) = std::str::from_utf8(line) else {
            return Some(rpc_error(
                &Value::Null,
                -32700,
                "parse error: the line is not UTF-8",
            ));
        };
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        match tks_core::json::parse_str(text) {
            Ok(msg @ Value::Object(_)) => self.handle(&msg, session),
            Ok(Value::Array(_)) => Some(rpc_error(
                &Value::Null,
                -32600,
                "invalid request: batches are not supported; send one JSON object per line",
            )),
            Ok(_) => Some(rpc_error(
                &Value::Null,
                -32600,
                "invalid request: a request is a JSON object",
            )),
            Err(_) => Some(rpc_error(
                &Value::Null,
                -32700,
                "parse error: the line is not JSON",
            )),
        }
    }

    /// Serve newline-delimited JSON-RPC until the input ends: one answer line per request, written as `json.dumps(response)`. D28:
    /// every line but a blank one and a notification is answered ([`Self::handle_line`]); a line over [`MAX_LINE_BYTES`] is answered
    /// `TOO_LARGE` without being held in memory, and the next line is served.
    pub fn serve(&self, mut input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
        let session = Session::default();
        let mut buf = Vec::new();
        while let Some(line) = read_bounded(&mut input, &mut buf, MAX_LINE_BYTES)? {
            let answer = match line {
                Ok(()) => self.handle_line(&buf, &session),
                Err(n) => Some(too_large(n)),
            };
            if let Some(r) = answer {
                let mut text = tks_core::pyjson::dumps(&r);
                text.push('\n');
                output.write_all(text.as_bytes())?;
                output.flush()?;
                // the read state the call replaced is freed now, between requests, not inside the next one
                tks_sdk::collect_garbage();
            }
        }
        Ok(())
    }
}
