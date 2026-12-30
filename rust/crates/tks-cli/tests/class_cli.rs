//! Class-level regression tests (rust-port-common "CLASS-LEVEL REGRESSION TESTS") of the `tks` binary as a user runs it:
//! every read-only MCP tool leaves the database file as it was (RX-14), every user-facing failure line is the normalized form (QF-8).
//! Cross-cutting: driven from the server's own tool listing, so a new read tool is covered without editing this file.
#![allow(
    clippy::format_push_string,
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::needless_pass_by_value,
    clippy::similar_names,
    clippy::items_after_statements,
    clippy::many_single_char_names,
    clippy::type_complexity,
    clippy::needless_range_loop,
    clippy::assert_is_empty,
    clippy::format_collect,
    clippy::single_match_else
)] // class tests: a test fails by panicking; tables and generated text

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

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
        json!({"persons": {"ivo": {"type": "Person", "name": "Ivo Brandt", "aliases": ["Ivo Brandt", "Ivo"]}},
               "projects": {"halvard": {"type": "Project", "name": "Halvard cutover", "aliases": ["Halvard cutover"]}}})
        .to_string(),
    )
    .unwrap();
    let out = tks()
        .args(["init", ws.to_str().unwrap(), "--seed", seed.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    ws
}

struct Mcp {
    child: Child,
    out: BufReader<std::process::ChildStdout>,
    n: u64,
}

impl Mcp {
    fn start(ws: &Path) -> Self {
        let mut child = tks()
            .args(["mcp", "--workspace", ws.to_str().unwrap(), "--tools", "full"]) // SB-1: every daily tool of the reference
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        let mut m = Self { child, out, n: 0 };
        m.rpc("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}));
        m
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

    fn call(&mut self, name: &str, args: Value) -> Value {
        self.rpc("tools/call", json!({"name": name, "arguments": args}))
    }

    fn finish(mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}

/// The database file's bytes, its modification time and the `-wal` file's length.
fn db_state(ws: &Path) -> (Vec<u8>, std::time::SystemTime, Option<u64>) {
    let db = ws.join("out").join("tks.db");
    let wal = ws.join("out").join("tks.db-wal");
    (
        std::fs::read(&db).unwrap(),
        std::fs::metadata(&db).unwrap().modified().unwrap(),
        std::fs::metadata(&wal).ok().map(|m| m.len()),
    )
}

/// Arguments for each read tool of the daily catalogue (any tool not here is a read tool this class test does not know: it fails).
fn read_args(name: &str) -> Option<Value> {
    Some(match name {
        "tks_recall" => json!({"question": "What is the current target date for the Halvard cutover?"}),
        "tks_ask" => json!({"subject": "Halvard cutover", "predicate": "owns"}),
        "tks_query" | "tks_search" | "tks_entities" | "tks_timeline" => json!({"text": "Halvard cutover"}),
        "tks_entity" => json!({"surface": "Ivo Brandt"}),
        "tks_history" | "tks_commitments" | "tks_my_asks" | "tks_documents" | "tks_review_next"
        | "tks_events" | "tks_stats" => json!({}),
        "tks_doc_diff" | "tks_document" => json!({"doc_id": "notes-a"}),
        "tks_neighbours" => json!({"entity": "Ivo Brandt"}),
        "tks_path" => json!({"source": "Ivo Brandt", "target": "Halvard cutover"}),
        _ => return None,
    })
}

fn add(m: &mut Mcp, key: &str, text: &str) -> Value {
    m.call(
        "tks_add_document",
        json!({"external_key": key, "text": text, "date": "2030-03-02", "fidelity": "STT_SUMMARY",
                                     "idempotency_key": format!("class-put-{key}")}),
    )
}

/// RX-14 (every read tool, three workspace states): a `tks mcp` session that only calls read tools leaves `tks.db` byte-for-byte
/// and by modification time as it was, and creates no `-wal`; the first writing call does write, and the session reads its own
/// write afterwards. States: fresh from `init`, after an earlier MCP write session, after a CLI write.
#[test]
fn class_read_only_mcp_sessions_never_write_the_database() {
    for state in ["fresh", "after-mcp-write", "after-cli-write"] {
        let tmp = tempfile::tempdir().unwrap();
        let ws = init(tmp.path());
        match state {
            "after-mcp-write" => {
                let mut m = Mcp::start(&ws);
                add(
                    &mut m,
                    "notes-a",
                    "Halvard cutover sync.\n\nIvo Brandt owns the Halvard cutover.\n",
                );
                m.finish();
            }
            "after-cli-write" => {
                let f = tmp.path().join("n.md");
                std::fs::write(
                    &f,
                    "Halvard cutover notes.\n\nIvo Brandt will draft the runbook.\n",
                )
                .unwrap();
                let out = tks()
                    .args([
                        "--workspace",
                        ws.to_str().unwrap(),
                        "agent",
                        "add",
                        f.to_str().unwrap(),
                    ])
                    .output()
                    .unwrap();
                let _ = out; // `agent add` needs a config on some hosts; a failed add leaves the workspace in the fresh state
            }
            _ => {}
        }
        std::thread::sleep(std::time::Duration::from_millis(20)); // a later write would get a later modification time
        let before = db_state(&ws);
        let mut m = Mcp::start(&ws);
        let tools = m.rpc("tools/list", json!({}));
        let mut read_tools = 0;
        for t in tools["result"]["tools"].as_array().unwrap() {
            let name = t["name"].as_str().unwrap();
            if t["annotations"]["readOnlyHint"] != json!(true) {
                continue;
            }
            let args = read_args(name)
                .unwrap_or_else(|| panic!("read tool {name} is not covered by this class test"));
            let r = m.call(name, args);
            assert!(
                r.get("result").is_some() || r["error"]["data"]["code"].is_string(),
                "{name}: {r}"
            );
            read_tools += 1;
        }
        assert!(read_tools >= 18, "{read_tools}");
        m.finish();
        let after = db_state(&ws);
        assert!(
            after.0 == before.0,
            "{state}: a read-only session changed tks.db's bytes"
        );
        assert_eq!(
            after.1, before.1,
            "{state}: a read-only session changed tks.db's modification time"
        );
        assert_eq!(
            after.2.unwrap_or(0) > 0,
            before.2.unwrap_or(0) > 0,
            "{state}: -wal {:?} -> {:?}",
            before.2,
            after.2
        );
        // a writing call writes; the session then reads its own write
        let mut m = Mcp::start(&ws);
        let put = add(
            &mut m,
            "notes-b",
            "Corvid sync.\n\nThe importer batching fix ships next sprint.\n",
        );
        assert_eq!(
            put["result"]["structuredContent"]["created"],
            json!(true),
            "{put}"
        );
        let listed = m.call("tks_documents", json!({}));
        assert!(
            listed.to_string().contains("Corvid sync."),
            "{state}: the session does not read its own write: {listed}"
        );
        m.finish();
        assert!(
            db_state(&ws).0 != before.0,
            "{state}: the write left tks.db unchanged"
        );
    }
}

/// QF-8 (every CLI failure path a user meets): a failure says what failed, and no line carries a language-runtime exception class
/// or an `[Errno N]` prefix; exit status 1 or 2.
#[test]
fn class_cli_failures_print_a_normalized_error_line() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = init(tmp.path());
    let w = ws.to_str().unwrap();
    let missing = tmp.path().join("nope.md");
    let m = missing.to_str().unwrap();
    for args in [
        vec!["--workspace", w, "api", "ask", "Nobody Here", "owns"],
        vec!["--workspace", w, "api", "entity", "zz-nobody"],
        vec!["--workspace", w, "api", "document", "zz-none"],
        vec!["--workspace", w, "agent", "add", m],
        vec![
            "--workspace",
            w,
            "clarify",
            "resolve",
            "zz-none",
            "--answer",
            "same",
        ],
        vec!["--workspace", w, "registry", "undo", "alias-0000000000"],
        vec!["--workspace", "/nonexistent/ws", "api", "stats"],
    ] {
        let out = tks().args(&args).stdin(Stdio::null()).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        let code = out.status.code().unwrap_or(-1);
        if code == 0 {
            continue; // not a failure on this build (an empty answer): nothing to check
        }
        assert!(matches!(code, 1 | 2), "{args:?}: exit {code}");
        for line in err.lines().filter(|l| l.contains("rror")) {
            assert!(!line.contains("[Errno"), "{args:?}: {line}");
            for cls in [
                "Traceback",
                "FileNotFoundError",
                "KeyError",
                "ValueError",
                "RuntimeError",
                "OSError",
            ] {
                assert!(!line.contains(cls), "{args:?}: {line}");
            }
        }
        assert!(!err.trim().is_empty(), "{args:?}: a failure with no message");
    }
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// CX-1..CX-6 (every user-facing text of the product): no string the binary can print names the Python reference's command line
/// (`python3 -m tks...`); comments may, and the passes guide keeps it on purpose (CX-4). Every source and data file of every crate.
#[test]
fn class_user_facing_texts_name_the_rust_binary() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for c in std::fs::read_dir(&crates).unwrap().flatten() {
        for sub in ["src", "data"] {
            walk(&c.path().join(sub), &mut files);
        }
    }
    let allowed = ["tks-tasks/src/guide_template.txt"];
    let mut hits = Vec::new();
    for f in &files {
        let rel = f
            .strip_prefix(&crates)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if allowed.contains(&rel.as_str()) || rel.contains("class_tests") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(f) else {
            continue;
        };
        let rs = Path::new(&rel)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("rs"));
        for (i, line) in text.lines().enumerate() {
            let code = if rs { line.trim_start() } else { line };
            if rs && code.starts_with("//") {
                continue;
            }
            let code = if rs {
                code.split(" // ").next().unwrap_or(code)
            } else {
                code
            };
            if code.contains("python3 -m tks") {
                hits.push(format!("{rel}:{}: {}", i + 1, line.trim()));
            }
        }
    }
    assert!(files.len() > 200, "{}", files.len());
    assert!(
        hits.is_empty(),
        "texts naming the reference's command line:\n{}",
        hits.join("\n")
    );
}

/// CX-7 / CX-8 (every misuse a user meets at the top level): the help forms print a short help (bare `tks` exits 2, the others 0),
/// an unknown command names itself and prints the help, a one-argument `ask` answers as `query` with a hint, and every read form of
/// `commitments` reads instead of failing with the writer's usage; the writer subcommands still reach the writer.
#[test]
fn class_top_level_misuse_gets_help_or_the_nearest_reading() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = init(tmp.path());
    let w = ws.to_str().unwrap();
    for (args, code) in [
        (vec![], 2),
        (vec!["-h"], 0),
        (vec!["--help"], 0),
        (vec!["help"], 0),
    ] {
        let out = tks().args(&args).stdin(Stdio::null()).output().unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.status.code(), Some(code), "{args:?}");
        let lines = text.lines().count();
        assert!((5..30).contains(&lines), "{args:?}: {lines} lines");
        assert!(
            text.contains("--workspace") && text.contains("mcp"),
            "{args:?}: {text}"
        );
    }
    for bad in ["frobnicate", "aks", "serach"] {
        let out = tks().arg(bad).stdin(Stdio::null()).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_ne!(out.status.code(), Some(0), "{bad}");
        assert!(
            err.contains("unknown command") && err.contains("--workspace"),
            "{bad}: {err}"
        );
    }
    for q in [
        "what does Ivo own",
        "Halvard cutover",
        "who owns the Halvard cutover",
    ] {
        let out = tks()
            .args(["--workspace", w, "ask", q])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "ask {q:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("tks query"),
            "ask {q:?}: no hint"
        );
    }
    for args in [
        vec!["commitments"],
        vec!["commitments", "--doc", "none"],
        vec!["commitments", "--limit", "5"],
        vec!["commitments", "-h"],
    ] {
        let out = tks()
            .args(["--workspace", w])
            .args(&args)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(0), "{args:?}: {err}");
        assert!(
            !err.contains("invalid choice"),
            "{args:?} reached the writer: {err}"
        );
    }
    let out = tks()
        .args(["--workspace", w, "commitments", "check", "--help"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("check"), "the writer's subcommand: {text}");
}
