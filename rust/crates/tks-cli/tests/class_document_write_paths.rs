//! Class-level regression test for D03 (WSC-15): every path that writes a document into a workspace keeps the meeting-bridge
//! credentials out of it, as `tks agent add` and make-doc always did. Paths: `tks agent add`, `tks agent ingest`, the L1 dispatcher's
//! `documents.put` (SDK in process), the legacy `poc.ingest_doc`, the MCP tool `tks_add_document` (`tks mcp`) and HTTP
//! `documents.put` (`tks serve` + the SDK client). Variants (documents of four kinds, invented names and values, 2029-2031): a
//! labelled passcode, a bridge URL `pwd=`, a webex `tk=`, a one-tap dial string, a PIN with digit groups, a `Password:` line in a
//! document with a dial-in block, a `Pass code =`, and (SEC-2, a known secret shape) a `Password:` line in a document without a
//! bridge. Near-misses that must stay: "pass code review", "PIN the ticket", a line that names passwords without giving one
//! ("Password rotation: ..."), a `pwd=` on a host that is not a meeting bridge in a document without one, and the meeting id
//! before a dial-string passcode.
//! Every byte of every file under the workspace (documents, revision files, manifest, database and its `-wal`, caches) is searched.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)] // a test fails by panicking

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tks_sdk::{Api, Client, CreateOptions, OpenOptions, Tks};

/// `(file name, kind, date, text, secrets that must be gone, words that must stay)`
type Variant = (
    &'static str,
    &'static str,
    &'static str,
    String,
    Vec<&'static str>,
    Vec<&'static str>,
);

fn variants() -> Vec<Variant> {
    vec![
        (
            "halvard-sync.md",
            "STT_SUMMARY",
            "2029-04-03",
            "Halvard weekly sync\nAttendees: Ansa Pell, Bram Oyelaran\n\nMeeting passcode: 48213977\n\nAction items\n- Ansa Pell will \
             schedule the pass code review on Friday.\n"
                .into(),
            vec!["48213977"],
            vec!["pass code review", "Ansa Pell"],
        ),
        (
            "corvid-invite.md",
            "EMAIL",
            "2030-01-14",
            "Subject: Corvid cutover call\n\n--- Fisk, Nell <nell@example.net> @ 2030-01-14T09:00:00Z\nJoin: \
             https://acme.zoom.us/j/93120004417?pwd=Xk2Lp9QvRtUa\n"
                .into(),
            vec!["Xk2Lp9QvRtUa"],
            vec!["93120004417"],
        ),
        (
            "lantern-1442.md",
            "TICKET",
            "2030-06-21",
            "Source: ticket\nSubject: Lantern ingest stalls\n\nBridge for the war room: +1 555 0100,,93120004417#,,,,*662190#\n\
             Quella will PIN the ticket to the board.\n"
                .into(),
            vec!["662190"],
            vec!["93120004417", "PIN the ticket"],
        ),
        (
            "tamsin-design.md",
            "DESIGN_DOC",
            "2031-02-09",
            "Tamsin storage design\n\nReview call. Join by Telephone: +1 555 0199\nPassword: Tr0ut-Basin-71\nPIN: 7314 2208\n\n\
             The importer keeps one queue per tenant.\n"
                .into(),
            vec!["Tr0ut-Basin-71", "7314 2208"],
            vec!["one queue per tenant"],
        ),
        (
            "pellworth-notes.md",
            "STT_SUMMARY",
            "2030-09-30",
            "Pellworth vendor call\n\nWebex: https://example.webex.com/meet/pellworth?tk=ab12CD34ef9z\nPass code = 55102938\n".into(),
            vec!["ab12CD34ef9z", "55102938"],
            vec!["Pellworth vendor call"],
        ),
        (
            "ops-handbook.md",
            "DESIGN_DOC",
            "2029-11-05",
            "Ops handbook\n\nThe staging console login is documented elsewhere.\nPassword: Kestrel-990-gone\nPassword rotation: quarterly, by the duty lead\nStatus page: https://intranet.example.net/status?pwd=keepme0101\n".into(),
            // SEC-2 (sprint/next merge): a `Password:` line is a known secret shape wherever it stands, so it is no longer a
            // near-miss here; a line that only names passwords stays
            vec!["Kestrel-990-gone"],
            vec!["Password rotation: quarterly", "keepme0101"],
        ),
    ]
}

fn tks_cmd() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_tks"));
    c.env_remove("TKS_HTTP_TOKEN")
        .env_remove("TKS_CORPUS")
        .env_remove("TKS_WORKSPACE")
        .env_remove("TKS_SITE")
        .env_remove("TKS_FIXED_NOW")
        .stdin(Stdio::null());
    c
}

fn run(c: &mut Command) -> String {
    let o = c.output().unwrap();
    assert!(
        o.status.success(),
        "{:?}: {}\n{}",
        c,
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn agent_ws(root: &Path, name: &str) -> PathBuf {
    let ws = root.join(name);
    run(tks_cmd().args(["agent", "init", ws.to_str().unwrap()]));
    ws
}

fn sdk_ws(root: &Path, name: &str) -> (PathBuf, Tks) {
    let ws = root.join(name);
    let t = Tks::create(&ws, &CreateOptions::default(), &OpenOptions::default()).unwrap();
    (ws, t)
}

fn files_of(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            files_of(&p, out);
        } else if p.is_file() {
            out.push(p);
        }
    }
}

fn holds(ws: &Path, needle: &str) -> Vec<String> {
    let mut fs = Vec::new();
    files_of(ws, &mut fs);
    fs.iter()
        .filter(|p| {
            std::fs::read(p)
                .unwrap_or_default()
                .windows(needle.len())
                .any(|w| w == needle.as_bytes())
        })
        .map(|p| p.strip_prefix(ws).unwrap().display().to_string())
        .collect()
}

fn put_req(v: &Variant, n: usize) -> Value {
    json!({"external_key": format!("notes/{}", v.0), "text": v.3, "date": v.2, "fidelity": if v.1 == "DESIGN_DOC" { "DESIGN_DOC" } else { "STT_SUMMARY" },
           "idempotency_key": format!("wp03-put-{n:04}")})
}

fn check(path: &str, ws: &Path, bad: &mut Vec<String>) {
    for v in variants() {
        for s in &v.4 {
            let h = holds(ws, s);
            if !h.is_empty() {
                bad.push(format!("{path}: {}: credential {s:?} stored in {h:?}", v.0));
            }
        }
        for k in &v.5 {
            if holds(ws, k).is_empty() {
                bad.push(format!("{path}: {}: {k:?} (not a credential) was lost", v.0));
            }
        }
    }
}

fn mcp_put(ws: &Path) {
    let mut child = tks_cmd()
        .args(["mcp", "--workspace", ws.to_str().unwrap(), "--tools", "full"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut stdin = child.stdin.take().unwrap();
    let mut n = 0u64;
    let mut send = |method: &str, params: Value, out: &mut BufReader<std::process::ChildStdout>| -> Value {
        n += 1;
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "id": n, "method": method, "params": params})
        )
        .unwrap();
        stdin.flush().unwrap();
        loop {
            let mut line = String::new();
            assert!(
                out.read_line(&mut line).unwrap() > 0,
                "the MCP server closed its output"
            );
            let m: Value = serde_json::from_str(&line).unwrap();
            if m["id"] == json!(n) {
                return m;
            }
        }
    };
    send(
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "wp03", "version": "1"}}),
        &mut out,
    );
    for v in variants() {
        let m = send(
            "tools/call",
            json!({"name": "tks_add_document", "arguments": {"external_key": format!("notes/{}", v.0), "text": v.3, "date": v.2,
                "fidelity": if v.1 == "DESIGN_DOC" { "DESIGN_DOC" } else { "STT_SUMMARY" }}}),
            &mut out,
        );
        assert!(
            m.get("result").is_some() && m["result"]["isError"] != json!(true),
            "tks_add_document {}: {m}",
            v.0
        );
    }
    drop(stdin);
    let _ = child.wait();
}

fn http_put(root: &Path) -> PathBuf {
    let ws = root.join("http");
    drop(Tks::create(&ws, &CreateOptions::default(), &OpenOptions::default()).unwrap());
    let mut child = tks_cmd()
        .args([
            "serve",
            "--workspace",
            ws.to_str().unwrap(),
            "--bind",
            "127.0.0.1:0",
        ])
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut rd = BufReader::new(child.stderr.take().unwrap());
    let mut first = String::new();
    rd.read_line(&mut first).unwrap();
    let url = first
        .split(" on ")
        .nth(1)
        .and_then(|r| r.split(' ').next())
        .unwrap_or_else(|| panic!("serve said {first:?}"))
        .to_string();
    std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut rd, &mut s);
    });
    let client = Client::new(&url).unwrap();
    for (n, v) in variants().iter().enumerate() {
        client.call("documents.put", &put_req(v, n)).unwrap();
    }
    let _ = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status();
    let _ = child.wait();
    ws
}

#[test]
fn class_every_document_write_path_redacts_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let inbox = root.join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    for v in variants() {
        std::fs::write(inbox.join(v.0), &v.3).unwrap();
    }
    let mut bad = Vec::new();

    // tks agent add (it always redacted: the reference path)
    let ws = agent_ws(root, "add");
    for v in variants() {
        let kind = match v.1 {
            "EMAIL" => "mail",
            "TICKET" => "ticket",
            "DESIGN_DOC" => "design",
            _ => "meeting",
        };
        run(tks_cmd().args([
            "agent",
            "--workspace",
            ws.to_str().unwrap(),
            "add",
            inbox.join(v.0).to_str().unwrap(),
            "--date",
            v.2,
            "--kind",
            kind,
        ]));
    }
    check("add", &ws, &mut bad);

    // tks agent ingest (a folder)
    let ws = agent_ws(root, "ingest");
    run(tks_cmd().args([
        "agent",
        "--workspace",
        ws.to_str().unwrap(),
        "ingest",
        inbox.to_str().unwrap(),
        "--date",
        "2030-03-18",
    ]));
    check("ingest", &ws, &mut bad);

    // L1 documents.put through the SDK in process
    let (ws, t) = sdk_ws(root, "l1");
    for (n, v) in variants().iter().enumerate() {
        t.call("documents.put", &put_req(v, n)).unwrap();
    }
    drop(t);
    check("l1 documents.put", &ws, &mut bad);

    // the legacy poc.ingest_doc
    let (ws, t) = sdk_ws(root, "poc");
    for (n, v) in variants().iter().enumerate() {
        t.call(
            "poc.ingest_doc",
            &json!({"text": v.3, "source": v.0, "date": v.2, "idempotency_key": format!("wp03-poc-{n:04}")}),
        )
        .unwrap();
    }
    drop(t);
    check("poc.ingest_doc", &ws, &mut bad);

    // MCP tks_add_document
    let ws = root.join("mcp");
    drop(Tks::create(&ws, &CreateOptions::default(), &OpenOptions::default()).unwrap());
    mcp_put(&ws);
    check("mcp tks_add_document", &ws, &mut bad);

    // HTTP documents.put
    let ws = http_put(root);
    check("http documents.put", &ws, &mut bad);

    assert!(bad.is_empty(), "D03:\n{}", bad.join("\n"));
}
