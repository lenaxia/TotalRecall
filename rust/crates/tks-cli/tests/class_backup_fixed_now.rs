//! D41 / H-BACKUP class test through the binary: with the clock pinned by `TKS_FIXED_NOW` (the env path; `BackupOptions.now` is
//! `None` inside `tks backup`), every `tks backup` of one workspace in the pinned second succeeds under its own name
//! (`<ws>-<stamp>`, `-2`, `-3`, ...), every one verifies, `tks backups` lists them oldest first, and `--keep N` keeps the newest N.
//! Near misses: a different pinned second starts a fresh unsuffixed name, and a second workspace in the same dest and second is
//! numbered on its own.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)] // class tests: a test fails by panicking

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn tmp() -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "tks-class-d41-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn tks(home: &Path, now: &str, args: &[&str]) -> (i32, Value) {
    let out = Command::new(env!("CARGO_BIN_EXE_tks"))
        .current_dir(home)
        .env("HOME", home)
        .env_remove("TKS_WORKSPACE")
        .env("TKS_FIXED_NOW", now)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let code = out.status.code().unwrap_or(-1);
    let v = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    if code != 0 {
        eprintln!(
            "tks {args:?}: exit {code}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    (code, v)
}

fn name(v: &Value) -> String {
    Path::new(v["backup"].as_str().unwrap_or(""))
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

#[test]
fn class_backup_names_are_unique_under_tks_fixed_now() {
    let root = tmp();
    let dest = root.join("bk");
    let d = dest.to_str().unwrap();
    // (workspace dir name, pinned instant, its stamp, backups in that second, keep, a different second and its stamp).
    // `alpha-b` shares alpha's dest and second and is numbered on its own; `beta-2` (a name ending in a seq-like suffix) and
    // `beta` share a second and do not join each other's numbering.
    let variants = [
        (
            "alpha",
            "2030-06-03T09:00:00Z",
            "20300603T090000Z",
            3,
            2,
            "2030-06-03T09:00:01Z",
            "20300603T090001Z",
        ),
        (
            "alpha-b",
            "2030-06-03T09:00:00Z",
            "20300603T090000Z",
            2,
            2,
            "2030-06-03T09:00:01Z",
            "20300603T090001Z",
        ),
        (
            "beta-2",
            "2029-01-01T00:00:00Z",
            "20290101T000000Z",
            2,
            5,
            "2029-01-01T00:01:00Z",
            "20290101T000100Z",
        ),
        (
            "beta",
            "2029-01-01T00:00:00Z",
            "20290101T000000Z",
            3,
            3,
            "2029-01-02T00:00:00Z",
            "20290102T000000Z",
        ),
        (
            "gamma",
            "2031-12-31T23:59:59Z",
            "20311231T235959Z",
            4,
            1,
            "2031-12-31T23:59:58Z",
            "20311231T235958Z",
        ),
    ];
    for (ws_name, now, stamp, n, keep, next, next_stamp) in variants {
        let ws = root.join(ws_name);
        let (code, _) = tks(&root, now, &["init", ws.to_str().unwrap()]);
        assert_eq!(code, 0, "init {ws_name}");
        let w = ws.to_str().unwrap();
        let keep_s = keep.to_string();
        let mut made = Vec::new();
        for i in 1..=n {
            let (code, v) = tks(
                &root,
                now,
                &[
                    "backup",
                    "--workspace",
                    w,
                    "--dest",
                    d,
                    "--verify",
                    "--keep",
                    &keep_s,
                    "--json",
                ],
            );
            assert_eq!(code, 0, "{ws_name} backup {i}: {v}");
            assert_eq!(v["verify"]["ok"], true, "{ws_name} backup {i}: {v}");
            let want = if i == 1 {
                format!("{ws_name}-{stamp}")
            } else {
                format!("{ws_name}-{stamp}-{i}")
            };
            assert_eq!(name(&v), want, "{ws_name}: one distinct name per call");
            made.push(want);
        }
        // keep-rotation keeps the newest `keep`, in call order
        let kept: Vec<String> = made[made.len().saturating_sub(keep)..].to_vec();
        let (code, v) = tks(&root, now, &["backups", "--dest", d, "--json"]);
        assert_eq!(code, 0);
        let listed: Vec<String> = v["backups"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|b| b.as_str())
            .filter(|b| b.starts_with(&format!("{ws_name}-{stamp}")))
            .map(str::to_string)
            .collect();
        assert_eq!(listed, kept, "{ws_name}: newest {keep} kept, oldest first");
        for b in &kept {
            let (code, v) = tks(&root, now, &["verify", dest.join(b).to_str().unwrap(), "--json"]);
            assert_eq!((code, &v["ok"]), (0, &Value::Bool(true)), "verify {b}: {v}");
        }
        // near miss: a different pinned second gets a fresh unsuffixed name
        let (code, v) = tks(
            &root,
            next,
            &["backup", "--workspace", w, "--dest", d, "--keep", "100", "--json"],
        );
        assert_eq!(code, 0, "{v}");
        assert_eq!(name(&v), format!("{ws_name}-{next_stamp}"), "{v}");
    }
    let _ = std::fs::remove_dir_all(&root);
}
