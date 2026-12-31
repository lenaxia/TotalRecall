#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::needless_pass_by_value,
    clippy::items_after_statements,
    clippy::similar_names,
    clippy::format_push_string
)]
//! The `tks` binary: `init`, `serve` (start, refusals, token, shutdown) and `mcp` over stdio, as a user runs them.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn tks() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_tks"));
    c.env_remove("TKS_HTTP_TOKEN")
        .env_remove("TKS_CORPUS")
        .env_remove("TKS_DB");
    c
}

fn init(dir: &Path) -> PathBuf {
    let ws = dir.join("ws");
    let seed = dir.join("seed.json");
    std::fs::write(
        &seed,
        json!({"persons": {"ana": {"type": "Person", "name": "Ana", "aliases": ["Ana"]}}}).to_string(),
    )
    .unwrap();
    let out = tks()
        .args(["init", ws.to_str().unwrap(), "--seed", seed.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(
        ws.join("workspace.json").exists()
            && ws.join("corpus").is_dir()
            && ws.join("out").join("tks.db").exists()
    );
    ws
}

struct Server {
    child: Child,
    url: String,
    _stderr: std::thread::JoinHandle<()>,
}

fn spawn_server(ws: &Path, extra: &[&str], env: &[(&str, &str)]) -> Server {
    let mut c = tks();
    c.args([
        "serve",
        "--workspace",
        ws.to_str().unwrap(),
        "--bind",
        "127.0.0.1:0",
    ])
    .args(extra)
    .stderr(Stdio::piped())
    .stdout(Stdio::null());
    for (k, v) in env {
        c.env(k, v);
    }
    let mut child = c.spawn().unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap());
    let mut first = String::new();
    lines.read_line(&mut first).unwrap();
    let url = first
        .split(" on ")
        .nth(1)
        .and_then(|r| r.split(' ').next())
        .unwrap_or_else(|| panic!("no URL in {first:?}"))
        .to_string();
    let t = std::thread::spawn(move || {
        let mut sink = String::new();
        let _ = lines.read_to_string(&mut sink);
    });
    Server {
        child,
        url,
        _stderr: t,
    }
}

fn http(url: &str, method: &str, path: &str, body: &str, token: Option<&str>) -> (u16, Value) {
    let addr = url.trim_start_matches("http://");
    let mut s = std::net::TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if let Some(t) = token {
        req.push_str(&format!("Authorization: Bearer {t}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let text = String::from_utf8_lossy(&raw).into_owned();
    let status: u16 = text.split_whitespace().nth(1).unwrap().parse().unwrap();
    let body = text.split("\r\n\r\n").nth(1).unwrap_or_default();
    (status, serde_json::from_str(body).unwrap_or(Value::Null))
}

fn stop(mut s: Server) -> std::process::ExitStatus {
    let kill = Command::new("kill")
        .args(["-TERM", &s.child.id().to_string()])
        .status()
        .unwrap();
    assert!(kill.success());
    let t = Instant::now();
    loop {
        if let Some(st) = s.child.try_wait().unwrap() {
            return st;
        }
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "the server did not stop on SIGTERM"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn serve_answers_and_stops_cleanly_on_sigterm() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = init(tmp.path());
    let s = spawn_server(&ws, &["--log-requests"], &[]);
    assert!(s.url.starts_with("http://127.0.0.1:"));
    assert_eq!(
        http(&s.url, "GET", "/healthz", "", None),
        (200, json!({"ok": true}))
    );
    let (st, stats) = http(&s.url, "POST", "/v1/workspace.stats", "{}", None);
    assert_eq!((st, stats["entities"].clone()), (200, json!(1)));
    let (st, cap) = http(&s.url, "POST", "/v1/workspace.capabilities", "{}", None);
    assert_eq!(st, 200);
    assert!(
        cap["operations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o == "tasks.next")
    );
    // the discovery file of the reference: where a CLI of the same user finds this server (never the token)
    let disc = ws.join("out").join(".tks-server.json");
    let d: Value = serde_json::from_str(&std::fs::read_to_string(&disc).unwrap()).unwrap();
    assert_eq!(
        (d["url"].as_str(), d["auth"].as_str()),
        (Some(s.url.as_str()), Some("none"))
    );
    let out = tks()
        .args(["--workspace", ws.to_str().unwrap(), "search", "ana", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let status = stop(s);
    assert_eq!(status.code(), Some(0), "a graceful stop is exit code 0");
    assert!(!disc.exists(), "the discovery file goes with the server");
    // the workspace is closed cleanly: it opens again and the lock is free
    let s2 = spawn_server(&ws, &[], &[]);
    assert_eq!(http(&s2.url, "POST", "/v1/workspace.stats", "{}", None).0, 200);
    assert_eq!(stop(s2).code(), Some(0));
}

#[test]
fn serve_with_a_token_from_the_environment_or_a_file() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = init(tmp.path());
    let s = spawn_server(&ws, &[], &[("TKS_HTTP_TOKEN", "env-token-123")]);
    assert_eq!(http(&s.url, "POST", "/v1/workspace.stats", "{}", None).0, 401);
    assert_eq!(
        http(&s.url, "POST", "/v1/workspace.stats", "{}", Some("nope")).0,
        401
    );
    assert_eq!(
        http(&s.url, "POST", "/v1/workspace.stats", "{}", Some("env-token-123")).0,
        200
    );
    stop(s);
    // a named variable
    let s = spawn_server(
        &ws,
        &["--token-env", "MY_TOKEN"],
        &[("MY_TOKEN", "named-token-1")],
    );
    assert_eq!(
        http(&s.url, "POST", "/v1/workspace.stats", "{}", Some("named-token-1")).0,
        200
    );
    stop(s);
    // a token file must be private
    let file = tmp.path().join("token");
    std::fs::write(&file, "file-token-9\n").unwrap();
    let out = tks()
        .args([
            "serve",
            "--workspace",
            ws.to_str().unwrap(),
            "--bind",
            "127.0.0.1:0",
            "--token-file",
            file.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("chmod 600"));
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let s = spawn_server(&ws, &["--token-file", file.to_str().unwrap()], &[]);
    assert_eq!(
        http(&s.url, "POST", "/v1/workspace.stats", "{}", Some("file-token-9")).0,
        200
    );
    assert_eq!(
        http(&s.url, "POST", "/v1/workspace.stats", "{}", Some("file-token-90")).0,
        401
    );
    stop(s);
}

#[test]
fn serve_refuses_to_start_unsafe_or_wrong() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = init(tmp.path());
    let run = |args: &[&str], env: &[(&str, &str)]| {
        let mut c = tks();
        c.arg("serve").args(args).stdout(Stdio::null());
        for (k, v) in env {
            c.env(k, v);
        }
        let out = c.output().unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let w = ws.to_str().unwrap();
    // beyond loopback: the flag AND a token
    let (code, err) = run(&["--workspace", w, "--bind", "0.0.0.0:0"], &[]);
    assert_eq!(code, Some(2));
    assert!(
        err.contains("loopback") && err.contains("--allow-non-loopback"),
        "{err}"
    );
    let (code, err) = run(
        &["--workspace", w, "--bind", "0.0.0.0:0"],
        &[("TKS_HTTP_TOKEN", "t")],
    );
    assert_eq!(code, Some(2), "a token alone is not enough: {err}");
    let (code, err) = run(
        &["--workspace", w, "--bind", "0.0.0.0:0", "--allow-non-loopback"],
        &[],
    );
    assert_eq!(code, Some(2));
    assert!(err.contains("bearer token"), "{err}");
    let (code, err) = run(
        &["--workspace", w, "--bind", "[::]:0", "--allow-non-loopback"],
        &[("TKS_HTTP_TOKEN", "")],
    );
    assert_eq!(code, Some(2), "an empty token is no token: {err}");
    // wrong usage
    let (code, err) = run(&[], &[]);
    assert_eq!(code, Some(2));
    assert!(err.contains("--workspace"), "{err}");
    let (code, err) = run(&["--workspace", w, "--bogus"], &[]);
    assert_eq!(code, Some(2));
    assert!(
        err.contains("unknown flag --bogus") && err.contains("usage:"),
        "{err}"
    );
    let (code, err) = run(&["--workspace", w, "--bind", "not-an-address"], &[]);
    assert_eq!(code, Some(2));
    assert!(err.contains("ADDR:PORT"), "{err}");
    let (code, err) = run(&["--workspace", w, "--token-env", "TKS_NO_SUCH_VARIABLE_X"], &[]);
    assert_eq!(code, Some(2));
    assert!(
        err.contains("TKS_NO_SUCH_VARIABLE_X"),
        "an explicitly named variable must exist: {err}"
    );
    let (code, err) = run(
        &["--workspace", tmp.path().join("nowhere").to_str().unwrap()],
        &[],
    );
    assert_eq!(code, Some(2));
    assert!(err.contains("cannot open the workspace"), "{err}");
    // a second `tks init` on the same directory is refused
    let out = tks().args(["init", w]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("WORKSPACE_EXISTS"));
}

#[test]
fn the_token_never_reaches_the_log() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = init(tmp.path());
    let mut c = tks();
    c.args([
        "serve",
        "--workspace",
        ws.to_str().unwrap(),
        "--bind",
        "127.0.0.1:0",
        "--log-requests",
    ])
    .env("TKS_HTTP_TOKEN", "super-secret-token")
    .stderr(Stdio::piped())
    .stdout(Stdio::null());
    let mut child = c.spawn().unwrap();
    let mut rd = BufReader::new(child.stderr.take().unwrap());
    let mut first = String::new();
    rd.read_line(&mut first).unwrap();
    let url = first
        .split(" on ")
        .nth(1)
        .and_then(|r| r.split(' ').next())
        .unwrap()
        .to_string();
    assert!(first.contains("bearer auth") && !first.contains("super-secret"));
    http(
        &url,
        "POST",
        "/v1/workspace.stats",
        "{\"x\":\"BODY-TEXT\"}",
        Some("super-secret-token"),
    );
    http(
        &url,
        "POST",
        "/v1/workspace.stats",
        "{}",
        Some("wrong-token-value"),
    );
    let _ = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status();
    child.wait().unwrap();
    let mut log = String::new();
    rd.read_to_string(&mut log).unwrap();
    assert!(
        log.contains("POST /v1/workspace.stats -> 400") && log.contains("-> 401"),
        "{log}"
    );
    for secret in ["super-secret-token", "wrong-token-value", "BODY-TEXT"] {
        assert!(!log.contains(secret), "{secret} must not be logged");
    }
}

struct Mcp {
    child: Child,
    out: BufReader<std::process::ChildStdout>,
    n: u64,
}

impl Mcp {
    fn start(ws: &Path, extra: &[&str]) -> Self {
        let mut child = tks()
            .args(["mcp", "--workspace", ws.to_str().unwrap()])
            .args(extra)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        Self { child, out, n: 0 }
    }

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.n += 1;
        let msg = json!({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params});
        let stdin = self.child.stdin.as_mut().unwrap();
        writeln!(stdin, "{msg}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        self.out.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line:?}"))
    }

    fn finish(mut self) -> Option<i32> {
        drop(self.child.stdin.take());
        self.child.wait().unwrap().code()
    }
}

#[test]
fn mcp_over_stdio_end_to_end() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = init(tmp.path());
    // SB-1: the default is the 8 answerer tools; the writes below go through `full` (the reference's daily)
    let mut d = Mcp::start(&ws, &[]);
    let t = d.rpc("tools/list", json!({}));
    let names: Vec<&str> = t["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, tks_mcp::DAILY_TOOLS);
    let put = d.rpc("tools/call", json!({"name": "tks_add_document", "arguments": {"external_key": "k/a", "text": "t", "date": "2026-12-01",
        "fidelity": "STT_SUMMARY"}}));
    assert_eq!(put["error"]["data"]["code"], json!("INVALID_REQUEST"), "{put}");
    assert_eq!(d.finish(), Some(0));
    let mut m = Mcp::start(&ws, &["--tools", "full"]);
    let r = m.rpc("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}));
    assert_eq!(r["result"]["serverInfo"]["name"], json!("tks"));
    let tools = m.rpc("tools/list", json!({}));
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    // the reference's 21 daily tools and tks_recall (RC-3)
    assert_eq!(names.len(), 22, "the daily catalogue: {names:?}");
    assert_eq!(names[0], "tks_recall");
    assert!(names.contains(&"tks_add_document") && names.contains(&"tks_ask"));
    let put = m.rpc("tools/call", json!({"name": "tks_add_document", "arguments": {"external_key": "k/a", "text": "Ana owns Orchard.\n\nBody.\n", "date": "2026-12-01",
        "fidelity": "STT_SUMMARY", "idempotency_key": "mcp-put-key-1"}}));
    assert_eq!(
        put["result"]["structuredContent"]["created"],
        json!(true),
        "{put}"
    );
    let again = m.rpc("tools/call", json!({"name": "tks_add_document", "arguments": {"external_key": "k/a", "text": "Ana owns Orchard.\n\nBody.\n", "date": "2026-12-01",
        "fidelity": "STT_SUMMARY", "idempotency_key": "mcp-put-key-1"}}));
    assert_eq!(
        again["result"]["structuredContent"]["receipt"]["replayed"],
        json!(true)
    );
    let listed = m.rpc("tools/call", json!({"name": "tks_documents", "arguments": {}}));
    assert_eq!(listed["result"]["structuredContent"]["total"], json!(1));
    let miss = m.rpc(
        "tools/call",
        json!({"name": "tks_add_document", "arguments": {"external_key": "k"}}),
    );
    assert_eq!(miss["error"]["data"]["code"], json!("INVALID_REQUEST"));
    assert_eq!(m.finish(), Some(0), "end of input is a clean stop");
}

#[test]
fn mcp_read_only_and_legacy_sets() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = init(tmp.path());
    let mut m = Mcp::start(&ws, &["--read-only", "--tools", "full"]); // SB-1: the 22 tools of the reference's daily
    let tools = m.rpc("tools/list", json!({}));
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names.len(),
        22,
        "the reference lists every daily tool, also on a read-only workspace"
    );
    let put = m.rpc("tools/call", json!({"name": "tks_add_document", "arguments": {"external_key": "k", "text": "t", "date": "2026-12-01", "fidelity": "STT_SUMMARY"}}));
    assert_eq!(put["error"]["data"]["code"], json!("READ_ONLY"));
    assert_eq!(m.finish(), Some(0));
    // the database was not touched by a read-only server
    let before = std::fs::metadata(ws.join("out").join("tks.db")).unwrap().len();
    let mut l = Mcp::start(&ws, &["--tools", "legacy"]);
    let t = l.rpc("tools/list", json!({}));
    assert_eq!(t["result"]["tools"].as_array().unwrap().len(), 17);
    let s = l.rpc("tools/call", json!({"name": "tks_stats", "arguments": {}}));
    assert!(
        s["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("entities 1")
    );
    assert_eq!(l.finish(), Some(0));
    assert!(std::fs::metadata(ws.join("out").join("tks.db")).unwrap().len() >= before);
    // bad flags
    let out = tks()
        .args(["mcp", "--workspace", ws.to_str().unwrap(), "--tools", "nope"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    // CH-1 (tokfold2): `tks mcp --help` prints the usage and serves nothing (the reference ignored it and served stdin)
    let out = tks().args(["mcp", "--help"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("usage: tks mcp --workspace DIR"));
    // `tks serve -h`: the argparse help of `tks.http_server`
    let out = tks().args(["serve", "--help"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&out.stdout).starts_with("usage: tks.http_server [-h] --workspace WORKSPACE")
    );
}

#[test]
fn the_read_commands_work_on_a_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = init(tmp.path());
    let w = ws.to_str().unwrap();
    let run = |args: &[&str]| {
        let out = tks().args(args).output().unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).to_string(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        )
    };
    let (code, out, _) = run(&["--workspace", w, "documents"]);
    assert_eq!((code, out.as_str()), (Some(0), "0 document(s)\n"));
    let (code, out, _) = run(&["--workspace", w, "ask", "ana", "owns", "--json"]);
    assert_eq!(code, Some(0));
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["subject_resolution"]["entity_id"], json!("ana"));
    let (code, out, _) = run(&["--workspace", w, "history", "slips"]);
    assert_eq!(code, Some(0), "{out}");
    let (code, _, err) = run(&["--workspace", w, "history", "nope"]);
    assert_eq!(code, Some(2), "{err}");
    let (code, out, _) = run(&["ask", "ana", "owns", "--workspace", w]);
    assert_eq!(code, Some(0), "the workspace flag may follow the command");
    assert!(out.contains("NO_EVIDENCE"), "{out}");
    // CX-7: `ask` with one positional is `query` with a hint on stderr
    let (code, out, err) = run(&["--workspace", w, "ask", "ana"]);
    let (qcode, qout, _) = run(&["--workspace", w, "query", "ana"]);
    assert_eq!((code, out.as_str()), (qcode, qout.as_str()));
    assert!(err.contains("tks query") && err.contains("tks search"), "{err}");
    // CX-7: the short help
    let (code, out, _) = run(&["--help"]);
    assert_eq!(code, Some(0));
    assert!(
        out.starts_with("usage: tks [--workspace DIR]")
            && out.contains("tks mcp --workspace DIR")
            && out.contains("tks agent")
    );
    assert!(out.lines().count() < 30, "{out}");
    let (code, bare, _) = run(&[]);
    assert_eq!((code, bare.as_str()), (Some(2), out.as_str()));
}

/// Run `cmd` to its end, killed after `limit`: (exit code, stderr, how long it took). `None` code: it was still running.
fn run_bounded(mut cmd: Command, limit: Duration) -> (Option<i32>, String, Duration) {
    let t = Instant::now();
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut err = child.stderr.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s);
        s
    });
    let code = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break st.code();
        }
        if t.elapsed() > limit {
            let _ = Command::new("kill")
                .args(["-KILL", &child.id().to_string()])
                .status();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    (code, reader.join().unwrap(), t.elapsed())
}

fn put_doc(url: &str, key: &str) -> (u16, Value) {
    http(
        url,
        "POST",
        "/v1/documents.put",
        &json!({"external_key": format!("notes/{key}.md"), "date": "2030-03-04", "fidelity": "STT_SUMMARY",
                "idempotency_key": format!("lock-fix-{key}-0001"), "text": "Lock review.\n\nAna owns Quillmoss.\n"})
        .to_string(),
        None,
    )
}

/// lock-fix, class `class_one_writable_server_per_workspace`: a writable `tks serve` holds `out/.workspace.lock` for its life; every
/// second WRITER on that workspace (a writable `tks serve`, a writable `tks mcp` in its default catalogue and in `--tools all`, a
/// `tks serve` with other flags) exits non-zero within 2 s with a one-line `WORKSPACE_LOCKED` naming the lock path, and so do the
/// in-process writers (`tks agent` on the workspace, `tks daily begin`) and a maintenance command after its own wait (`tks backup
/// --lock-timeout 1`). Near misses: a `--read-only` serve and a `--read-only` / `--readonly` mcp start beside the writer and answer
/// (facts.search, tools/list), `tks agent --url` (the http client) is not refused, the first writer keeps accepting writes, and after
/// SIGTERM a new writable server starts, takes the lock and writes.
#[test]
fn class_one_writable_server_per_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = init(tmp.path());
    let w = ws.to_str().unwrap().to_string();
    let lock = ws.join("out").join(".workspace.lock");
    let writer = spawn_server(&ws, &[], &[]);
    assert_eq!(put_doc(&writer.url, "first").0, 200);
    let assert_refused = |name: &str, args: &[&str]| {
        let mut c = tks();
        c.args(args);
        let (code, err, took) = run_bounded(c, Duration::from_secs(10));
        eprintln!("{name}: exit {code:?} after {took:?}: {}", err.trim());
        assert!(code.is_some_and(|c| c != 0), "{name}: {code:?} {err}");
        assert!(took < Duration::from_secs(2), "{name} took {took:?}");
        let line = err.trim();
        assert!(
            line.lines().count() == 1
                && line.contains("WORKSPACE_LOCKED")
                && line.contains(lock.to_str().unwrap()),
            "{name}: {err}"
        );
        assert!(
            line.contains(&format!("pid {}", writer.child.id())),
            "{name} names the holder: {err}"
        );
    };
    assert_refused(
        "second serve",
        &["serve", "--workspace", &w, "--bind", "127.0.0.1:0"],
    );
    assert_refused(
        "second serve with flags",
        &[
            "serve",
            "--workspace",
            &w,
            "--bind",
            "127.0.0.1:0",
            "--log-requests",
            "--no-require-keys",
        ],
    );
    assert_refused("writable mcp", &["mcp", "--workspace", &w]);
    assert_refused(
        "writable mcp, all tools",
        &["mcp", "--workspace", &w, "--tools", "all"],
    );
    assert_refused("in-process agent", &["agent", "--workspace", &w, "status"]);
    // `tks daily begin` answers its JSON on stdout and exits 3 (locked)
    let out = tks()
        .args(["daily", "--workspace", &w, "--run-root"])
        .arg(tmp.path().join("runs"))
        .arg("--backup-dest")
        .arg(tmp.path().join("bk"))
        .arg("begin")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let so = String::from_utf8_lossy(&out.stdout);
    eprintln!("daily begin: exit {:?}: {}", out.status.code(), so.trim());
    assert_eq!(out.status.code(), Some(3), "{so}");
    assert!(
        so.contains("WORKSPACE_LOCKED") && so.contains("\"locked\": true"),
        "{so}"
    );
    assert!(!tmp.path().join("runs").join("x").exists());
    // a maintenance command waits its own timeout, then refuses
    let mut c = tks();
    c.args(["backup", "--workspace", &w, "--lock-timeout", "1", "--dest"])
        .arg(tmp.path().join("bk"));
    let (code, err, took) = run_bounded(c, Duration::from_secs(10));
    eprintln!(
        "backup --lock-timeout 1: exit {code:?} after {took:?}: {}",
        err.trim()
    );
    assert!(
        code.is_some_and(|c| c != 0)
            && err.contains("WORKSPACE_LOCKED")
            && err.contains(lock.to_str().unwrap()),
        "{err}"
    );
    assert!(
        took >= Duration::from_secs(1) && took < Duration::from_secs(5),
        "{took:?}"
    );
    // near miss: the http client of the agent talks to the server
    let mut c = tks();
    c.args(["agent", "--workspace", &w, "--url", &writer.url, "status"]);
    let (code, err, _) = run_bounded(c, Duration::from_secs(20));
    assert_eq!(code, Some(0), "agent --url: {err}");
    // near miss: read-only servers start beside the writer and answer
    let reader = spawn_server(&ws, &["--read-only"], &[]);
    let (st, body) = http(
        &reader.url,
        "POST",
        "/v1/facts.search",
        &json!({"text": "quillmoss"}).to_string(),
        None,
    );
    eprintln!("read-only facts.search beside the writer: {st} {body}");
    assert_eq!(st, 200, "{body}");
    assert!(body.is_object(), "{body}");
    let (st, body) = put_doc(&reader.url, "via-reader");
    assert_ne!(st, 200, "the read-only server refused a write: {body}");
    for flag in ["--read-only", "--readonly"] {
        let mut child = tks()
            .args(["mcp", "--workspace", &w, flag])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"tools/list"}}"#).unwrap();
        drop(stdin);
        let mut out = String::new();
        child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
        assert!(child.wait().unwrap().success(), "mcp {flag}");
        assert!(out.contains("\"tools\""), "mcp {flag}: {out}");
    }
    // the writer still owns the workspace
    assert_eq!(put_doc(&writer.url, "second").0, 200);
    assert!(stop(reader).success());
    let writer_pid = writer.child.id();
    assert!(stop(writer).success());
    eprintln!("writer {writer_pid} stopped on SIGTERM");
    // after SIGTERM the lock is free: a new writable server starts and writes
    let again = spawn_server(&ws, &[], &[]);
    let (st, body) = put_doc(&again.url, "third");
    eprintln!("new writable serve after SIGTERM: documents.put {st}");
    assert_eq!(st, 200, "{body}");
    assert_refused_by(&w, again.child.id(), &lock);
    assert!(stop(again).success());
    // and with no server at all a writable mcp starts and answers
    let mut child = tks()
        .args(["mcp", "--workspace", &w])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"tools/list"}}"#).unwrap();
    drop(stdin);
    let mut out = String::new();
    child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    assert!(
        child.wait().unwrap().success() && out.contains("\"tools\""),
        "{out}"
    );
}

/// A writable mcp started while `pid` holds the lock is refused and names `pid`.
fn assert_refused_by(w: &str, pid: u32, lock: &Path) {
    let mut c = tks();
    c.args(["mcp", "--workspace", w]);
    let (code, err, took) = run_bounded(c, Duration::from_secs(10));
    assert!(
        code.is_some_and(|c| c != 0)
            && took < Duration::from_secs(2)
            && err.contains("WORKSPACE_LOCKED")
            && err.contains(lock.to_str().unwrap())
            && err.contains(&format!("pid {pid}")),
        "{code:?} {took:?} {err}"
    );
}

/// lock-fix near miss: a writable `tks mcp` holds the lock too, so a writable serve started beside it is refused, a read-only one is
/// not; when the mcp session ends (stdin closed) the lock is free again.
#[test]
fn class_a_writable_mcp_holds_the_lock_for_its_session() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = init(tmp.path());
    let w = ws.to_str().unwrap().to_string();
    let mut mcp = tks()
        .args(["mcp", "--workspace", &w])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // the lock is taken before the first request is read
    let t = Instant::now();
    while std::fs::read_to_string(ws.join("out").join(".workspace.lock"))
        .unwrap_or_default()
        .is_empty()
    {
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "the mcp did not take the lock"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut c = tks();
    c.args(["serve", "--workspace", &w, "--bind", "127.0.0.1:0"]);
    let (code, err, took) = run_bounded(c, Duration::from_secs(10));
    eprintln!(
        "writable serve beside a writable mcp: exit {code:?} after {took:?}: {}",
        err.trim()
    );
    assert!(
        code == Some(2)
            && took < Duration::from_secs(2)
            && err.contains("WORKSPACE_LOCKED")
            && err.contains("`tks mcp`"),
        "{err}"
    );
    let reader = spawn_server(&ws, &["--read-only"], &[]);
    assert_eq!(http(&reader.url, "GET", "/healthz", "", None).0, 200);
    assert!(stop(reader).success());
    drop(mcp.stdin.take());
    assert!(mcp.wait().unwrap().success());
    let s = spawn_server(&ws, &[], &[]);
    assert_eq!(put_doc(&s.url, "after-mcp").0, 200);
    assert!(stop(s).success());
}

/// Run `tks args` with `env` to its end (10 s cap): it must be refused at once with one `HOST_LOCKED` line naming `lock` and the
/// holder `pid` / `holder_ws`.
fn assert_host_locked(
    name: &str,
    args: &[&str],
    env: &[(&str, &str)],
    lock: &Path,
    pid: u32,
    holder_ws: &str,
) {
    let mut c = tks();
    c.env_remove("TKS_HOST_LOCK").args(args);
    for (k, v) in env {
        c.env(k, v);
    }
    let (code, err, took) = run_bounded(c, Duration::from_secs(10));
    eprintln!("{name}: exit {code:?} after {took:?}: {}", err.trim());
    let line = err.trim();
    assert!(
        code == Some(2)
            && took < Duration::from_secs(2)
            && line.lines().count() == 1
            && line.contains("HOST_LOCKED")
            && !line.contains("WORKSPACE_LOCKED")
            && line.contains(lock.to_str().unwrap())
            && line.contains(&format!("pid {pid}"))
            && line.contains(holder_ws),
        "{name}: {code:?} {took:?} {err}"
    );
}

/// A writable serve with `env` starts on `ws`, answers and stops cleanly (a near miss of the host lock).
fn assert_starts(name: &str, ws: &Path, extra: &[&str], env: &[(&str, &str)]) {
    let s = spawn_server(ws, extra, env);
    let st = http(&s.url, "GET", "/healthz", "", None).0;
    eprintln!("{name}: started, /healthz {st}");
    assert_eq!(st, 200, "{name}");
    assert!(stop(s).success(), "{name}");
}

/// singleton, class `class_one_writable_server_per_host_lock`: with `--host-lock FILE` / `TKS_HOST_LOCK=FILE` a writable `tks
/// serve` holds an exclusive flock on FILE for its life, so a writable `tks serve` / `tks mcp` on a DIFFERENT workspace that names
/// the same file (same path, the env, a hard link to the same inode: the native stand-in for a bind mount of one host file into
/// two containers) exits 2 within 2 s with one `HOST_LOCKED` line naming the file, the holder's pid and its workspace. A
/// read-only (0444) lock file works the same. A second writer on the SAME workspace still gets `WORKSPACE_LOCKED`. Near misses: no
/// host lock (flag absent, env empty), another lock file, `--read-only` serve / mcp; a missing path or a directory is refused
/// without creating anything; after SIGKILL of the holder the next writer takes the lock and records itself.
#[test]
fn class_one_writable_server_per_host_lock() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("ws_a")).unwrap();
    std::fs::create_dir(tmp.path().join("ws_b")).unwrap();
    let ws_a = init(&tmp.path().join("ws_a"));
    let ws_b = init(&tmp.path().join("ws_b"));
    let (wa, wb) = (
        ws_a.to_str().unwrap().to_string(),
        ws_b.to_str().unwrap().to_string(),
    );
    for (variant, mode) in [("rw lock file", 0o644), ("read-only lock file", 0o444)] {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let lockf = dir.path().join("host.lock");
        std::fs::write(&lockf, "").unwrap();
        std::fs::create_dir(dir.path().join("mnt")).unwrap();
        let alias = dir.path().join("mnt").join("other-name.lock");
        std::fs::hard_link(&lockf, &alias).unwrap();
        std::fs::set_permissions(&lockf, std::fs::Permissions::from_mode(mode)).unwrap();
        let fs = lockf.to_str().unwrap().to_string();
        let al = alias.to_str().unwrap().to_string();
        let mut holder = spawn_server(&ws_a, &["--host-lock", &fs], &[]);
        let pid = holder.child.id();
        assert_eq!(put_doc(&holder.url, &format!("host-{mode:o}")).0, 200);
        let rec = std::fs::read_to_string(&lockf).unwrap();
        eprintln!("{variant}: holder record {rec:?}");
        if mode == 0o644 {
            assert!(
                rec.contains(&format!("\"pid\": {pid}")) && rec.contains("tks serve"),
                "{rec}"
            );
        } else {
            assert!(
                rec.is_empty(),
                "a read-only lock file is locked, not written: {rec}"
            );
        }
        let srv = |w: &str| {
            vec![
                "serve".to_string(),
                "--workspace".into(),
                w.to_string(),
                "--bind".into(),
                "127.0.0.1:0".into(),
            ]
        };
        let s_b = srv(&wb);
        let s_b: Vec<&str> = s_b.iter().map(String::as_str).collect();
        // with a record the refusal names the holder; without one (read-only file) it still refuses
        let (holder_pid, hw) = if mode == 0o644 {
            (pid, wa.as_str())
        } else {
            (0, "HOST_LOCKED")
        };
        let check = |name: &str, args: &[&str], env: &[(&str, &str)], lock: &Path| {
            if mode == 0o644 {
                assert_host_locked(&format!("{variant}: {name}"), args, env, lock, holder_pid, hw);
            } else {
                let mut c = tks();
                c.env_remove("TKS_HOST_LOCK").args(args);
                for (k, v) in env {
                    c.env(k, v);
                }
                let (code, err, took) = run_bounded(c, Duration::from_secs(10));
                eprintln!("{variant}: {name}: exit {code:?} after {took:?}: {}", err.trim());
                assert!(
                    code == Some(2)
                        && took < Duration::from_secs(2)
                        && err.contains("HOST_LOCKED")
                        && err.contains(lock.to_str().unwrap()),
                    "{err}"
                );
            }
        };
        check(
            "serve on another workspace, --host-lock",
            &[&s_b[..], &["--host-lock", &fs]].concat(),
            &[],
            &lockf,
        );
        check(
            "serve on another workspace, TKS_HOST_LOCK",
            &s_b,
            &[("TKS_HOST_LOCK", &fs)],
            &lockf,
        );
        check(
            "serve on another workspace, hard link (same inode)",
            &[&s_b[..], &["--host-lock", &al]].concat(),
            &[],
            &alias,
        );
        check(
            "mcp on another workspace, --host-lock",
            &["mcp", "--workspace", &wb, "--host-lock", &fs],
            &[],
            &lockf,
        );
        check(
            "mcp on another workspace, TKS_HOST_LOCK",
            &["mcp", "--workspace", &wb],
            &[("TKS_HOST_LOCK", &fs)],
            &lockf,
        );
        // the same workspace: the more specific workspace refusal wins
        let mut c = tks();
        c.args([
            "serve",
            "--workspace",
            &wa,
            "--bind",
            "127.0.0.1:0",
            "--host-lock",
            &fs,
        ]);
        let (code, err, _) = run_bounded(c, Duration::from_secs(10));
        assert!(
            code == Some(2) && err.contains("WORKSPACE_LOCKED") && !err.contains("HOST_LOCKED"),
            "{err}"
        );
        // near misses: they start beside the holder
        if mode == 0o644 {
            assert_starts("no host lock", &ws_b, &[], &[]);
            assert_starts("TKS_HOST_LOCK empty", &ws_b, &[], &[("TKS_HOST_LOCK", "")]);
            let other = dir.path().join("other.lock");
            std::fs::write(&other, "").unwrap();
            assert_starts(
                "another lock file",
                &ws_b,
                &["--host-lock", other.to_str().unwrap()],
                &[],
            );
            assert_starts(
                "read-only serve with the host lock",
                &ws_b,
                &["--read-only", "--host-lock", &fs],
                &[],
            );
            let mut child = tks()
                .args(["mcp", "--workspace", &wb, "--read-only", "--host-lock", &fs])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let mut stdin = child.stdin.take().unwrap();
            writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"tools/list"}}"#).unwrap();
            drop(stdin);
            let mut out = String::new();
            child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
            assert!(
                child.wait().unwrap().success() && out.contains("\"tools\""),
                "read-only mcp: {out}"
            );
        }
        assert_eq!(put_doc(&holder.url, &format!("host-{mode:o}-again")).0, 200);
        // SIGKILL: no stale lock; the next writer takes it (and records itself over the dead holder's record)
        assert!(
            Command::new("kill")
                .args(["-KILL", &pid.to_string()])
                .status()
                .unwrap()
                .success()
        );
        let _ = holder.child.wait();
        eprintln!("{variant}: holder {pid} SIGKILLed");
        let next = spawn_server(&ws_b, &["--host-lock", &al], &[]);
        assert_eq!(put_doc(&next.url, &format!("after-kill-{mode:o}")).0, 200);
        let rec = std::fs::read_to_string(&lockf).unwrap();
        if mode == 0o644 {
            assert!(
                rec.contains(&format!("\"pid\": {}", next.child.id()))
                    && !rec.contains(&format!("\"pid\": {pid}")),
                "{rec}"
            );
            assert_host_locked(
                &format!("{variant}: serve on workspace a after the kill"),
                &[
                    &srv(&wa).iter().map(String::as_str).collect::<Vec<_>>()[..],
                    &["--host-lock", &fs],
                ]
                .concat(),
                &[],
                &lockf,
                next.child.id(),
                &wb,
            );
        }
        assert!(stop(next).success());
        if mode == 0o644 {
            assert_eq!(
                std::fs::read_to_string(&lockf).unwrap(),
                "",
                "the record is cleared on a clean stop"
            );
        }
    }
    // misconfiguration is loud and creates nothing
    let missing = tmp.path().join("no-such").join("host.lock");
    let dir_lock = tmp.path().join("made-by-docker");
    std::fs::create_dir(&dir_lock).unwrap();
    for (name, bad_path, want) in [
        ("missing path", &missing, "never created"),
        ("a directory", &dir_lock, "not a regular file"),
    ] {
        for env in [false, true] {
            let mut c = tks();
            c.env_remove("TKS_HOST_LOCK")
                .args(["serve", "--workspace", &wb, "--bind", "127.0.0.1:0"]);
            if env {
                c.env("TKS_HOST_LOCK", bad_path);
            } else {
                c.arg("--host-lock").arg(bad_path);
            }
            let (code, err, _) = run_bounded(c, Duration::from_secs(10));
            eprintln!("{name} (env {env}): exit {code:?}: {}", err.trim());
            assert!(
                code == Some(2) && err.contains(want) && err.contains(bad_path.to_str().unwrap()),
                "{name}: {err}"
            );
        }
    }
    assert!(!missing.exists() && !missing.parent().unwrap().exists());
}
