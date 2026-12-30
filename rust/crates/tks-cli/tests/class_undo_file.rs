//! D3F-7..D3F-9 (debt-pass3 Q3-1, Q3-4..Q3-6, Q3-9..Q3-11): class `an undo file is never lost or misread`, for the two undo-file
//! writers `rebind-facts` and `staged recheck`, run as a user runs them (the `tks` binary on a fresh workspace).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)] // class tests: a test fails by panicking

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use tks_store::Store;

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
        json!({"persons": {"ivo": {"type": "Person", "name": "Ivo Brandt", "aliases": ["Ivo Brandt", "Ivo"]}}}).to_string(),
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

fn staged_row(ws: &Path, id: &str, status: &str, reason: Option<&str>) {
    let w = tks_workspace::Workspace::open(ws, false, None).unwrap();
    let s = w.open_store_raw(false).unwrap();
    s.execute(
        "INSERT INTO staged_facts(fact_id, claim_key, subject, predicate, qualifiers_json, slot_key, object, observed_at, \
         ingested_at, assertion_mode, time_resolution, source_fidelity, source_doc, extractor_ver, status, reject_reason) \
         VALUES (?,'ck','Quillmoss Relay','uses','[]','x','Ivo Brandt','2030-02-11','2030-02-11T00:00:00Z','OBSERVATION', \
         'DEFAULTED_TO_OBSERVED','STT_SUMMARY','mtg-20300211.md','poc-2',?,?)",
        &[json!(id), json!(status), json!(reason)],
    )
    .unwrap();
}

fn staged_state(ws: &Path, id: &str) -> Value {
    let w = tks_workspace::Workspace::open(ws, true, None).unwrap();
    let s = w.open_store_raw(true).unwrap();
    let r = s
        .query(
            "SELECT status, promoted_fact_id, reject_reason FROM staged_facts WHERE fact_id=?",
            &[json!(id)],
        )
        .unwrap();
    Value::Object(r.into_iter().next().unwrap())
}

/// D3F-7..D3F-9 (class `an undo file is never lost or misread`): an existing `--undo-file` is refused and left as it was; a
/// re-run of an apply line cannot replace a real undo file; `--dry-run` with `--undo-file`, an unknown flag and no arguments are
/// usage errors (exit 2); a refusal exits 1; an apply writes `kind` / `version` / `workspace` / `at` and prints the undo command on
/// stderr; an undo refuses a file of the other command and a saved `--dry-run` output, and accepts a file without `kind` (written
/// before the header); `staged recheck undo` puts back only rows that still hold what the recheck wrote. Variants: both commands,
/// each mode, each refusal; near-misses: `-h` (exit 0, no file), a fresh path (written), a kind-less file (accepted).
#[test]
fn class_an_undo_file_is_never_lost_or_misread() {
    let dir = tempfile::tempdir().unwrap();
    let ws = init(dir.path());
    let p = |n: &str| dir.path().join(n).to_str().unwrap().to_string();
    let mut checked = 0;
    // help and usage
    for cmd in [&["rebind-facts"][..], &["staged", "recheck"][..]] {
        let mut a: Vec<&str> = cmd.to_vec();
        a.push("-h");
        let (c, out, _) = run(&ws, &a);
        assert_eq!(c, 0, "{a:?}");
        assert!(out.starts_with("usage:"), "{a:?} {out}");
        checked += 1;
    }
    for (args, want) in [
        (vec!["rebind-facts"], 2),
        (vec!["staged"], 2),
        (vec!["rebind-facts", "--splitt", "s-1", "--dry-run"], 2),
        (vec!["staged", "recheck", "--all", "--dry-run", "--bogus"], 2),
        (vec!["staged", "recheck", "--all", "--dry-run", "stray"], 2),
        (vec!["rebind-facts", "--split", "s-1"], 2),
        (vec!["staged", "recheck", "--all"], 2),
        (vec!["rebind-facts", "undo"], 2),
        // a refusal: no such split (exit 1), and no file is written
        (
            vec!["rebind-facts", "--split", "split-nosuch", "--undo-file", "NEW1"],
            1,
        ),
    ] {
        let a: Vec<String> = args
            .iter()
            .map(|x| {
                if *x == "NEW1" {
                    p("new1.json")
                } else {
                    (*x).to_string()
                }
            })
            .collect();
        let a: Vec<&str> = a.iter().map(String::as_str).collect();
        let (c, _, err) = run(&ws, &a);
        assert_eq!(c, want, "{a:?}: {err}");
        assert!(!Path::new(&p("new1.json")).exists(), "{a:?} wrote an undo file");
        checked += 1;
    }
    // --dry-run with --undo-file: a usage error, and no file
    for cmd in [
        &["rebind-facts", "--split", "split-nosuch"][..],
        &["staged", "recheck", "--all"][..],
    ] {
        let f = p("both.json");
        let mut a: Vec<&str> = cmd.to_vec();
        a.extend(["--dry-run", "--undo-file", &f]);
        let (c, _, err) = run(&ws, &a);
        assert_eq!(c, 2, "{a:?}: {err}");
        assert!(err.contains("--dry-run and --undo-file"), "{err}");
        assert!(!Path::new(&f).exists());
        checked += 1;
    }
    // an existing undo file is refused and left as it was
    let keep = p("keep.json");
    std::fs::write(&keep, "{\"facts\": [{\"old\": \"f-1\"}]}").unwrap();
    for cmd in [
        &["rebind-facts", "--split", "split-nosuch"][..],
        &["staged", "recheck", "--all"][..],
    ] {
        let mut a: Vec<&str> = cmd.to_vec();
        a.extend(["--undo-file", &keep]);
        let (c, _, err) = run(&ws, &a);
        assert_eq!(c, 1, "{a:?}: {err}");
        assert!(err.contains("exists"), "{err}");
        assert_eq!(
            std::fs::read_to_string(&keep).unwrap(),
            "{\"facts\": [{\"old\": \"f-1\"}]}"
        );
        checked += 1;
    }
    // an apply writes the header and names its undo; the same line again is refused and the file is unchanged
    staged_row(&ws, "st-quill", "open", Some("stale reason"));
    let u = p("sub/recheck.json");
    let (c, out, err) = run(&ws, &["staged", "recheck", "--all", "--undo-file", &u]);
    assert_eq!(c, 0, "{err}");
    let file: Value = serde_json::from_str(&std::fs::read_to_string(&u).unwrap()).unwrap();
    assert_eq!(file["kind"], json!("tks-staged-recheck-undo"));
    assert_eq!(file["version"], json!(1));
    assert!(file["at"].as_str().is_some_and(|t| t.ends_with('Z')), "{file}");
    assert_eq!(file["workspace"], json!(ws.display().to_string()));
    let printed: Value = serde_json::from_str(&out).unwrap();
    assert!(printed.get("kind").is_none(), "stdout keeps its shape: {out}");
    assert_eq!(file["rows"], printed["rows"]);
    assert!(
        err.contains("undo: tks --workspace") && err.contains("staged recheck undo"),
        "{err}"
    );
    let first = std::fs::read_to_string(&u).unwrap();
    let (c, _, err) = run(&ws, &["staged", "recheck", "--all", "--undo-file", &u]);
    assert_eq!(c, 1, "{err}");
    assert_eq!(
        std::fs::read_to_string(&u).unwrap(),
        first,
        "a re-run replaced the undo file"
    );
    checked += 2;
    // an undo refuses the other command's file and a saved dry run; a kind-less file is accepted
    let dry = p("dry.json");
    let (c, out, _) = run(&ws, &["staged", "recheck", "--all", "--dry-run"]);
    assert_eq!(c, 0);
    std::fs::write(&dry, &out).unwrap();
    let nokind_facts = p("nokind-facts.json");
    std::fs::write(
        &nokind_facts,
        "{\"decision\": \"split-old\", \"from\": \"x\", \"dry_run\": false, \"facts\": []}",
    )
    .unwrap();
    let nokind_rows = p("nokind-rows.json");
    std::fs::write(&nokind_rows, "{\"dry_run\": false, \"rows\": []}").unwrap();
    for (args, want, says) in [
        (vec!["rebind-facts", "undo", u.as_str()], 1, "kind"),
        (vec!["staged", "recheck", "undo", dry.as_str()], 1, "--dry-run"),
        (vec!["rebind-facts", "undo", dry.as_str()], 1, "--dry-run"),
        (
            vec!["rebind-facts", "undo", nokind_facts.as_str()],
            0,
            "0 of 0 fact(s) restored",
        ),
        (
            vec!["staged", "recheck", "undo", nokind_rows.as_str()],
            0,
            "0 of 0 row(s) restored",
        ),
    ] {
        let (c, out, err) = run(&ws, &args);
        assert_eq!(c, want, "{args:?}: {out}{err}");
        assert!(out.contains(says) || err.contains(says), "{args:?}: {out}{err}");
        checked += 1;
    }
    // the guarded staged undo: a row that still holds `after` goes back; a row changed since is skipped and named
    staged_row(&ws, "st-brass", "open", None);
    staged_row(&ws, "st-tide", "rejected", Some("type mismatch"));
    let before_brass = staged_state(&ws, "st-brass");
    let before_tide = staged_state(&ws, "st-tide");
    let st = |s: &str, r: Value| json!({"status": s, "promoted_fact_id": null, "reject_reason": r});
    let crafted = p("guard.json");
    std::fs::write(
        &crafted,
        json!({"kind": "tks-staged-recheck-undo", "version": 1, "workspace": ws.display().to_string(), "dry_run": false, "rows": [
            {"fact_id": "st-brass", "before": st("rejected", json!("old")), "after": st("open", Value::Null)},
            {"fact_id": "st-tide", "before": st("open", Value::Null), "after": st("open", json!("something else"))},
        ]})
        .to_string(),
    )
    .unwrap();
    let (c, out, err) = run(&ws, &["staged", "recheck", "undo", &crafted]);
    assert_eq!(c, 0, "{err}");
    assert!(
        out.contains("1 of 2 row(s) restored") && out.contains("st-tide"),
        "{out}"
    );
    assert_ne!(staged_state(&ws, "st-brass"), before_brass);
    assert_eq!(staged_state(&ws, "st-brass")["status"], json!("rejected"));
    assert_eq!(
        staged_state(&ws, "st-tide"),
        before_tide,
        "a row changed since the recheck was overwritten"
    );
    checked += 3;
    assert_eq!(checked, 25);
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let t = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &t);
        } else {
            std::fs::copy(e.path(), &t).unwrap();
        }
    }
}

/// The registry statedump and the shared staged row.
fn db_text(ws: &Path) -> String {
    let w = tks_workspace::Workspace::open(ws, true, None).unwrap();
    let out = tks().arg("statedump").arg(&w.db_path).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        staged_state(ws, "st-orrin")
    )
}

/// W-1 (debt4-fix D4F-4, class `an undo file only undoes the workspace it was written in`): `rebind-facts undo` and `staged
/// recheck undo` (like `merge undo`, ED-6) refuse a file whose `workspace` is not this one. A copy of live and live that ran the
/// same command have the same ids, so a copy's rehearsal file would undo live. Variants: a real `staged recheck` file of a copy
/// given to the original, a copy's file naming a row both hold, a rebind-facts file of the copy, a file with a `kind` and no `workspace`, for both commands; the original
/// is unchanged by each refusal. Near-misses (accepted): the copy's file on the copy, the original's own file under another
/// spelling of its path, a file without `kind` (written before D3F-9, the live swap23 file) on any workspace.
#[test]
fn class_an_undo_file_only_undoes_the_workspace_it_was_written_in() {
    let dir = tempfile::tempdir().unwrap();
    let live = init(dir.path());
    staged_row(&live, "st-orrin", "open", Some("stale reason"));
    let copy = dir.path().join("copy").join("tks-live");
    copy_tree(&live, &copy);
    let p = |n: &str| dir.path().join(n).to_str().unwrap().to_string();
    // the rehearsal on the copy: a real undo file, the same row ids as the original's
    let rehearsal = p("rehearsal/recheck.json");
    let (c, _, err) = run(&copy, &["staged", "recheck", "--all", "--undo-file", &rehearsal]);
    assert_eq!(c, 0, "{err}");
    let file: Value = serde_json::from_str(&std::fs::read_to_string(&rehearsal).unwrap()).unwrap();
    assert_eq!(file["workspace"], json!(copy.display().to_string()), "{file}");
    let header = |kind: &str, ws: Option<&Path>, body: (&str, Value)| {
        let mut m = serde_json::Map::new();
        m.insert("kind".into(), json!(kind));
        m.insert("version".into(), json!(1));
        if let Some(w) = ws {
            m.insert("workspace".into(), json!(w.display().to_string()));
        }
        m.insert("at".into(), json!("2030-02-11T00:00:00Z"));
        m.insert("dry_run".into(), json!(false));
        m.insert(body.0.into(), body.1);
        Value::Object(m).to_string()
    };
    let write = |n: &str, t: String| {
        let f = p(n);
        std::fs::write(&f, t).unwrap();
        f
    };
    let facts = || ("facts", json!([]));
    let rows = || ("rows", json!([]));
    // a copy's file that names a row both workspaces hold (the row as the copy's recheck left it)
    let st = |s: &str, r: Value| json!({"status": s, "promoted_fact_id": null, "reject_reason": r});
    let orrin = || {
        (
            "rows",
            json!([{"fact_id": "st-orrin", "before": st("rejected", json!("old")), "after": st("open", json!("stale reason"))}]),
        )
    };
    let rebind_copy = write(
        "rebind-copy.json",
        header("tks-rebind-facts-undo", Some(&copy), facts()),
    );
    let staged_copy = write(
        "staged-copy.json",
        header("tks-staged-recheck-undo", Some(&copy), orrin()),
    );
    let rebind_none = write("rebind-none.json", header("tks-rebind-facts-undo", None, facts()));
    let staged_none = write(
        "staged-none.json",
        header("tks-staged-recheck-undo", None, rows()),
    );
    let other_spelling = live.join("..").join(live.file_name().unwrap());
    let rebind_own = write(
        "rebind-own.json",
        header("tks-rebind-facts-undo", Some(&other_spelling), facts()),
    );
    let staged_own = write(
        "staged-own.json",
        header("tks-staged-recheck-undo", Some(&other_spelling), rows()),
    );
    let nokind_facts = write(
        "nokind-f.json",
        json!({"dry_run": false, "facts": []}).to_string(),
    );
    let nokind_rows = write("nokind-r.json", json!({"dry_run": false, "rows": []}).to_string());
    let before = db_text(&live);
    let mut checked = 0;
    for (ws, args, want) in [
        // refused on another workspace (exit 1, nothing changes)
        (&live, vec!["staged", "recheck", "undo", rehearsal.as_str()], 1),
        (&live, vec!["staged", "recheck", "undo", staged_copy.as_str()], 1),
        (&live, vec!["rebind-facts", "undo", rebind_copy.as_str()], 1),
        (&live, vec!["rebind-facts", "undo", rebind_none.as_str()], 1),
        (&live, vec!["staged", "recheck", "undo", staged_none.as_str()], 1),
        // accepted: the workspace's own file (another spelling of its path), a file without kind anywhere
        (&live, vec!["rebind-facts", "undo", rebind_own.as_str()], 0),
        (&live, vec!["staged", "recheck", "undo", staged_own.as_str()], 0),
        (&live, vec!["rebind-facts", "undo", nokind_facts.as_str()], 0),
        (&live, vec!["staged", "recheck", "undo", nokind_rows.as_str()], 0),
        (&copy, vec!["rebind-facts", "undo", nokind_facts.as_str()], 0),
    ] {
        let (c, out, err) = run(ws, &args);
        assert_eq!(c, want, "{args:?}: {out}{err}");
        if want == 1 {
            assert!(err.contains("written for workspace"), "{args:?}: {err}");
        }
        assert_eq!(db_text(&live), before, "{args:?} changed the original");
        checked += 1;
    }
    // the copy's own file undoes the copy
    let copy_before_undo = db_text(&copy);
    let (c, out, err) = run(&copy, &["staged", "recheck", "undo", &staged_copy]);
    assert_eq!(c, 0, "{out}{err}");
    assert!(out.contains("1 of 1 row(s) restored"), "{out}");
    assert_ne!(
        db_text(&copy),
        copy_before_undo,
        "the copy's own undo did nothing"
    );
    checked += 1;
    assert_eq!(checked, 11);
}
