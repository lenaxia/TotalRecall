//! TL-1 (tmp-leak), class `class_scratch_outlives_run`: a run's scratch directory outlives the run. Gates left 341
//! `/tmp/tks-conf-ops-*` workspaces (9.9 GB) and `tks-conf-gen-*` corpora behind: the scale area's cache `keep()`ed them, a generator
//! failure skipped their removal, and a later case's read memo recreated an earlier case's directory after its guard had removed it. The
//! fix: conformance-rs makes every case directory inside one root of the process (`$TMPDIR/tks-conf-run-*`) and removes the root before
//! it exits.
//!
//! Variants: conformance-rs over l1 sessions (meeting / mail / ticket / design documents, a read before and after a write, a call that
//! fails), an MCP session, an HTTP exchange, a scale case whose corpus generator fails. Negative variants: entries of the parent
//! `TMPDIR` that are not the run's (named like the run's own) stay byte for byte.
#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::needless_pass_by_value,
    clippy::type_complexity
)]
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

/// A parent TMPDIR holding entries that are not the run's: a file and two directories named like the run's own.
fn parent_with_foreign() -> (tempfile::TempDir, BTreeMap<PathBuf, Vec<u8>>) {
    let d = tempfile::tempdir().expect("tempdir");
    let mut keep = BTreeMap::new();
    for (rel, body) in [
        ("keep.txt", "Orla Venn's notes, 2030-04-02\n"),
        ("tks-conf-ops-foreign/t.db", "not a run's"),
        ("tks-conf-run-foreign/out/corpus/x.json", "{}"),
        ("tks-gate-other-g1.abcdef/SUMMARY", "another gate"),
    ] {
        let p = d.path().join(rel);
        std::fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
        std::fs::write(&p, body).expect("write");
        keep.insert(p, body.as_bytes().to_vec());
    }
    (d, keep)
}

/// Every entry directly under `dir`, sorted.
fn entries(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .expect("read_dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().to_string())
        .collect();
    v.sort();
    v
}

fn assert_only_foreign(parent: &Path, keep: &BTreeMap<PathBuf, Vec<u8>>, what: &str) {
    assert_eq!(
        entries(parent),
        vec![
            "keep.txt",
            "tks-conf-ops-foreign",
            "tks-conf-run-foreign",
            "tks-gate-other-g1.abcdef"
        ],
        "{what}: the run left scratch behind"
    );
    for (p, body) in keep {
        assert_eq!(
            &std::fs::read(p).expect("foreign entry"),
            body,
            "{what}: {} changed",
            p.display()
        );
    }
}

/// A repository whose case files are `cases` alone: every top-level entry of the real one linked, `conformance/` rebuilt from links.
fn repo_with(cases: &[(&str, Vec<Value>)]) -> tempfile::TempDir {
    let real = repo().canonicalize().expect("repo");
    let r = tempfile::tempdir().expect("tempdir");
    for e in std::fs::read_dir(&real).expect("repo dir") {
        let e = e.expect("entry");
        if e.file_name() != "conformance" {
            std::os::unix::fs::symlink(e.path(), r.path().join(e.file_name())).expect("link");
        }
    }
    let conf = r.path().join("conformance");
    std::fs::create_dir_all(conf.join("cases")).expect("mkdir");
    for e in std::fs::read_dir(real.join("conformance")).expect("conformance dir") {
        let e = e.expect("entry");
        if e.file_name() != "cases" {
            std::os::unix::fs::symlink(e.path(), conf.join(e.file_name())).expect("link");
        }
    }
    for (file, list) in cases {
        let text: String = list.iter().fold(String::new(), |mut t, c| {
            t.push_str(&c.to_string());
            t.push('\n');
            t
        });
        std::fs::write(conf.join("cases").join(file), text).expect("case file");
    }
    r
}

/// Runs conformance-rs `--only function` on that repository with TMPDIR = `parent`; the run must have written its results.
fn run_conformance(r: &Path, function: &str, parent: &Path, env: &[(&str, &str)], ids: &[String]) {
    let out = r.join("results.json");
    // TKS_CLASS_CONF_BIN: another conformance-rs to check (an older build fails this test: DECISIONS TL-1)
    let bin = std::env::var_os("TKS_CLASS_CONF_BIN").map_or_else(
        || PathBuf::from(env!("CARGO_BIN_EXE_conformance-rs")),
        PathBuf::from,
    );
    let mut c = Command::new(bin);
    c.args(["--repo"])
        .arg(r)
        .args(["--only", function, "--out"])
        .arg(&out);
    c.env("TMPDIR", parent)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (k, v) in env {
        c.env(k, v);
    }
    let st = c.status().expect("spawn conformance-rs");
    assert!(st.code().is_some(), "conformance-rs killed by a signal");
    let res: Value =
        serde_json::from_str(&std::fs::read_to_string(&out).expect("results written")).expect("results json");
    assert!(!res.is_null(), "results for {function}");
    // debt8-fix TL-T: every synthetic case ran (it has a result, pass or fail): a run that skipped them leaves no scratch either
    let cases = res
        .get("cases")
        .and_then(Value::as_object)
        .expect("results.cases");
    for id in ids {
        assert!(
            cases.contains_key(id.as_str()),
            "{function}: case {id} did not run ({} results)",
            cases.len()
        );
    }
}

fn seed() -> Value {
    json!({
        "persons": {
            "ovenn": {"type": "Person", "name": "Orla Venn", "aliases": ["Orla", "ovenn", "Venn, Orla"]},
            "dmarsh": {"type": "Person", "name": "Dario Marsh", "aliases": ["Dario", "Marsh, Dario"]}
        },
        "projects": {"quill": {"type": "Project", "name": "Quillon Relay", "aliases": ["QR"]}},
        "services": {"lumen": {"type": "Service", "name": "Lumen Gate", "aliases": []}},
        "concepts": {}
    })
}

fn put(key: &str, date: &str, fidelity: &str, text: &str) -> Value {
    json!({"op": "documents.put", "args": {"external_key": key, "date": date, "fidelity": fidelity, "text": text}})
}

/// An l1.session case (no expected value: only the scratch it leaves matters here).
fn l1_case(id: &str, calls: Vec<Value>) -> Value {
    json!({"function": "l1.session", "id": id, "tags": ["area:ops", "class:scratch"], "expected": {"result": null},
           "input": {"seed": seed(), "policies": {"poc": {"owner": "ovenn"}}, "calls": calls}})
}

/// The smallest case of a function in the real case files (its input is the function's own; any case will do).
fn smallest_case(file: &str) -> Value {
    let text = std::fs::read_to_string(repo().join("conformance/cases").join(file)).expect("case file");
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .min_by_key(|l| l.len())
        .map(|l| serde_json::from_str(l).expect("case json"))
        .expect("a case")
}

#[test]
fn class_scratch_conformance_run_leaves_no_dir() {
    let meeting = "Source: meeting-summary\nSubject: Quillon sync\nDate: 2029-03-04\n\nOrla Venn owns Quillon Relay.\n\nDario Marsh will send the Lumen Gate plan by 2029-03-20.\n";
    let mail = "From: Dario Marsh\nTo: Orla Venn\nDate: 2030-07-11\nSubject: Lumen Gate\n\nOrla, can you review the Quillon Relay rollout by 2030-07-18?\n";
    let ticket = "Ticket QR-2031\nDate: 2031-01-09\n\n| field | value |\n|---|---|\n| owner | Dario Marsh |\n| due | 2031-02-01 |\n\nLumen Gate certificate rotation.\n";
    let design = "Design: Quillon Relay v2\nDate: 2031-05-30\n\nDecision: Quillon Relay depends on Lumen Gate.\n\nOpen risk: Lumen Gate capacity.\n";
    let variants: Vec<(&str, Vec<(&str, Vec<Value>)>, &str, Vec<(&str, &str)>)> = vec![
        // two cases in one file: the second case's reads run after the first case's directory was removed
        (
            "meeting, write then read",
            vec![(
                "l1.session+tl.jsonl",
                vec![
                    l1_case(
                        "tl-1a",
                        vec![
                            put("mtg/quill-1", "2029-03-04", "STT_SUMMARY", meeting),
                            json!({"op": "facts.search", "args": {"text": "Quillon"}}),
                        ],
                    ),
                    l1_case(
                        "tl-1b",
                        vec![
                            put("mtg/quill-2", "2029-03-18", "STT_SUMMARY", meeting),
                            json!({"op": "entities.search", "args": {"text": "Orla"}}),
                        ],
                    ),
                ],
            )],
            "l1.session",
            vec![],
        ),
        (
            "mail, read then write",
            vec![(
                "l1.session+tl.jsonl",
                vec![
                    l1_case(
                        "tl-2a",
                        vec![
                            json!({"op": "entities.search", "args": {"text": "Dario"}}),
                            put("mail/lumen-1", "2030-07-11", "RAW_TRANSCRIPT", mail),
                        ],
                    ),
                    l1_case(
                        "tl-2b",
                        vec![
                            put("mail/lumen-2", "2030-07-12", "RAW_TRANSCRIPT", mail),
                            json!({"op": "facts.search", "args": {"text": "rollout"}}),
                        ],
                    ),
                ],
            )],
            "l1.session",
            vec![],
        ),
        (
            "ticket table, three cases",
            vec![(
                "l1.session+tl.jsonl",
                vec![
                    l1_case(
                        "tl-3a",
                        vec![put("tkt/qr-2031", "2031-01-09", "RAW_TRANSCRIPT", ticket)],
                    ),
                    l1_case(
                        "tl-3b",
                        vec![
                            put("tkt/qr-2032", "2031-01-10", "RAW_TRANSCRIPT", ticket),
                            json!({"op": "facts.search", "args": {"text": "certificate"}}),
                        ],
                    ),
                    l1_case("tl-3c", vec![json!({"op": "commitments.query", "args": {}})]),
                ],
            )],
            "l1.session",
            vec![],
        ),
        (
            "design, a failing call",
            vec![(
                "l1.session+tl.jsonl",
                vec![
                    l1_case(
                        "tl-4a",
                        vec![
                            put("design/quill-v2", "2031-05-30", "DESIGN_DOC", design),
                            json!({"op": "no.such.op", "args": {}}),
                        ],
                    ),
                    l1_case(
                        "tl-4b",
                        vec![
                            json!({"op": "facts.search", "args": {"text": "capacity"}}),
                            json!({"op": "workspace.stats", "args": {"bogus": 1}}),
                        ],
                    ),
                ],
            )],
            "l1.session",
            vec![],
        ),
        (
            "mcp session",
            vec![(
                "mcp.session+tl.jsonl",
                vec![
                    smallest_case("mcp.session+r2.jsonl"),
                    smallest_case("mcp.session+r2.jsonl"),
                ],
            )],
            "mcp.session",
            vec![],
        ),
        (
            "http exchange",
            vec![(
                "http.exchange+tl.jsonl",
                vec![
                    smallest_case("http.exchange+r2.jsonl"),
                    smallest_case("http.exchange+r2.jsonl"),
                ],
            )],
            "http.exchange",
            vec![],
        ),
        (
            "scale case, generator fails",
            vec![(
                "l1.scale_session+tl.jsonl",
                vec![smallest_case("l1.scale_session+r2.jsonl")],
            )],
            "l1.scale_session",
            vec![("TKS_CONF_PYTHON", "/bin/false")],
        ),
    ];
    for (what, files, function, env) in variants {
        let r = repo_with(&files);
        let (parent, keep) = parent_with_foreign();
        let ids: Vec<String> = files
            .iter()
            .flat_map(|(_, list)| list.iter())
            .filter_map(|c| c.get("id").and_then(Value::as_str).map(str::to_string))
            .collect();
        assert!(!ids.is_empty(), "{what}: no case ids");
        run_conformance(r.path(), function, parent.path(), &env, &ids);
        assert_only_foreign(parent.path(), &keep, what);
    }
}
