//! debt5-fix PC-1 (D3F-9; DECISIONS D6F-3): class `a precheck undo with --dry-run never undoes`, run as a user runs it (the `tks`
//! binary on a fresh workspace with a precheck run on disk).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)] // class tests: a test fails by panicking

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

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
        json!({"persons": {"ovar": {"type": "Person", "name": "Odile Varga", "aliases": ["Odile Varga", "Odile"]}}}).to_string(),
    )
    .unwrap();
    let out = tks()
        .args(["init", ws.to_str().unwrap(), "--seed", seed.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    ws
}

/// `(exit code, stdout, stderr)` of `tks --workspace WS <args>`.
fn run(ws: &Path, args: &[&str]) -> (i32, String, String) {
    let out = tks().arg("--workspace").arg(ws).args(args).output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

fn precheck_dir(ws: &Path) -> PathBuf {
    tks_workspace::Workspace::open(ws, true, None)
        .unwrap()
        .corpus_dir
        .join("precheck")
}

/// A precheck run `run` with `n` pre-filled items (no store decision), their judged marks and pre-fills, plus one mark of another run.
fn seed_run(ws: &Path, run: &str, n: usize) {
    let d = precheck_dir(ws);
    std::fs::create_dir_all(d.join("runs")).unwrap();
    let keys: Vec<String> = (0..n)
        .map(|i| format!("g:g{:08x}", 0x5a1e_0000 + i * 37))
        .collect();
    let items: Vec<Value> = keys
        .iter()
        .map(|k| json!({"key": k, "outcome": "prefilled", "applied": null}))
        .collect();
    std::fs::write(
        d.join("runs").join(format!("{run}.json")),
        json!({"run": run, "prepared": d.join("prepared-20300101T000000Z.json"), "items": items}).to_string(),
    )
    .unwrap();
    let mut judged = serde_json::Map::new();
    let mut prefill = serde_json::Map::new();
    for k in &keys {
        judged.insert(k.clone(), json!({"fingerprint": format!("fp-{k}"), "run": run}));
        prefill.insert(k.clone(), json!({"run": run, "answer": "a"}));
    }
    judged.insert(
        "g:other".into(),
        json!({"fingerprint": "fp-other", "run": "pc-20291231T235900Z"}),
    );
    std::fs::write(d.join("judged.json"), Value::Object(judged).to_string()).unwrap();
    std::fs::write(d.join("prefill.json"), Value::Object(prefill).to_string()).unwrap();
}

/// Every file of the precheck directory with its bytes.
fn snapshot(ws: &Path) -> Vec<(String, Vec<u8>)> {
    let d = precheck_dir(ws);
    let mut out = Vec::new();
    for sub in [d.clone(), d.join("runs")] {
        let mut names: Vec<PathBuf> = std::fs::read_dir(&sub)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_file())
            .collect();
        names.sort();
        for p in names {
            out.push((p.display().to_string(), std::fs::read(&p).unwrap()));
        }
    }
    out
}

/// PC-1 (class `a precheck undo with --dry-run never undoes`): `undo RUN` with `--dry-run` anywhere among its words, with or without
/// `--restore` / `--json`, is a usage error (exit 2, the usage on stderr, nothing on stdout) and leaves every precheck file byte for byte
/// as it was; the run can still be undone afterwards. Variants: 6 word orders x run ids of 2029-2031 x 1-3 items. Near-misses: `undo
/// RUN` and `undo RUN --restore` without `--dry-run` undo (the run is marked undone, its marks dropped or restored), `--dryrun` (an
/// unknown flag, also exit 2), `-h` with `--dry-run` (the usage, exit 0, nothing written).
#[test]
fn class_a_precheck_undo_with_dry_run_never_undoes() {
    let orders: [&[&str]; 6] = [
        &["undo", "RUN", "--dry-run"],
        &["undo", "--dry-run", "RUN"],
        &["undo", "RUN", "--restore", "--dry-run"],
        &["undo", "RUN", "--dry-run", "--restore"],
        &["undo", "--dry-run", "--restore", "RUN"],
        &["undo", "RUN", "--dry-run", "--json"],
    ];
    let runs = [
        "pc-20290314T081500Z",
        "pc-20300702T235959Z",
        "pc-20311120T120000Z",
    ];
    for (i, order) in orders.iter().enumerate() {
        let run_id = runs[i % runs.len()];
        let n = 1 + i % 3;
        let dir = tempfile::tempdir().unwrap();
        let ws = init(dir.path());
        seed_run(&ws, run_id, n);
        let before = snapshot(&ws);
        let args: Vec<&str> = std::iter::once("precheck")
            .chain(order.iter().map(|a| if *a == "RUN" { run_id } else { a }))
            .collect();
        let (code, out, err) = run(&ws, &args);
        assert_eq!(code, 2, "{args:?}: {out} {err}");
        assert!(out.is_empty(), "{args:?}: {out}");
        assert!(
            err.starts_with("usage: tks --workspace DIR precheck"),
            "{args:?}: {err}"
        );
        assert!(err.contains("--dry-run is not for undo"), "{args:?}: {err}");
        assert_eq!(snapshot(&ws), before, "{args:?} wrote");
        // near-miss: the same run without --dry-run is undone
        let restore = args.contains(&"--restore");
        let mut real = vec!["precheck", "undo", run_id];
        if restore {
            real.push("--restore");
        }
        let (code, out, err) = run(&ws, &real);
        assert_eq!(code, 0, "{real:?}: {out} {err}");
        let rep: Value = serde_json::from_str(
            &std::fs::read_to_string(precheck_dir(&ws).join("runs").join(format!("{run_id}.json"))).unwrap(),
        )
        .unwrap();
        assert_eq!(rep["undone"], json!(true), "{real:?}");
        let judged: Value =
            serde_json::from_str(&std::fs::read_to_string(precheck_dir(&ws).join("judged.json")).unwrap())
                .unwrap();
        let left: Vec<&String> = judged.as_object().unwrap().keys().collect();
        assert_eq!(
            left,
            vec!["g:other"],
            "{real:?}: the run's marks go, the other run's stays"
        );
    }
    // near-misses that are no dry run of an undo
    let dir = tempfile::tempdir().unwrap();
    let ws = init(dir.path());
    seed_run(&ws, runs[0], 2);
    let before = snapshot(&ws);
    let (code, _, err) = run(&ws, &["precheck", "undo", runs[0], "--dryrun"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("unrecognized arguments: --dryrun"), "{err}");
    let (code, out, _) = run(&ws, &["precheck", "undo", runs[0], "--dry-run", "-h"]);
    assert_eq!(code, 0);
    assert!(out.contains("precheck undo RUN --restore"), "{out}");
    assert_eq!(snapshot(&ws), before);
}
