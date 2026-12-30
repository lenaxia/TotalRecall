//! `tools/pull/mcp_read.py`: call ONE read-only tool of a stdio MCP server (JSON-RPC lines over the child's stdin / stdout). The tool
//! must be on the read-only allowlist of its server, a tool that takes an `action` only its read actions, and the arguments the
//! policy names as changing the source are refused before the server is started.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::LazyLock;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::pyrx::{Regex, S};

/// The read-only policy of the MCP servers a source adapter reads: per server the tools it may call, per tool that takes an
/// `action` the actions that only read, and the arguments no call may carry. Nothing is allowed by default; an adapter brings its
/// own policy (`spec/schemas/config/mcp-policy.schema.json`), with the arguments of its servers that would change the source:
///
/// ```json
/// {"servers": {"notes-mcp": ["notes_search", "notes_read"]},
///  "read_actions": {"notes-mcp": {"notes_admin": ["list", "get"]}},
///  "forbidden_args": ["mark_read"]}
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Policy {
    pub servers: Vec<(String, Vec<String>)>,
    pub read_actions: Vec<(String, String, Vec<String>)>,
    pub forbidden_args: Vec<String>,
}

impl Policy {
    /// A policy from its JSON form.
    pub fn from_json(v: &Value) -> Result<Self, McpError> {
        let bad = |m: &str| McpError::Refused(format!("MCP policy: {m}"));
        let o = v.as_object().ok_or_else(|| bad("must be an object"))?;
        if let Some(k) = o
            .keys()
            .find(|k| !matches!(k.as_str(), "servers" | "read_actions" | "forbidden_args"))
        {
            return Err(bad(&format!("unknown key {k:?}")));
        }
        let strs = |v: &Value, what: &str| -> Result<Vec<String>, McpError> {
            v.as_array()
                .ok_or_else(|| bad(&format!("{what} must be a list of strings")))?
                .iter()
                .map(|x| {
                    x.as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .ok_or_else(|| bad(&format!("{what} must be a list of non-empty strings")))
                })
                .collect()
        };
        let mut p = Self::default();
        if let Some(sv) = o.get("servers") {
            for (srv, tools) in sv.as_object().ok_or_else(|| bad("servers must be an object"))? {
                p.servers
                    .push((srv.clone(), strs(tools, &format!("servers.{srv}"))?));
            }
        }
        if let Some(ra) = o.get("read_actions") {
            for (srv, tools) in ra
                .as_object()
                .ok_or_else(|| bad("read_actions must be an object"))?
            {
                for (tool, acts) in tools
                    .as_object()
                    .ok_or_else(|| bad(&format!("read_actions.{srv} must be an object")))?
                {
                    p.read_actions.push((
                        srv.clone(),
                        tool.clone(),
                        strs(acts, &format!("read_actions.{srv}.{tool}"))?,
                    ));
                }
            }
        }
        if let Some(fa) = o.get("forbidden_args") {
            for a in strs(fa, "forbidden_args")? {
                if !p.forbidden_args.contains(&a) {
                    p.forbidden_args.push(a);
                }
            }
        }
        Ok(p)
    }

    /// The tools of `server`, `None` when the policy does not name it.
    #[must_use]
    pub fn tools(&self, server: &str) -> Option<&[String]> {
        self.servers
            .iter()
            .find(|(s, _)| s == server)
            .map(|(_, t)| t.as_slice())
    }
}

/// A failed call: refused by the allowlist, or the server failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpError {
    Refused(String),
    Failed(String),
}

impl std::fmt::Display for McpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(m) | Self::Failed(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for McpError {}

/// How long one request waits for its answer before the session gives up ([`Session::request`]).
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

/// One stdio MCP session. A thread reads the server's output lines, so a request that the server never answers fails after
/// [`REQUEST_TIMEOUT`] instead of blocking the caller (a hung Slack search stalled a whole listing, SL-2).
#[derive(Debug)]
pub struct Session {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    n: u64,
    timeout: Duration,
}

impl Session {
    /// Start `argv` (no shell); stderr is discarded.
    pub fn start(argv: &[String]) -> Result<Self, McpError> {
        let (prog, args) = argv
            .split_first()
            .ok_or_else(|| McpError::Failed("empty command".into()))?;
        let mut child = Command::new(prog)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| McpError::Failed(format!("{prog}: {e}")))?;
        let stdin = child.stdin.take();
        let stdout = BufReader::new(
            child
                .stdout
                .take()
                .ok_or_else(|| McpError::Failed("no stdout".into()))?,
        );
        let (tx, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in stdout.lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            stdin,
            lines,
            n: 0,
            timeout: REQUEST_TIMEOUT,
        })
    }

    /// The same session with another per-request timeout.
    #[must_use]
    pub fn with_timeout(mut self, t: Duration) -> Self {
        self.timeout = t;
        self
    }

    fn send(&mut self, msg: &Value) -> Result<(), McpError> {
        let w = self
            .stdin
            .as_mut()
            .ok_or_else(|| McpError::Failed("the MCP server closed its input".into()))?;
        writeln!(w, "{msg}")
            .and_then(|()| w.flush())
            .map_err(|e| McpError::Failed(format!("writing to the MCP server: {e}")))
    }

    /// A request; the answer with the same id (other lines are skipped).
    pub fn request(&mut self, method: &str, params: &Value) -> Result<Value, McpError> {
        self.n += 1;
        let id = self.n;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        let end = Instant::now() + self.timeout;
        loop {
            let line = match self
                .lines
                .recv_timeout(end.saturating_duration_since(Instant::now()))
            {
                Ok(l) => l,
                Err(RecvTimeoutError::Timeout) => {
                    return Err(McpError::Failed(format!(
                        "the MCP server did not answer {method} within {} s",
                        self.timeout.as_secs()
                    )));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(McpError::Failed("the MCP server closed its output".into()));
                }
            };
            let Ok(msg) = tks_core::json::parse_str(&line) else {
                continue;
            };
            if msg.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(e) = msg.get("error") {
                    return Err(McpError::Failed(format!(
                        "MCP error: {}",
                        e.get("message").map_or_else(String::new, crate::pyjson::py_str)
                    )));
                }
                return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }

    pub fn notify(&mut self, method: &str) -> Result<(), McpError> {
        self.send(&json!({"jsonrpc": "2.0", "method": method}))
    }

    /// `initialize` + `notifications/initialized`.
    pub fn initialize(&mut self, client: &str) -> Result<(), McpError> {
        self.request("initialize", &json!({"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": client, "version": "1"}}))?;
        self.notify("notifications/initialized")
    }

    pub fn close(mut self) {
        self.stdin.take();
        for _ in 0..50 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Check a call against the policy.
pub fn check(policy: &Policy, server: &str, tool: &str, arguments: &Value) -> Result<(), McpError> {
    let allowed = policy
        .tools(server)
        .ok_or_else(|| McpError::Refused(format!("no read-only allowlist for server {server:?}")))?;
    if !allowed.iter().any(|t| t == tool) {
        return Err(McpError::Refused(format!(
            "tool {tool:?} is not on the read-only allowlist of {server}"
        )));
    }
    if let Some((_, _, acts)) = policy
        .read_actions
        .iter()
        .find(|(s, t, _)| s == server && t == tool)
    {
        let a = arguments.get("action").and_then(Value::as_str);
        if !a.is_some_and(|a| acts.iter().any(|x| x == a)) {
            return Err(McpError::Refused(format!(
                "action {a:?} of {tool} is not on the read-only allowlist"
            )));
        }
    }
    let mut bad: Vec<&str> = policy
        .forbidden_args
        .iter()
        .map(String::as_str)
        .filter(|k| arguments.get(*k).is_some())
        .collect();
    bad.dedup();
    bad.sort_unstable();
    if !bad.is_empty() {
        return Err(McpError::Refused(format!(
            "argument(s) {bad:?} would change the source; refused"
        )));
    }
    Ok(())
}

/// `mcp_read.call`: the `tools/call` result of one allowlisted call; the server is the command named like the server.
pub fn call(policy: &Policy, server: &str, tool: &str, arguments: &Value) -> Result<Value, McpError> {
    check(policy, server, tool, arguments)?;
    let mut s = Session::start(&[server.to_string()])?;
    let res = s
        .initialize("tks-mcp-read")
        .and_then(|()| s.request("tools/call", &json!({"name": tool, "arguments": arguments})));
    s.close();
    res
}

/// One server's read-only session reused for many calls (a Slack listing makes tens of searches; a new server per call costs about a
/// second each). Every call is checked against the allowlists first; a failed call drops the session, and the next call starts a new one.
#[derive(Debug)]
pub struct Reader {
    policy: Policy,
    server: String,
    session: Option<Session>,
}

impl Reader {
    #[must_use]
    pub fn new(policy: &Policy, server: &str) -> Self {
        Self {
            policy: policy.clone(),
            server: server.to_string(),
            session: None,
        }
    }

    /// `tools/call` of one allowlisted tool.
    pub fn call(&mut self, tool: &str, arguments: &Value) -> Result<Value, McpError> {
        check(&self.policy, &self.server, tool, arguments)?;
        if self.session.is_none() {
            let mut s = Session::start(std::slice::from_ref(&self.server))?;
            s.initialize("tks-mcp-read")?;
            self.session = Some(s);
        }
        let Some(s) = self.session.as_mut() else {
            return Err(McpError::Failed("no session".into()));
        };
        let res = s.request("tools/call", &json!({"name": tool, "arguments": arguments}));
        if res.is_err()
            && let Some(s) = self.session.take()
        {
            s.close();
        }
        res
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if let Some(s) = self.session.take() {
            s.close();
        }
    }
}

static WRAPPER: LazyLock<Regex> =
    LazyLock::new(|| Regex::constant(r"^\s*<(untrusted_content_[0-9A-Za-z]+)>(.*)</\1>", S));

/// The payload inside `<untrusted_content_X>...</untrusted_content_X>`, so a script can parse the JSON. It stays data.
#[must_use]
pub fn unwrap(text: &str) -> String {
    let t: Vec<char> = text.chars().collect();
    match WRAPPER.match_at(&t, 0) {
        Some(m) => crate::pystr::strip(&m.text(&t, 2).unwrap_or_default()).to_string(),
        None => text.to_string(),
    }
}

/// The text blocks of a `tools/call` result, joined by newlines.
#[must_use]
pub fn text_of(res: &Value) -> String {
    res.get("content")
        .and_then(Value::as_array)
        .map(|blocks| {
            blocks
                .iter()
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                .map(|b| b.get("text").and_then(Value::as_str).unwrap_or(""))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> Policy {
        Policy::from_json(
            &json!({"servers": {"notes-mcp": ["notes_search", "notes_read"], "desk-mcp": ["desk_actions"]},
                                   "read_actions": {"desk-mcp": {"desk_actions": ["search", "get"]}},
                                   "forbidden_args": ["purge", "mark_read"]}),
        )
        .unwrap()
    }

    /// class `class_mcp_policy_refuses_every_other_tool`: only the listed tools of a listed server pass; every other tool of the
    /// server (a write tool, another read tool, a near-miss spelling), every tool of an unknown server and an argument that would
    /// change the source are refused before any server starts.
    #[test]
    fn class_mcp_policy_refuses_every_other_tool() {
        let p = policy();
        for t in ["notes_search", "notes_read"] {
            assert!(check(&p, "notes-mcp", t, &json!({"id": "N-2030"})).is_ok(), "{t}");
        }
        for t in [
            "notes_write",
            "notes_delete",
            "notes_list",
            "NOTES_READ",
            "notes_read ",
            "",
        ] {
            assert!(
                matches!(check(&p, "notes-mcp", t, &json!({})), Err(McpError::Refused(_))),
                "{t:?} must be refused"
            );
        }
        assert!(
            check(&p, "notes-mcp2", "notes_read", &json!({})).is_err(),
            "another server name"
        );
        assert!(
            check(&Policy::default(), "notes-mcp", "notes_read", &json!({})).is_err(),
            "nothing allowed by default"
        );
        for a in ["mark_read", "purge"] {
            assert!(
                check(&p, "notes-mcp", "notes_read", &json!({a: 1})).is_err(),
                "{a}"
            );
        }
        assert!(check(&p, "desk-mcp", "desk_actions", &json!({"action": "get"})).is_ok());
        for a in [json!({"action": "update"}), json!({}), json!({"action": "GET"})] {
            assert!(check(&p, "desk-mcp", "desk_actions", &a).is_err(), "{a}");
        }
        for bad in [
            json!([]),
            json!({"servers": []}),
            json!({"servers": {"x": [1]}}),
            json!({"other": {}}),
            json!({"read_actions": {"x": []}}),
            json!({"servers": {"x": [""]}}),
        ] {
            assert!(Policy::from_json(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_silent_server_times_out() {
        let argv = ["sh".to_string(), "-c".to_string(), "cat >/dev/null".to_string()];
        let Ok(s) = Session::start(&argv) else { return };
        let mut s = s.with_timeout(Duration::from_millis(300));
        let t0 = Instant::now();
        assert!(
            matches!(s.request("ping", &json!({})), Err(McpError::Failed(m)) if m.contains("did not answer"))
        );
        assert!(t0.elapsed() < Duration::from_secs(5));
        s.close();
    }

    #[test]
    fn unwrap_strips_the_untrusted_wrapper() {
        assert_eq!(
            unwrap("<untrusted_content_a1>{\"x\": 1}</untrusted_content_a1> notice"),
            "{\"x\": 1}"
        );
    }
}
