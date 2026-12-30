//! MV-1 class test: two (or three) `tks` binaries alternating on one workspace keep their own read caches. Before MV-1 every
//! binary rebuilt and rewrote the shared `search_index.rs.bin` (and the other read caches) it did not recognize, so an MCP server
//! still running the previous build beside the new `current` made every read of both a cold one (1.1 s instead of 0.04 s on live).
//! The binaries here are copies of the test's `tks` with different modification times, which is what makes two builds two versions.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // class tests: a test fails by panicking

use serde_json::json;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

fn run(bin: &Path, args: &[&str]) {
    let out = Command::new(bin)
        .env_remove("TKS_HTTP_TOKEN")
        .env_remove("TKS_CORPUS")
        .env_remove("TKS_DB")
        .env_remove("TKS_INDEX_CACHE")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A copy of the test's binary whose modification time is `days` days back: another version for the caches' code key.
fn version(dir: &Path, name: &str, days: u64) -> PathBuf {
    let p = dir.join(name);
    std::fs::copy(env!("CARGO_BIN_EXE_tks"), &p).unwrap();
    let f = std::fs::File::options().write(true).open(&p).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(86_400 * days + 60))
        .unwrap();
    p
}

fn set_age(p: &Path, secs: u64) {
    let f = std::fs::File::open(p).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(secs))
        .unwrap();
}

/// Every read-cache file under the cache directory: relative path -> (inode, modification time). A rewrite is a rename, so a
/// rewritten file has a new inode.
fn snap(cache: &Path) -> BTreeMap<String, (u64, SystemTime)> {
    use std::os::unix::fs::MetadataExt as _;
    let mut out = BTreeMap::new();
    let mut stack = vec![cache.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let m = e.metadata().unwrap();
            if m.is_dir() {
                stack.push(e.path());
            } else if e.file_name().to_string_lossy().contains(".rs.") {
                out.insert(
                    e.path().strip_prefix(cache).unwrap().display().to_string(),
                    (m.ino(), m.modified().unwrap()),
                );
            }
        }
    }
    out
}

fn changed(a: &BTreeMap<String, (u64, SystemTime)>, b: &BTreeMap<String, (u64, SystemTime)>) -> Vec<String> {
    b.iter()
        .filter(|(k, v)| a.get(*k) != Some(*v))
        .map(|(k, _)| k.clone())
        .chain(a.keys().filter(|k| !b.contains_key(*k)).map(|k| format!("-{k}")))
        .collect()
}

fn init(dir: &Path, bin: &Path) -> PathBuf {
    let ws = dir.join("ws");
    let seed = dir.join("seed.json");
    std::fs::write(
        &seed,
        json!({"persons": {"orla": {"type": "Person", "name": "Orla Venn", "aliases": ["Orla Venn", "Orla"]}},
               "projects": {"quill": {"type": "Project", "name": "Quillmere migration", "aliases": ["Quillmere migration"]}}})
        .to_string(),
    )
    .unwrap();
    run(
        bin,
        &["init", ws.to_str().unwrap(), "--seed", seed.to_str().unwrap()],
    );
    ws
}

/// A document written through `tks mcp` (the write the daily pipeline makes): the database changes, every version's caches go stale.
fn add_doc(bin: &Path, ws: &Path, key: &str, text: &str) {
    let mut child = Command::new(bin)
        .args(["mcp", "--workspace", ws.to_str().unwrap(), "--tools", "owner"]) // SB-1: tks_add_document is an owner tool
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let stdin = child.stdin.as_mut().unwrap();
    for (i, (m, p)) in [
        (
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}),
        ),
        (
            "tools/call",
            json!({"name": "tks_add_document", "arguments": {"external_key": key, "text": text, "date": "2030-05-14",
                   "fidelity": "STT_SUMMARY", "idempotency_key": format!("class-mv-{key}")}}),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "id": i + 1, "method": m, "params": p})
        )
        .unwrap();
    }
    drop(child.stdin.take());
    let _ = child.wait();
}

fn cache_dir(ws: &Path) -> PathBuf {
    // `<out>/cache` (init's layout); found rather than assumed, so a layout change fails with a clear message
    let mut found = Vec::new();
    let mut stack = vec![ws.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            if e.metadata().unwrap().is_dir() {
                if e.file_name() == "cache" {
                    found.push(e.path());
                } else {
                    stack.push(e.path());
                }
            }
        }
    }
    assert_eq!(found.len(), 1, "one cache directory: {found:?}");
    found.remove(0)
}

/// MV-1 (every read path that keeps a disk cache, binaries alternating in several orders, with writes between rounds): after the
/// first read of each binary on a database state, no later read of any binary rewrites, removes or creates a read-cache file, and a
/// binary never touches another binary's files. Near misses: the same binary twice shares one directory; a write makes each
/// binary rebuild exactly once.
#[test]
fn class_two_binaries_never_rebuild_each_others_read_caches() {
    let tmp = tempfile::tempdir().unwrap();
    let a = version(tmp.path(), "tks-a", 3);
    let b = version(tmp.path(), "tks-b", 1);
    let c = version(tmp.path(), "tks-c", 0);
    let ws = init(tmp.path(), &a);
    add_doc(
        &a,
        &ws,
        "mv-1",
        "Quillmere migration sync.\n\nOrla Venn owns the Quillmere migration. Orla will send the cutover plan by 2030-06-01.\n",
    );
    let w = ws.to_str().unwrap();
    let reads: [&[&str]; 6] = [
        &["search", "cutover"],
        &["entity", "Orla Venn"],
        &["asks", "--person", "orla"],
        &["recall", "who owns the Quillmere migration"],
        &["commitments"],
        &["timeline", "Quillmere migration"],
    ];
    // orders of the binaries within a round: two versions, three versions, the same binary twice (the near miss)
    let orders: [&[&Path]; 4] = [&[&a, &b], &[&b, &a], &[&a, &b, &c], &[&a, &a]];
    let cache = cache_dir(&ws);
    let mut bad = Vec::new();
    for (oi, order) in orders.iter().enumerate() {
        // a new database state: every version's caches are stale
        add_doc(
            &c,
            &ws,
            &format!("mv-o{oi}"),
            &format!("Quillmere status {oi}.\n\nOrla Venn reported the dry run {oi} passed.\n"),
        );
        let mut first_of: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for round in 0..3 {
            for bin in *order {
                for r in reads {
                    let before = snap(&cache);
                    let mut args = vec!["--workspace", w];
                    args.extend_from_slice(r);
                    run(bin, &args);
                    let after = snap(&cache);
                    let moved = changed(&before, &after);
                    let name = bin.file_name().unwrap().to_string_lossy().to_string();
                    if round == 0 {
                        first_of.entry(name.clone()).or_default().extend(moved.clone());
                    } else if !moved.is_empty() {
                        bad.push(format!("order {oi} round {round} {name} {r:?} rewrote {moved:?}"));
                    }
                }
            }
        }
        // each binary wrote only its own version directory, and every binary of the order has one
        let dirs: Vec<String> = first_of
            .values()
            .map(|files| {
                let mut tops: Vec<&str> = files
                    .iter()
                    .map(|f| f.trim_start_matches('-').split('/').next().unwrap_or(""))
                    .collect();
                tops.sort_unstable();
                tops.dedup();
                tops.join(",")
            })
            .collect();
        for (bin, d) in first_of.keys().zip(&dirs) {
            if d.is_empty() || d.contains(',') || !d.starts_with("rs-") {
                bad.push(format!(
                    "order {oi}: {bin} wrote {d:?}, not one rs-* directory of its own"
                ));
            }
        }
        let mut uniq = dirs.clone();
        uniq.sort_unstable();
        uniq.dedup();
        if uniq.len() != dirs.len() {
            bad.push(format!("order {oi}: two binaries shared a directory: {dirs:?}"));
        }
    }
    // near miss: the same binary twice is one version
    let mut tags: Vec<String> = std::fs::read_dir(&cache)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with("rs-"))
        .collect();
    tags.sort_unstable();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    assert_eq!(tags.len(), 3, "three versions, three directories: {tags:?}");
}

/// MV-1 sweep: the next index write of any binary removes another version's directory and the pre-MV-1 files once nothing wrote
/// them for two days, and keeps everything else. Near misses: another version written an hour ago, this binary's own directory
/// however old, files of other modules in the cache directory (the score caches), a pre-MV-1 file written recently.
#[test]
fn class_stale_read_cache_versions_are_swept() {
    let tmp = tempfile::tempdir().unwrap();
    let a = version(tmp.path(), "tks-a", 2);
    let ws = init(tmp.path(), &a);
    let w = ws.to_str().unwrap();
    run(&a, &["--workspace", w, "search", "cutover"]);
    let cache = cache_dir(&ws);
    let own: Vec<PathBuf> = std::fs::read_dir(&cache)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("rs-"))
        .collect();
    assert_eq!(own.len(), 1, "{own:?}");
    let own = own[0].clone();
    let day = 86_400;
    let mk = |rel: &str, age: u64| {
        let p = cache.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"x").unwrap();
        set_age(&p, age);
        if p.parent().unwrap() != cache {
            set_age(p.parent().unwrap(), age);
        }
        p
    };
    let cases = [
        // (file, age, removed)
        ("rs-00000000000000aa/search_index.rs.bin", 3 * day, true),
        ("rs-00000000000000bb/commitments.rs.bin", 10 * day, true),
        ("rs-00000000000000cc/search_index.rs.bin", 3600, false),
        ("search_index.rs.bin", 3 * day, true),
        ("search_index.rs.key", 3 * day, true),
        ("commitments.rs.bin", 5 * day, true),
        ("clarifications_queue-20-0-1-any.rs.bin", 3 * day, true),
        ("forms.rs.bin", 3600, false),
        ("pair_scores.rs.bin", 30 * day, false),
        ("review_scores.rs.bin", 30 * day, false),
        ("docstate-rs.sqlite", 30 * day, false),
    ];
    let paths: Vec<(PathBuf, bool)> = cases.iter().map(|(f, age, gone)| (mk(f, *age), *gone)).collect();
    set_age(&own, 30 * day);
    for e in std::fs::read_dir(&own).unwrap().flatten() {
        set_age(&e.path(), 30 * day);
    }
    // a write, then a read: the index is rebuilt and written, and the sweep runs
    add_doc(
        &a,
        &ws,
        "mv-sweep",
        "Quillmere migration notes.\n\nOrla Venn will draft the runbook.\n",
    );
    run(&a, &["--workspace", w, "search", "runbook"]);
    let mut bad = Vec::new();
    for ((f, _, _), (p, gone)) in cases.iter().zip(&paths) {
        let top = cache.join(f.split('/').next().unwrap());
        let exists = if f.contains('/') { top.exists() } else { p.exists() };
        if exists == *gone {
            bad.push(format!("{f}: removed {}, want {gone}", !exists));
        }
    }
    if !own.join("search_index.rs.bin").exists() {
        bad.push("this binary's own index was removed".into());
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
