//! D04 class test `class_append_after_a_torn_tail_keeps_every_committed_line` for the query log (`query_log.jsonl`, kept when
//! `poc.backlog.query_log` is on): after a torn tail (1 byte, half a line, all but the newline, a whole object without its
//! newline) the next read queries (`search`, `query`, `ask`) append whole lines after the committed ones and the fragment is in
//! one side file `query_log.jsonl.torn-<UTC>`; near-miss: a clean log moves nothing.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::too_many_lines)]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

fn tks() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_tks"));
    c.env_remove("TKS_HTTP_TOKEN")
        .env_remove("TKS_CORPUS")
        .env_remove("TKS_DB")
        .env_remove("TKS_SITE")
        .env("TKS_SERVER", "0");
    c
}

fn find(dir: &Path, name: &str) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(f) = find(&p, name) {
                return Some(f);
            }
        } else if p.file_name().and_then(|n| n.to_str()) == Some(name) {
            return Some(p);
        }
    }
    None
}

fn ask(ws: &Path, cmd: &str, text: &str) {
    let out = tks()
        .args(["--workspace", ws.to_str().unwrap(), cmd, text])
        .output()
        .unwrap();
    assert!(out.status.code().is_some(), "{cmd}: killed");
}

#[test]
fn class_append_after_a_torn_tail_keeps_every_committed_line() {
    let frags: [(&str, Option<&[u8]>); 5] = [
        ("1 byte", Some(b"{")),
        ("half a line", Some(br#"{"at": "2030-05-0"#)),
        (
            "all but the newline",
            Some(br#"{"at": "2030-05-06T08:00:00Z", "cmd": "search", "text": "Marit kiln"}"#),
        ),
        ("a whole object without its newline", Some(br#"{"cmd": "query"}"#)),
        ("clean log (near-miss)", None),
    ];
    let mut bad = Vec::new();
    for (what, frag) in frags {
        let d = tempfile::tempdir().unwrap();
        let pol = d.path().join("policies.json");
        std::fs::write(&pol, r#"{"poc": {"backlog": {"query_log": true}}}"#).unwrap();
        let ws = d.path().join("ws");
        let out = tks()
            .args(["init", ws.to_str().unwrap(), "--policies", pol.to_str().unwrap()])
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "init: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        ask(&ws, "search", "quarry roster 2031");
        ask(&ws, "query", "Oskar Lindqvar");
        let Some(log) = find(&ws, "query_log.jsonl") else {
            bad.push(format!("{what}: no query_log.jsonl after two queries"));
            continue;
        };
        let committed = std::fs::read_to_string(&log).unwrap();
        if let Some(f) = frag {
            use std::io::Write as _;
            std::fs::OpenOptions::new()
                .append(true)
                .open(&log)
                .unwrap()
                .write_all(f)
                .unwrap();
        }
        ask(&ws, "search", "Leilani Dov ferry");
        ask(&ws, "ask", "Tariq");
        ask(&ws, "query", "kiln 2030");
        let text = std::fs::read_to_string(&log).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        if !text.starts_with(&committed)
            || lines.len() != committed.lines().count() + 3
            || lines.iter().any(|l| serde_json::from_str::<Value>(l).is_err())
            || !text.ends_with('\n')
        {
            bad.push(format!(
                "{what}: the log is {lines:?} (committed {:?})",
                committed.lines().collect::<Vec<_>>()
            ));
        }
        let sides: Vec<_> = std::fs::read_dir(log.parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("query_log.jsonl.torn-")
            })
            .map(|e| e.path())
            .collect();
        match frag {
            Some(f) if sides.len() != 1 || std::fs::read(&sides[0]).unwrap() != f => {
                bad.push(format!(
                    "{what}: side files {sides:?}, expected one holding the fragment"
                ));
            }
            None if !sides.is_empty() => {
                bad.push(format!("{what}: side files {sides:?} although nothing was torn"));
            }
            _ => {}
        }
    }
    assert!(bad.is_empty(), "{} findings:\n{}", bad.len(), bad.join("\n"));
}
