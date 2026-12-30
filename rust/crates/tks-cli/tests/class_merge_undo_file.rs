//! ent-dupes ED-6: class `a merge undo file is never lost or misread`, the D3F-7..D3F-9 convention applied to the registry write
//! surface `tks merge` (ED-2), run as a user runs it (the `tks` binary on a fresh workspace).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)] // class tests: a test fails by panicking

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn tks() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_tks"));
    c.env_remove("TKS_HTTP_TOKEN")
        .env_remove("TKS_CORPUS")
        .env_remove("TKS_DB");
    c
}

/// A workspace whose seed has the pairs of the variants: each pair names one invented thing twice (an acronym and its pipeline name,
/// two glossary entries with one name, a Team, a Project), plus a near-miss of another type.
fn init(dir: &Path, name: &str) -> PathBuf {
    let ws = dir.join(name);
    let seed = dir.join(format!("{name}-seed.json"));
    std::fs::write(
        &seed,
        json!({
            "persons": {"ivo": {"type": "Person", "name": "Ivo Brandt", "aliases": ["Ivo Brandt", "Ivo"]}},
            "services": {
                "qrs-1a2b3c4d": {"type": "Service", "name": "QRS", "aliases": ["QRS", "Quillmoss Relay Service"]},
                "quillmossrelayservice": {"type": "Service", "name": "QuillmossRelayService", "aliases": ["QuillmossRelayService"]},
                "brannoc-feed": {"type": "Service", "name": "Brannoc Feed", "aliases": ["Brannoc Feed"]},
                "brannocfeedservice": {"type": "Service", "name": "BrannocFeedService", "aliases": ["BrannocFeedService"]}
            },
            "teams": {
                "tarnwick-ops-11aa": {"type": "Team", "name": "Tarnwick Ops", "aliases": ["Tarnwick Ops"]},
                "tarnwick-ops-22bb": {"type": "Team", "name": "Tarnwick Ops", "aliases": ["Tarnwick Ops team"]}
            },
            "projects": {
                "vellum-2030-33cc": {"type": "Project", "name": "Vellum 2030", "aliases": ["Vellum 2030"]},
                "vellum-2030-44dd": {"type": "Project", "name": "Vellum 2030", "aliases": ["Vellum Relaunch 2030"]}
            },
            "concepts": {"qrs-concept": {"type": "Concept", "name": "QRS rule", "aliases": ["QRS rule"]}}
        })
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

/// W-3: every merge refusal, the registry's or an undo file's, is one stderr line `tks merge: CODE: message` (CODE upper case).
fn refusal_form(err: &str) -> bool {
    let lines: Vec<&str> = err.lines().collect();
    lines.len() == 1
        && lines[0].strip_prefix("tks merge: ").is_some_and(|r| {
            r.split_once(": ").is_some_and(|(code, m)| {
                !m.is_empty() && !code.is_empty() && code.chars().all(|c| c.is_ascii_uppercase() || c == '_')
            })
        })
}

/// `(exit code, stdout, stderr)` of `tks merge --workspace WS <args>`.
fn merge(ws: &Path, args: &[&str]) -> (i32, String, String) {
    let out = tks()
        .arg("merge")
        .arg("--workspace")
        .arg(ws)
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

fn state(ws: &Path) -> String {
    let w = tks_workspace::Workspace::open(ws, true, None).unwrap();
    let out = tks().arg("statedump").arg(&w.db_path).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn apply_args<'a>(from: &'a str, into: &'a str) -> Vec<&'a str> {
    vec![
        "apply",
        "--from",
        from,
        "--into",
        into,
        "--reason",
        "class test: one thing named twice",
    ]
}

fn with<'a>(mut a: Vec<&'a str>, more: &[&'a str]) -> Vec<&'a str> {
    a.extend_from_slice(more);
    a
}

fn no_tmp(dir: &Path) {
    for e in std::fs::read_dir(dir).unwrap() {
        let n = e.unwrap().file_name().to_string_lossy().to_string();
        assert!(!n.contains(".tmp-"), "a temporary undo file was left: {n}");
    }
}

/// ED-6 (class `a merge undo file is never lost or misread`): `tks merge apply` takes exactly one of `--dry-run` and
/// `--undo-file` (both, neither, an unknown flag: exit 2); an existing `--undo-file` is refused before the transaction (exit 1, the
/// file unchanged, nothing merged), so a re-run of an apply line never replaces a real undo file; a refused merge writes no file; a
/// real apply writes the file atomically (no temporary file left, a new parent directory created) with `kind` / `version` /
/// `workspace` / `at` / `merge_id`, prints the undo line on stderr and waits for `ws.lock` (a dry run does not); `undo FILE` refuses
/// a file of another kind, a saved dry run, a file without `kind` and a file written for another workspace (a copy: the merge id is
/// the same there), and an undo of the right file gives the state back byte for byte; `undo --id` undoes by merge id. Variants: four
/// pairs of three types (acronym / pipeline name, two glossary entries with one name, a Team, a Project); near-misses: `-h` (exit 0,
/// no file), a Concept into a Service (refused, exit 1), the same apply on a copy (its own file, its own undo).
#[test]
fn class_a_merge_undo_file_is_never_lost_or_misread() {
    let dir = tempfile::tempdir().unwrap();
    let ws = init(dir.path(), "ws");
    let p = |n: &str| dir.path().join(n).to_str().unwrap().to_string();
    let s0 = state(&ws);
    let mut checked = 0;

    // help: exit 0, no file
    for a in [&["-h"][..], &["apply", "-h"][..], &["undo", "-h"][..]] {
        let (c, out, _) = merge(&ws, a);
        assert_eq!(c, 0, "{a:?}");
        assert!(out.starts_with("usage:"), "{a:?} {out}");
        checked += 1;
    }
    // usage errors: exit 2, no file, nothing changed
    let f_usage = p("usage.json");
    for a in [
        apply_args("quillmossrelayservice", "qrs-1a2b3c4d"),
        with(
            apply_args("quillmossrelayservice", "qrs-1a2b3c4d"),
            &["--dry-run", "--undo-file", &f_usage],
        ),
        with(
            apply_args("quillmossrelayservice", "qrs-1a2b3c4d"),
            &["--dry-run", "--bogus"],
        ),
        vec!["apply", "--into", "qrs-1a2b3c4d", "--reason", "r", "--dry-run"],
        vec!["undo"],
        vec![],
    ] {
        let (c, _, err) = merge(&ws, &a);
        assert_eq!(c, 2, "{a:?}: {err}");
        assert!(
            !refusal_form(&err),
            "a usage error reads like a refusal: {a:?}: {err}"
        );
        assert!(!Path::new(&f_usage).exists(), "{a:?} wrote an undo file");
        checked += 1;
    }
    assert_eq!(state(&ws), s0, "a usage error changed the state");
    // refusals: exit 1, no file
    let f_ref = p("refused.json");
    for (from, into) in [
        ("qrs-concept", "qrs-1a2b3c4d"),   // a Concept into a Service
        ("qrs-1a2b3c4d", "qrs-1a2b3c4d"),  // the same entity
        ("nosuch-entity", "qrs-1a2b3c4d"), // no such entity
    ] {
        let (c, _, err) = merge(&ws, &with(apply_args(from, into), &["--undo-file", &f_ref]));
        assert_eq!(c, 1, "{from} -> {into}: {err}");
        assert!(refusal_form(&err), "{from} -> {into}: {err}");
        assert!(!Path::new(&f_ref).exists(), "a refused merge wrote an undo file");
        checked += 1;
    }
    // an existing undo file is refused before the transaction and left as it was
    let f_old = p("old.json");
    std::fs::write(
        &f_old,
        "{\"kind\": \"tks-merge-undo\", \"note\": \"an earlier undo\"}",
    )
    .unwrap();
    let (c, _, err) = merge(
        &ws,
        &with(
            apply_args("quillmossrelayservice", "qrs-1a2b3c4d"),
            &["--undo-file", &f_old],
        ),
    );
    assert_eq!(c, 1, "{err}");
    assert!(err.contains("exists") && refusal_form(&err), "{err}");
    assert_eq!(
        std::fs::read_to_string(&f_old).unwrap(),
        "{\"kind\": \"tks-merge-undo\", \"note\": \"an earlier undo\"}"
    );
    assert_eq!(state(&ws), s0, "a refused apply changed the state");
    checked += 1;
    // a dry run: no file, no change, the merge id printed
    let (c, out, err) = merge(
        &ws,
        &with(
            apply_args("quillmossrelayservice", "qrs-1a2b3c4d"),
            &["--dry-run"],
        ),
    );
    assert_eq!(c, 0, "{err}");
    let dry: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(dry["dry_run"], json!(true));
    assert_eq!(state(&ws), s0, "a dry run changed the state");
    let f_dry = p("dry.json");
    std::fs::write(&f_dry, &out).unwrap();
    checked += 1;

    // real applies of the four pairs, each with its own new file (two in a directory that does not exist yet)
    let pairs = [
        ("quillmossrelayservice", "qrs-1a2b3c4d", p("u/q.json")),
        ("brannocfeedservice", "brannoc-feed", p("u/b.json")),
        ("tarnwick-ops-22bb", "tarnwick-ops-11aa", p("t.json")),
        ("vellum-2030-44dd", "vellum-2030-33cc", p("v.json")),
    ];
    let mut states = vec![s0.clone()];
    for (from, into, f) in &pairs {
        let (c, out, err) = merge(&ws, &with(apply_args(from, into), &["--undo-file", f]));
        assert_eq!(c, 0, "{from}: {err}");
        assert!(
            err.contains(&format!(" undo {f}")) && err.contains("tks merge --workspace "),
            "{err}"
        );
        let doc: Value = serde_json::from_str(&std::fs::read_to_string(f).unwrap()).unwrap();
        let keys: Vec<&String> = doc.as_object().unwrap().keys().take(4).collect();
        assert_eq!(keys, ["kind", "version", "workspace", "at"], "{doc}");
        assert_eq!(doc["kind"], json!("tks-merge-undo"));
        assert_eq!(doc["version"], json!(1));
        let printed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(doc["merge_id"], printed["merge_id"]);
        assert_eq!(doc["from"], json!(from));
        no_tmp(Path::new(f).parent().unwrap());
        // the same apply line again: refused, the file unchanged
        let before = std::fs::read_to_string(f).unwrap();
        let (c2, _, err2) = merge(&ws, &with(apply_args(from, into), &["--undo-file", f]));
        assert_eq!(c2, 1, "{err2}");
        assert_eq!(std::fs::read_to_string(f).unwrap(), before);
        states.push(state(&ws));
        checked += 2;
    }
    assert_eq!(
        dry["merge_id"],
        serde_json::from_str::<Value>(&std::fs::read_to_string(&pairs[0].2).unwrap()).unwrap()["merge_id"]
    );

    // undo refuses what is not this workspace's merge undo file
    let f_other_kind = p("rebind.json");
    std::fs::write(
        &f_other_kind,
        json!({"kind": "tks-rebind-facts-undo", "version": 1, "facts": []}).to_string(),
    )
    .unwrap();
    let f_kindless = p("kindless.json");
    let mut kl: Value = serde_json::from_str(&std::fs::read_to_string(&pairs[3].2).unwrap()).unwrap();
    kl.as_object_mut().unwrap().remove("kind");
    std::fs::write(&f_kindless, kl.to_string()).unwrap();
    // a copy of the workspace: the same merge there has the same id, and its file must not undo this workspace
    let copy = init(dir.path(), "copy");
    let f_copy = p("copy-v.json");
    let (c, _, err) = merge(
        &copy,
        &with(
            apply_args("vellum-2030-44dd", "vellum-2030-33cc"),
            &["--undo-file", &f_copy],
        ),
    );
    assert_eq!(c, 0, "{err}");
    let copy_doc: Value = serde_json::from_str(&std::fs::read_to_string(&f_copy).unwrap()).unwrap();
    assert_eq!(
        copy_doc["merge_id"], kl["merge_id"],
        "the merge id is the same on the copy"
    );
    for f in [&f_other_kind, &f_dry, &f_kindless, &f_copy, &p("missing.json")] {
        let (c, _, err) = merge(&ws, &["undo", f]);
        assert_eq!(c, 1, "{f}: {err}");
        assert!(refusal_form(&err), "{f}: {err}");
        assert_eq!(
            &state(&ws),
            states.last().unwrap(),
            "a refused undo changed the state ({f})"
        );
        checked += 1;
    }
    // the copy's own file undoes the copy
    let (c, _, err) = merge(&copy, &["undo", &f_copy]);
    assert_eq!(c, 0, "{err}");
    checked += 1;

    // undo newest first gives back each earlier state byte for byte; the second pair by --id
    for (i, (_, _, f)) in pairs.iter().enumerate().rev() {
        let (c, _, err) = if i == 1 {
            let doc: Value = serde_json::from_str(&std::fs::read_to_string(f).unwrap()).unwrap();
            merge(&ws, &["undo", "--id", doc["merge_id"].as_str().unwrap()])
        } else {
            merge(&ws, &["undo", f])
        };
        assert_eq!(c, 0, "{f}: {err}");
        assert_eq!(state(&ws), states[i], "undo of {f} did not restore the state");
        checked += 1;
    }
    // an undo of an undone merge: refused or a no-op, never a change
    let (_, _, _) = merge(&ws, &["undo", &pairs[0].2]);
    assert_eq!(state(&ws), s0);

    // the write lock: an apply waits while another writer holds ws.lock; a dry run does not
    let w = tks_workspace::Workspace::open(&ws, false, None).unwrap();
    let guard = w.lock(5.0, 0.05).unwrap();
    let t = Instant::now();
    let (c, _, err) = merge(
        &ws,
        &with(
            apply_args("quillmossrelayservice", "qrs-1a2b3c4d"),
            &["--dry-run"],
        ),
    );
    assert_eq!(c, 0, "{err}");
    assert!(
        t.elapsed() < Duration::from_secs(5),
        "a dry run waited for the lock"
    );
    let f_lock = p("lock.json");
    let mut child = tks()
        .arg("merge")
        .arg("--workspace")
        .arg(&ws)
        .args(with(
            apply_args("quillmossrelayservice", "qrs-1a2b3c4d"),
            &["--undo-file", &f_lock],
        ))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    assert!(
        child.try_wait().unwrap().is_none(),
        "the apply did not wait for the lock"
    );
    assert!(!Path::new(&f_lock).exists());
    drop(guard);
    let st = child.wait().unwrap();
    assert_eq!(st.code(), Some(0));
    assert!(Path::new(&f_lock).exists());
    checked += 2;

    assert!(checked >= 30, "{checked} checks");
}
