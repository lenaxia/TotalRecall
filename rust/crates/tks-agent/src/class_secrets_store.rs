//! SEC-2 (secrets story): the README promises that known secret shapes are redacted before anything is stored, but only `tks daily`
//! screened them; `tks agent add`, `tks agent ingest` and Level 1 `documents.put` (HTTP, MCP, SDK) stored an AWS key id, a bearer
//! token and a password line verbatim. Class `every store path stores [REDACTED] for a known secret shape`: each built-in shape
//! (and a workspace `[secrets]` pattern) through each of the three paths, in several document forms; then every file under the
//! workspace and every text cell of `out/tks.db` is scanned for the values. Near misses (the word "password" in prose, a 15-character
//! AKIA string, a short bearer word) are stored exactly as written.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)] // class tests: a test fails by panicking

use crate::client::L1;
use serde_json::{Value, json};
use std::path::Path;

/// (line with `{v}`, the invented value, the text that stays in front of `[REDACTED]`)
const SHAPES: [(&str, &str, &str); 7] = [
    ("aws key {v} for the job", "AKIAIOSFODNN7EXAMPLE", "aws key "),
    (
        "Authorization: Bearer {v}",
        "abcdefghijklmnopqrstuvwxyz0123456789",
        "Authorization: Bearer ",
    ),
    ("password: {v}", "correcthorsebattery", "password: "),
    ("secret_key = {v}", "s3cr3t-k3y-value-2030", "secret_key = "),
    ("api_key: {v}", "Zx81Qw72Er63Ty54Ui", "api_key: "),
    (
        "-----BEGIN EC PRIVATE KEY-----\n{v}\n-----END EC PRIVATE KEY-----",
        "MHcCAQEEIinventedinventedinventedKEYDATA",
        "",
    ),
    // a workspace `[secrets]` pattern (config/excludes.toml), replaced as a whole
    ("vault {v} rotates monthly", "tok_0123456789ab", "vault "),
];

/// Near misses: stored exactly as written.
const NEAR: [&str; 4] = [
    "Reset your password before 2030-02-01 via the portal.",
    "id AKIAQWERTYUIOPASDF is fifteen after the prefix",
    "Authorization: Bearer short-token",
    "the Bearer of bad news arrived on 2031-03-03",
];

fn doc(form: usize, v: usize, line: &str) -> String {
    let day = format!("{}-0{}-1{}", 2029 + v % 3, 1 + v % 9, v % 10);
    let near = NEAR[v % NEAR.len()];
    match form {
        0 => format!(
            "# Kestrel deploy design {v}\n\nDate: {day}\n\n{line}\n\n{near}\n\nThe rollout starts after review.\n"
        ),
        1 => format!(
            "Source: email\nSubject: creds for the Umber box {v}\nDate: {day}\n\nHi Ivo,\n{line}\n{near}\nThanks, Nell\n"
        ),
        _ => format!("Notes {day}\n- step one {v}\n- {line}\n- {near}\n- step three\n"),
    }
}

/// Every text under `root` (files) and every text cell of `out/tks.db`, as one list of (where, text).
fn stored_texts(root: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().map(Result::unwrap) {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().and_then(|x| x.to_str()) != Some("toml") {
                let b = std::fs::read(&p).unwrap();
                out.push((p.display().to_string(), String::from_utf8_lossy(&b).into_owned()));
            }
        }
    }
    let c = rusqlite::Connection::open(root.join("out").join("tks.db")).unwrap();
    let tables: Vec<String> = c
        .prepare("SELECT name FROM sqlite_master WHERE type='table'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    for t in tables {
        let mut st = c.prepare(&format!("SELECT * FROM \"{t}\"")).unwrap();
        let n = st.column_count();
        let mut rows = st.query([]).unwrap();
        while let Some(r) = rows.next().unwrap() {
            for i in 0..n {
                if let Ok(rusqlite::types::ValueRef::Text(b)) = r.get_ref(i) {
                    out.push((format!("db:{t}"), String::from_utf8_lossy(b).into_owned()));
                }
            }
        }
    }
    out
}

fn agent(root: &Path, state: &Path, argv: &[String]) -> String {
    let mut full: Vec<String> = vec![
        "--workspace".into(),
        root.display().to_string(),
        "--state-dir".into(),
        state.display().to_string(),
    ];
    full.extend(argv.iter().cloned());
    let a = crate::cli::parse(&full).unwrap();
    let mut out = Vec::new();
    let code = crate::cli::run(&a, &mut out).unwrap_or_else(|e| panic!("{argv:?}: {e:?}"));
    assert_eq!(code, 0, "{argv:?}");
    String::from_utf8(out).unwrap()
}

#[test]
fn class_every_store_path_stores_redacted_for_a_known_secret_shape() {
    for path in ["add", "ingest", "documents.put"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("ws");
        let state = tmp.path().join("state");
        let tks = tks_sdk::Tks::create(
            &root,
            &tks_sdk::CreateOptions::default(),
            &tks_sdk::OpenOptions::default(),
        )
        .unwrap();
        std::fs::create_dir_all(root.join("config")).unwrap();
        std::fs::write(
            root.join("config").join("excludes.toml"),
            "[secrets]\nvault_token = 'tok_[0-9a-f]{12}'\n",
        )
        .unwrap();
        let l1 = L1::new(Box::new(tks), "inprocess");
        let src = tmp.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let mut expect = Vec::new();
        for (si, (form, value, keep)) in SHAPES.iter().enumerate() {
            let line = form.replace("{v}", value);
            for f in 0..3 {
                let v = si * 3 + f;
                let text = doc(f, v, &line);
                expect.push((*value, format!("{keep}[REDACTED]"), NEAR[v % NEAR.len()]));
                match path {
                    "documents.put" => {
                        let r = l1
                            .call(
                                "documents.put",
                                &json!({"external_key": format!("sec-{v}"), "text": text,
                                        "date": "2030-05-05", "idempotency_key": format!("put-sec-{v}")}),
                            )
                            .unwrap();
                        assert!(r["document"]["doc_id"].is_string(), "{r}");
                    }
                    _ => std::fs::write(src.join(format!("sec-{v}.md")), text).unwrap(),
                }
            }
        }
        drop(l1);
        match path {
            "add" => {
                for e in std::fs::read_dir(&src).unwrap().map(Result::unwrap) {
                    let out = agent(
                        &root,
                        &state,
                        &[
                            "add".into(),
                            e.path().display().to_string(),
                            "--kind".into(),
                            "design".into(),
                            "--date".into(),
                            "2030-05-05".into(),
                        ],
                    );
                    assert!(out.contains("stored as [REDACTED]"), "{out}");
                }
            }
            "ingest" => {
                let out = agent(
                    &root,
                    &state,
                    &[
                        "--json".into(),
                        "ingest".into(),
                        src.display().to_string(),
                        "--date".into(),
                        "2030-05-05".into(),
                    ],
                );
                let r: Value = serde_json::from_str(out.trim()).unwrap();
                assert_eq!(r["created"], json!(SHAPES.len() * 3), "{r}");
                assert!(r["secrets_redacted"].as_i64().unwrap() >= 21, "{r}");
            }
            _ => {}
        }
        // the source files are the caller's: scan the workspace only
        let stored = stored_texts(&root);
        let revs: Vec<&String> = stored
            .iter()
            .filter(|(w, _)| w == "db:document_revisions")
            .map(|(_, t)| t)
            .filter(|t| t.contains("[REDACTED]"))
            .collect();
        assert!(
            revs.len() >= SHAPES.len() * 3,
            "{path}: {} redacted revisions",
            revs.len()
        );
        let docs: Vec<&String> = stored
            .iter()
            .filter(|(w, _)| w.contains("corpus") && Path::new(w).extension().is_some_and(|x| x == "md"))
            .map(|(_, t)| t)
            .collect();
        assert_eq!(docs.len(), SHAPES.len() * 3, "{path}");
        for (value, kept, near) in &expect {
            for (w, t) in &stored {
                assert!(!t.contains(value), "{path}: a secret value is stored in {w}");
            }
            assert!(
                docs.iter().any(|t| t.contains(kept.as_str())),
                "{path}: {kept:?} not in any stored document"
            );
            assert!(
                docs.iter().any(|t| t.contains(near)),
                "{path}: near miss {near:?} was not stored as written"
            );
        }
    }
}
