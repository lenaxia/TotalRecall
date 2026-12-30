//! WP05 class test of `tks init DIR --policies FILE` (D07, D31), run as a user runs it: the file is read by the reader of a stored
//! `policies` block and written back keeping every key; a wrong type, a missing file or a file that is not JSON stops the command
//! (exit 2) before anything is written. Variants: the live-shaped `poc` (`precheck`, `owner`, `owner_roles`, `passes`, ...), unknown keys
//! at several depths, entities with a key this build does not read; near misses: an empty object, `null` sections, the valid edge
//! values. Invented names, years 2029-2031.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::doc_markdown
)] // class tests: a test fails by panicking

use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

fn tks() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_tks"));
    c.env_remove("TKS_HTTP_TOKEN")
        .env_remove("TKS_CORPUS")
        .env_remove("TKS_DB")
        .env_remove("TKS_SITE");
    c
}

fn init(ws: &Path, file: &Path) -> (i32, String) {
    let out = tks()
        .args(["init", ws.to_str().unwrap(), "--policies", file.to_str().unwrap()])
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

/// Every key path of `v` (objects only).
fn paths(v: &Value, prefix: &str, out: &mut Vec<(String, Value)>) {
    if let Value::Object(m) = v {
        for (k, x) in m {
            let p = format!("{prefix}/{k}");
            out.push((p.clone(), x.clone()));
            paths(x, &p, out);
        }
    }
}

/// WP05: `tks init --policies` writes every key of the file; the stored precheck is what `precheck policy` reads.
#[test]
fn class_init_policies_keeps_every_key_and_refuses_a_wrong_type() {
    let good = [
        json!({"poc": {"derive": true, "idempotency_days": 7, "leases": "off", "owner": "person:ysolde-varn", "owner_roles": ["team lead"],
                       "passes": {"relations": 1}, "sources_auto": true, "sources_auto_max": null,
                       "precheck": {"enabled": true, "choices": true, "proposals": false, "prefill": true, "auto_resolve": false,
                                    "promote": false, "items": 40}},
               "threads": {"status_lines": true}}),
        json!({"poc": {"entities": {"anchors": "off", "next_kind_2030": "barge"}, "quay": {"opened": "2029-08-01"}},
               "lantern": [1, 2, {"x": "2031-01-01"}]}),
        json!({"retention": {"idempotency_days": 3, "keep_responses_days": 0}, "recall": {"newer_state": false, "spare": null}}),
        json!({"lease": {"max_attempts": 10, "default_seconds": 30}, "poc": {"precheck": {"items": 0, "min_confidence": 1}}}),
        json!({}),
        json!({"privacy": null, "poc": null, "recall": {}}),
    ];
    for (n, pol) in good.iter().enumerate() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("policies.json");
        std::fs::write(&f, pol.to_string()).unwrap();
        let ws = dir.path().join("ws");
        let (code, err) = init(&ws, &f);
        assert_eq!(code, 0, "{n}: {err}");
        let disk: Value =
            serde_json::from_str(&std::fs::read_to_string(ws.join("workspace.json")).unwrap()).unwrap();
        let (mut want, mut got) = (Vec::new(), Vec::new());
        paths(pol, "", &mut want);
        paths(&disk["policies"], "", &mut got);
        for (k, v) in &want {
            let g = got.iter().find(|(p, _)| p == k);
            assert!(g.is_some(), "{n}: {k} written: {}", disk["policies"]);
            if !k.starts_with("/poc/sources") && !v.is_object() && !v.is_null() {
                assert_eq!(&g.unwrap().1, v, "{n}: {k} written as given");
            }
        }
        // the precheck reader sees the stored values
        let out = tks()
            .arg("--workspace")
            .arg(&ws)
            .args(["precheck", "policy"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{n}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let shown: Value = serde_json::from_slice(&out.stdout).unwrap();
        let items = pol
            .pointer("/poc/precheck/items")
            .and_then(Value::as_u64)
            .map_or(30, |i| i.clamp(1, 200));
        assert_eq!(shown["items"], json!(items), "{n}: {shown}");
        assert_eq!(
            shown["choices"],
            json!(pol.pointer("/poc/precheck/choices") == Some(&json!(true))),
            "{n}"
        );
    }
    // refused before anything is written: wrong types, ranges, not an object, not JSON, a missing file
    let bad: [(&str, &str); 10] = [
        ("wrong switch", r#"{"poc": {"precheck": {"enabled": "yes"}}}"#),
        ("wrong count", r#"{"poc": {"precheck": {"items": "40"}}}"#),
        ("falsy section", r#"{"privacy": false}"#),
        (
            "truthy text switch",
            r#"{"poc": {"backlog": {"query_log": "false"}}}"#,
        ),
        ("owner not text", r#"{"poc": {"owner": 5}}"#),
        ("out of range", r#"{"lease": {"max_attempts": 0}}"#),
        ("anchors not text", r#"{"poc": {"entities": {"anchors": false}}}"#),
        ("not an object", "[1, 2]"),
        ("not JSON", "{\"poc\": "),
        ("missing", ""),
    ];
    for (what, text) in bad {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("policies.json");
        if what != "missing" {
            std::fs::write(&f, text).unwrap();
        }
        let ws = dir.path().join("ws");
        let (code, err) = init(&ws, &f);
        assert_eq!(code, 2, "{what}: exit {code}: {err}");
        assert!(
            err.contains("policies.json"),
            "{what}: the message names the file: {err}"
        );
        assert!(!ws.join("workspace.json").exists(), "{what}: nothing written");
    }
}
