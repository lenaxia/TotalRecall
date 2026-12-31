//! D22 (WSC-27, WSC-28): the ingest walk followed symlinked directories (`is_dir` follows links), so a link back to the folder
//! or above it never ended (two such links: 2^40 paths), and every entry it did not store was dropped silently: hidden entries,
//! other suffixes and dangling links were filtered out of the file list, an unreadable file was counted `not_text`, and a path
//! key over 512 characters failed `documents.put` and was counted `skipped.other` with only a log line. The class
//! `class_ingest_walk_terminates_and_reports_every_skip`: over folder shapes that differ in where the links are (a link to the
//! parent, to itself, to the root from two levels down, two loops at once, a link to a sibling folder, a link that resolves to
//! itself) and in the order of the names, `ingest` returns (within 60 s), stores every readable text file exactly once, and lists
//! every other entry in `skips` with its reason and counts it under `skipped.<reason>`: `symlink_loop`, `duplicate_dir`,
//! `hidden` (a hidden folder once, not its files), `suffix`, `missing` (a dangling link), `unreadable` (a file and a folder
//! without read permission), `not_text` (not UTF-8), `too_large` (over 1 MiB). A file whose path is over 512 characters is
//! stored under `sha256:<hex>`. Near misses: a link to a folder outside the walked one is followed (its files are stored), and a
//! plain tree with no link has no `symlink_loop` or `duplicate_dir` skip.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // class tests: a test fails by panicking

use crate::client::L1;
use crate::pipeline::Pipeline;
use crate::runlog::ProgressLog;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn mk(p: &Path, text: &[u8]) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// (variant, root) -> (expected stored file names relative to root, expected skips: relative path -> reason)
fn build(v: usize, root: &Path, outside: &Path) -> (Vec<String>, BTreeMap<String, &'static str>) {
    let mut want_files = Vec::new();
    let mut skips = BTreeMap::new();
    // the same content in every variant, under names that move with the variant
    let p = format!("p{v}");
    mk(
        &root.join("a-notes.md"),
        b"Kestrel sync: Ivo Raske owns the depot move.\n",
    );
    want_files.push("a-notes.md".to_string());
    mk(
        &root.join(&p).join("b-plan.txt"),
        b"Depot plan: Nell Varga books the trucks by 2030-04-12.\n",
    );
    want_files.push(format!("{p}/b-plan.txt"));
    mk(
        &root.join(&p).join("deeper").join("c-log"),
        b"No suffix, still read.\n",
    );
    want_files.push(format!("{p}/deeper/c-log"));
    mk(
        &root.join(".hidden-dir").join("secret.md"),
        b"Hidden folder text.\n",
    );
    skips.insert(".hidden-dir".to_string(), "hidden");
    mk(&root.join(&p).join(".dot-notes.md"), b"Hidden file text.\n");
    skips.insert(format!("{p}/.dot-notes.md"), "hidden");
    mk(&root.join("big.md"), &vec![b'a'; 1024 * 1024 + 10]);
    skips.insert("big.md".to_string(), "too_large");
    mk(
        &root.join("binary.md"),
        &[0x89, b'P', b'N', b'G', 0xff, 0xfe, 0x00, 0x80],
    );
    skips.insert("binary.md".to_string(), "not_text");
    mk(&root.join("chart.png"), b"not read");
    skips.insert("chart.png".to_string(), "suffix");
    mk(&root.join("noperm.md"), b"Unreadable file text.\n");
    std::fs::set_permissions(root.join("noperm.md"), std::fs::Permissions::from_mode(0o000)).unwrap();
    skips.insert("noperm.md".to_string(), "unreadable");
    std::fs::create_dir_all(root.join("locked")).unwrap();
    mk(
        &root.join("locked").join("inside.md"),
        b"Behind a locked folder.\n",
    );
    std::fs::set_permissions(root.join("locked"), std::fs::Permissions::from_mode(0o000)).unwrap();
    skips.insert("locked".to_string(), "unreadable");
    symlink(root.join("nowhere.md"), root.join("dangling.md")).unwrap();
    skips.insert("dangling.md".to_string(), "missing");
    // a path over 512 characters: stored, under a hashed key
    let mut deep = root.join("long");
    for i in 0..6 {
        deep = deep.join(format!("{i}{}", "d".repeat(95)));
    }
    mk(&deep.join("far.md"), b"A file far down the tree.\n");
    want_files.push(
        deep.strip_prefix(root)
            .unwrap()
            .join("far.md")
            .display()
            .to_string(),
    );
    // the links of this variant
    match v {
        0 => {
            symlink("..", root.join(&p).join("up")).unwrap();
            skips.insert(format!("{p}/up"), "symlink_loop");
        }
        1 => {
            symlink(".", root.join(&p).join("self")).unwrap();
            skips.insert(format!("{p}/self"), "symlink_loop");
        }
        2 => {
            symlink(root, root.join(&p).join("deeper").join("to-root")).unwrap();
            skips.insert(format!("{p}/deeper/to-root"), "symlink_loop");
        }
        3 => {
            // two loops at once: 2^depth paths without the fix
            symlink("..", root.join(&p).join("up1")).unwrap();
            symlink("..", root.join(&p).join("up2")).unwrap();
            symlink("../..", root.join(&p).join("deeper").join("up3")).unwrap();
            skips.insert(format!("{p}/up1"), "symlink_loop");
            skips.insert(format!("{p}/up2"), "symlink_loop");
            skips.insert(format!("{p}/deeper/up3"), "symlink_loop");
        }
        4 => {
            // a link to a sibling folder, named to sort after it: its files once, under the real path
            symlink(&p, root.join("z-link")).unwrap();
            skips.insert("z-link".to_string(), "duplicate_dir");
        }
        5 => {
            symlink("loop-me", root.join("loop-me")).unwrap();
            skips.insert("loop-me".to_string(), "symlink_loop");
        }
        6 => {
            // near miss: a link to a folder outside is followed
            mk(&outside.join("o-notes.md"), b"Outside folder text.\n");
            symlink(outside, root.join("ext")).unwrap();
            want_files.push("ext/o-notes.md".to_string());
        }
        _ => {} // near miss: no link at all
    }
    want_files.sort();
    (want_files, skips)
}

fn run_ingest(
    root: PathBuf,
    state: PathBuf,
    ws: PathBuf,
) -> std::sync::mpsc::Receiver<Result<Value, String>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let tks = tks_sdk::Tks::create(
            ws,
            &tks_sdk::CreateOptions::default(),
            &tks_sdk::OpenOptions::default(),
        )
        .unwrap();
        let l1 = L1::new(Box::new(tks), "inprocess");
        let log = ProgressLog::new(None, None, false);
        let pipe = Pipeline::new(&l1, state, &Map::new(), &log);
        let r = pipe
            .ingest(&[root.display().to_string()], None, Some("2030-05-01"), &[], None)
            .map_err(|e| format!("{e:?}"));
        let r = r.map(|mut r| {
            // the stored keys, for the long-path check
            let keys: Vec<Value> = r["doc_ids"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|d| {
                    l1.call("documents.get", &json!({"doc_id": d}))
                        .map_or(Value::Null, |x| x["document"]["external_key"].clone())
                })
                .collect();
            r["keys"] = Value::Array(keys);
            r
        });
        let _ = tx.send(r);
    });
    rx
}

#[test]
#[allow(clippy::too_many_lines)]
fn class_ingest_walk_terminates_and_reports_every_skip() {
    let tmp = tempfile::tempdir().unwrap();
    let mut errs: Vec<String> = Vec::new();
    let mut locked = Vec::new();
    for v in 0..8 {
        let root = tmp.path().join(format!("tree{v}"));
        let outside = tmp.path().join(format!("outside{v}"));
        std::fs::create_dir_all(&root).unwrap();
        let (want_files, want_skips) = build(v, &root, &outside);
        locked.push(root.join("locked"));
        locked.push(root.join("noperm.md"));
        let rx = run_ingest(
            root.clone(),
            tmp.path().join(format!("state{v}")),
            tmp.path().join(format!("ws{v}")),
        );
        let r = match rx.recv_timeout(Duration::from_secs(60)) {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                errs.push(format!("v{v}: ingest refused: {e}"));
                continue;
            }
            Err(_) => {
                errs.push(format!(
                    "v{v}: ingest did not return within 60 s (the walk does not end)"
                ));
                continue;
            }
        };
        let canon_root = std::fs::canonicalize(&root).unwrap();
        let canon_out = std::fs::canonicalize(&outside).unwrap_or_default();
        // stored: every readable text file, once
        let stored = r["created"].as_i64().unwrap_or(-1);
        if stored != i64::try_from(want_files.len()).unwrap() {
            errs.push(format!(
                "v{v}: stored {stored}, want {} ({want_files:?}); {r}",
                want_files.len()
            ));
        }
        let keys: Vec<String> = r["keys"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|k| k.as_str().map(str::to_string))
            .collect();
        let hashed = keys
            .iter()
            .filter(|k| k.starts_with("sha256:") && k.len() == 71)
            .count();
        if hashed != 1 {
            errs.push(format!(
                "v{v}: {hashed} keys of the form sha256:<64 hex>, want 1 (the long path): {keys:?}"
            ));
        }
        for k in keys.iter().filter(|k| !k.starts_with("sha256:")) {
            if k.chars().count() > 512
                || !(k.starts_with(&*canon_root.to_string_lossy())
                    || k.starts_with(&*canon_out.to_string_lossy()))
            {
                errs.push(format!("v{v}: key {k}"));
            }
        }
        // every other entry: in `skips`, with its reason, counted
        let got: BTreeMap<String, String> = r["skips"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| {
                let p = s["path"].as_str().unwrap_or_default();
                let rel = Path::new(p)
                    .strip_prefix(&root)
                    .map_or_else(|_| p.to_string(), |x| x.display().to_string());
                (rel, s["reason"].as_str().unwrap_or_default().to_string())
            })
            .collect();
        for (path, reason) in &want_skips {
            match got.get(path) {
                Some(g) if g == reason => {}
                other => errs.push(format!("v{v}: {path}: skip {other:?}, want {reason}")),
            }
        }
        for (path, reason) in &got {
            if !want_skips.contains_key(path) {
                errs.push(format!("v{v}: unexpected skip {path} {reason}"));
            }
        }
        let mut counts: BTreeMap<&str, i64> = BTreeMap::new();
        for reason in want_skips.values() {
            *counts.entry(reason).or_default() += 1;
        }
        for (reason, n) in counts {
            if r["skipped"][reason] != json!(n) {
                errs.push(format!(
                    "v{v}: skipped.{reason} = {}, want {n}",
                    r["skipped"][reason]
                ));
            }
        }
        if v == 7 && got.values().any(|x| x == "symlink_loop" || x == "duplicate_dir") {
            errs.push(format!("v{v}: a link skip in a tree without links: {got:?}"));
        }
    }
    for p in locked {
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700));
    }
    assert!(errs.is_empty(), "{} finding(s):\n{}", errs.len(), errs.join("\n"));
}
