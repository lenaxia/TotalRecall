#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // a test fails by panicking; variant tables

//! D29 (WP18), class `class_unknown_catalogue_message_lists_every_catalogue`: `tks mcp --tools NAME` with a name that is not a
//! catalogue stops with exit 2 and ONE message, the one the conformance adapter gives (`tks_mcp::unknown_catalogue`): the name as
//! given, JSON-quoted, and the 6 catalogues. Variants: names that differ from a catalogue in case, a space, a prefix, a suffix, a list,
//! quotes, the empty name; near misses: every real catalogue starts (it answers `tools/list` on stdin and ends at end of input).

use std::io::Write;
use std::process::{Command, Stdio};
use tks_mcp::CATALOGUES;

fn tks(args: &[&str], stdin: &str) -> (i32, String, String) {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_tks"));
    c.env_remove("TKS_HTTP_TOKEN")
        .env_remove("TKS_CORPUS")
        .env_remove("TKS_DB")
        .env_remove("TKS_WORKSPACE")
        .env("HOME", dir.path())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut ch = c.spawn().unwrap();
    ch.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    let o = ch.wait_with_output().unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

#[test]
fn class_unknown_catalogue_message_lists_every_catalogue() {
    for name in [
        "weekly",
        "",
        "Daily",
        "daily ",
        "spec,legacy",
        "ful",
        "owner2",
        "\"all\"",
    ] {
        assert!(!CATALOGUES.contains(&name), "{name}");
        let (rc, out, err) = tks(&["mcp", "--tools", name], "");
        let want = format!(
            "error: unknown catalogue {}: one of {}\n",
            serde_json::Value::String(name.to_string()),
            CATALOGUES.join(", ")
        );
        assert_eq!(
            (rc, out.as_str(), err.as_str()),
            (2, "", want.as_str()),
            "--tools {name:?}"
        );
    }
    for name in CATALOGUES {
        let (rc, out, err) = tks(
            &["mcp", "--tools", name],
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n",
        );
        assert_eq!(rc, 0, "--tools {name}: {err}");
        assert!(out.contains("\"tools\""), "--tools {name}: {out}");
    }
}
