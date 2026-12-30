//! D05 (WP06), class `class_two_processes_put_documents_and_both_entries_survive`: two or three PROCESSES put documents into one
//! workspace at once (a daily `add` beside an MCP or HTTP write). One of them stops at a step of its put (after it read the
//! manifest, or just before it commits) while the others run; then it goes on. Every put that succeeded must have its manifest
//! entry, and every manifest entry must agree with the database (current revision, every listed revision and its text hash). A
//! put that fails must leave the others' entries as they are (its undo restores only its own change).
//!
//! The children are this test binary run again with `TKS_WP06_CHILD` set ([`put_child`]); the barrier is a pair of files the
//! child's step hook ([`super::put::set_step_hook`]) writes and waits for.

use super::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tks_chunker::ChunkConfig;
use tks_store::{OpenMode, SqliteStore, Store, row_i64, row_str};
use tks_workspace::Workspace;

const NOW: &str = "2030-05-06T09:00:00Z";

fn cfg() -> ChunkConfig {
    ChunkConfig {
        chunk_target: 260,
        chunk_hard_max: 520,
        table_row_group: 2,
        ..ChunkConfig::default()
    }
}

fn ws_at(root: &Path) -> Workspace {
    Workspace::at(
        root.join("t.db"),
        root.join("corpus"),
        Some(root.to_path_buf()),
        Some("corpus"),
    )
}

fn new_ws(root: &Path) -> (Workspace, SqliteStore) {
    let c = root.join("corpus");
    std::fs::create_dir_all(c.join("docs")).unwrap();
    std::fs::write(c.join("seed.json"), "{}").unwrap();
    std::fs::write(c.join("manifest.json"), "{}").unwrap();
    let ws = ws_at(root);
    let st = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, NOW).unwrap();
    (ws, st)
}

/// One put of a child: `key`, `text`, `date`, `fidelity`.
#[derive(Clone)]
struct Put {
    key: String,
    text: String,
    date: String,
    fidelity: String,
}

fn put_in(st: &SqliteStore, ws: &Workspace, p: &Put) -> Result<PutResult> {
    let c = cfg();
    put_document(
        st,
        ws,
        &PutArgs {
            external_key: &p.key,
            text: &p.text,
            date: &p.date,
            fidelity: &p.fidelity,
            doc_id: None,
            revision: None,
            file_name: None,
            cfg: &c,
            extra_meta: None,
        },
    )
}

fn wait_for(path: &Path, max: Duration) -> bool {
    let t = Instant::now();
    while t.elapsed() < max {
        if path.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    path.exists()
}

/// The step hook of a child: at `TKS_WP06_MARK_AT` write `<sync>/read`; at `TKS_WP06_PAUSE_AT` also wait for `<sync>/go`.
fn child_hook(point: &str) {
    let Ok(sync) = std::env::var("TKS_WP06_SYNC") else {
        return;
    };
    let sync = PathBuf::from(sync);
    if std::env::var("TKS_WP06_MARK_AT").is_ok_and(|p| p == point) {
        let _ = std::fs::write(sync.join("read"), point);
    }
    if std::env::var("TKS_WP06_PAUSE_AT").is_ok_and(|p| p == point) {
        let _ = std::fs::write(sync.join("paused"), point);
        wait_for(&sync.join("go"), Duration::from_secs(20));
    }
}

/// The child: one put into the workspace at `TKS_WP06_CHILD`; `TKS_WP06_FAIL` arms that failure point. Exit 0 on success, a
/// panic (non-zero) on failure; the outcome is also written to `<sync>/result`.
#[test]
fn put_child() {
    let Ok(root) = std::env::var("TKS_WP06_CHILD") else {
        return;
    };
    super::put::set_step_hook(child_hook);
    let ws = ws_at(Path::new(&root));
    let st = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, NOW).expect("open");
    if let Ok(fp) = std::env::var("TKS_WP06_FAIL") {
        tks_core::failpoint::arm(&fp, 1);
    }
    let v = |k: &str| std::env::var(k).unwrap_or_default();
    let p = Put {
        key: v("TKS_WP06_KEY"),
        text: v("TKS_WP06_TEXT"),
        date: v("TKS_WP06_DATE"),
        fidelity: v("TKS_WP06_FID"),
    };
    // `TKS_WP06_OP=backfill`: the child is a reader-side writer (`documents.get`, a seed) that records what the manifest lists
    let r = if std::env::var("TKS_WP06_OP").is_ok_and(|o| o == "backfill") {
        backfill(&st, &ws).map(|_| PutResult {
            doc_id: String::new(),
            created: false,
            revision: 0,
            previous_revision: None,
            revision_changed: false,
            unchanged: true,
            diff: None,
            meta: Value::Null,
            warnings: Vec::new(),
        })
    } else {
        put_in(&st, &ws, &p)
    };
    let sync = PathBuf::from(v("TKS_WP06_SYNC"));
    let _ = std::fs::write(
        sync.join("result"),
        match &r {
            Ok(x) => format!("ok {} r{}", x.doc_id, x.revision),
            Err(e) => format!("err {}", e.message),
        },
    );
    if std::env::var("TKS_WP06_FAIL").is_err() {
        r.expect("put");
    }
}

struct Kid {
    child: Child,
    sync: PathBuf,
    fails: bool,
}

fn spawn(root: &Path, name: &str, p: &Put, pause_at: Option<&str>, fail: Option<&str>) -> Kid {
    let sync = root.join(format!("sync-{name}"));
    std::fs::create_dir_all(&sync).unwrap();
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args([
        "--exact",
        "revisions::class_wp06::put_child",
        "--nocapture",
        "--test-threads=1",
    ])
    .env("TKS_WP06_CHILD", root)
    .env("TKS_WP06_SYNC", &sync)
    .env("TKS_WP06_MARK_AT", "put:manifest_read")
    .env("TKS_WP06_KEY", &p.key)
    .env("TKS_WP06_TEXT", &p.text)
    .env("TKS_WP06_DATE", &p.date)
    .env("TKS_WP06_FID", &p.fidelity)
    .stdout(Stdio::null())
    .stderr(Stdio::piped());
    if let Some(pa) = pause_at {
        c.env("TKS_WP06_PAUSE_AT", pa);
    }
    if let Some(f) = fail {
        c.env("TKS_WP06_FAIL", f);
    }
    if p.key.is_empty() {
        c.env("TKS_WP06_OP", "backfill");
    }
    Kid {
        child: c.spawn().unwrap(),
        sync,
        fails: fail.is_some(),
    }
}

fn exited(k: &mut Kid) -> bool {
    matches!(k.child.try_wait(), Ok(Some(_)))
}

/// Every document of the database has one manifest entry and the reverse; each entry's revision and listed revisions (number and
/// text hash) are the database's; the file of the current revision exists.
fn agree(ws: &Workspace, st: &SqliteStore) -> Vec<String> {
    let man = read_manifest(ws);
    let mut bad = Vec::new();
    let docs: BTreeMap<String, (i64, String)> = st
        .query(
            "SELECT doc_id, current_revision, file FROM documents ORDER BY doc_id",
            &[],
        )
        .unwrap()
        .iter()
        .map(|r| {
            (
                row_str(r, "doc_id").unwrap().to_string(),
                (
                    row_i64(r, "current_revision").unwrap(),
                    row_str(r, "file").unwrap_or_default().to_string(),
                ),
            )
        })
        .collect();
    for d in man.keys() {
        if !docs.contains_key(d) {
            bad.push(format!("manifest entry {d} has no database row"));
        }
    }
    for (d, (cur, file)) in &docs {
        let Some(meta) = man.get(d) else {
            bad.push(format!("document {d} (revision {cur}) has no manifest entry"));
            continue;
        };
        let mrev = meta.get("revision").and_then(Value::as_i64).unwrap_or(1);
        if mrev != *cur {
            bad.push(format!("{d}: manifest revision {mrev}, database {cur}"));
        }
        let db_revs: BTreeMap<i64, String> = st
            .query(
                "SELECT revision, text_sha256 FROM document_revisions WHERE doc_id=? ORDER BY revision",
                &[json!(d)],
            )
            .unwrap()
            .iter()
            .map(|r| {
                (
                    row_i64(r, "revision").unwrap(),
                    row_str(r, "text_sha256").unwrap().to_string(),
                )
            })
            .collect();
        if let Some(list) = meta.get("revisions").and_then(Value::as_array) {
            let listed: BTreeMap<i64, String> = list
                .iter()
                .filter_map(|r| {
                    Some((
                        r.get("revision")?.as_i64()?,
                        r.get("text_sha256")?.as_str()?.to_string(),
                    ))
                })
                .collect();
            if listed != db_revs {
                bad.push(format!(
                    "{d}: manifest revisions {listed:?}, database {db_revs:?}"
                ));
            }
        } else if db_revs.len() != 1 {
            bad.push(format!(
                "{d}: no revision list in the manifest, {} revisions stored",
                db_revs.len()
            ));
        }
        if !ws.corpus_dir.join("docs").join(file).is_file() {
            bad.push(format!("{d}: file {file} missing"));
        }
    }
    bad
}

fn put_of(key: &str, body: &str, date: &str, fid: &str) -> Put {
    Put {
        key: key.into(),
        text: body.into(),
        date: date.into(),
        fidelity: fid.into(),
    }
}

/// A variant: documents put before the race (`seed`), the paused put `a` (where it pauses, whether it then fails), the others.
struct Variant {
    name: &'static str,
    seed: Vec<Put>,
    a: Put,
    pause_at: &'static str,
    fail: Option<&'static str>,
    others: Vec<Put>,
    /// external keys whose documents must exist afterwards
    expect_keys: Vec<&'static str>,
    /// external keys whose documents must NOT exist afterwards
    absent_keys: Vec<&'static str>,
}

#[allow(clippy::too_many_lines)] // the table of variants
fn variants() -> Vec<Variant> {
    let mail = |n: &str, who: &str, d: &str| {
        format!(
            "From: {who}\nSubject: {n} handover\n\n{who} will send the {n} checklist by {d}. Ravi Lund approves it.\n"
        )
    };
    let ticket = |n: &str, d: &str| {
        format!(
            "# Ticket {n}\n\nStatus: open. Owner: Wren Tamsin. Due {d}.\n\nThe {n} queue drains slowly.\n"
        )
    };
    let meeting = |n: &str, d: &str| {
        format!(
            "Attendees: Odile Brack, Fenn Garrow\n\n- Fenn to ship {n} by {d}\n- Odile reviews the {n} rollout\n"
        )
    };
    let design = |n: &str, v: u8| {
        format!(
            "# {n} design\n\n## Goals\n\nThe {n} service moves to version {v}.\n\n## Plan\n\nPhase {v} of {n}.\n"
        )
    };
    vec![
        Variant {
            name: "create beside create (design, meeting)",
            seed: vec![],
            a: put_of(
                "design/kestrel",
                &design("Kestrel", 1),
                "2030-05-02",
                "DESIGN_DOC",
            ),
            pause_at: "put:manifest_read",
            fail: None,
            others: vec![put_of(
                "meeting/kestrel-sync",
                &meeting("Kestrel", "2030-05-09"),
                "2030-05-03",
                "STT_SUMMARY",
            )],
            expect_keys: vec!["design/kestrel", "meeting/kestrel-sync"],
            absent_keys: vec![],
        },
        Variant {
            name: "revision beside create (mail revised, ticket new)",
            seed: vec![put_of(
                "mail/m-4417",
                &mail("Larkspur", "Ines Vadde", "2031-01-10"),
                "2031-01-04",
                "RAW_TRANSCRIPT",
            )],
            a: put_of(
                "mail/m-4417",
                &mail("Larkspur", "Ines Vadde", "2031-01-24"),
                "2031-01-05",
                "RAW_TRANSCRIPT",
            ),
            pause_at: "put:manifest_read",
            fail: None,
            others: vec![put_of(
                "ticket/LK-88",
                &ticket("LK-88", "2031-01-30"),
                "2031-01-05",
                "DERIVED",
            )],
            expect_keys: vec!["mail/m-4417", "ticket/LK-88"],
            absent_keys: vec![],
        },
        Variant {
            name: "create beside revision (the paused one is new)",
            seed: vec![put_of(
                "design/osprey",
                &design("Osprey", 2),
                "2029-11-01",
                "DESIGN_DOC",
            )],
            a: put_of(
                "ticket/OS-12",
                &ticket("OS-12", "2029-11-20"),
                "2029-11-03",
                "DERIVED",
            ),
            pause_at: "put:manifest_read",
            fail: None,
            others: vec![put_of(
                "design/osprey",
                &design("Osprey", 3),
                "2029-11-04",
                "DESIGN_DOC",
            )],
            expect_keys: vec!["ticket/OS-12", "design/osprey"],
            absent_keys: vec![],
        },
        Variant {
            name: "two revisions of two documents",
            seed: vec![
                put_of(
                    "meeting/heron",
                    &meeting("Heron", "2030-08-01"),
                    "2030-07-20",
                    "STT_SUMMARY",
                ),
                put_of(
                    "mail/m-9001",
                    &mail("Heron", "Pia Selm", "2030-08-02"),
                    "2030-07-21",
                    "RAW_TRANSCRIPT",
                ),
            ],
            a: put_of(
                "meeting/heron",
                &meeting("Heron", "2030-08-15"),
                "2030-07-27",
                "STT_SUMMARY",
            ),
            pause_at: "put:manifest_read",
            fail: None,
            others: vec![put_of(
                "mail/m-9001",
                &mail("Heron", "Pia Selm", "2030-08-16"),
                "2030-07-28",
                "RAW_TRANSCRIPT",
            )],
            expect_keys: vec!["meeting/heron", "mail/m-9001"],
            absent_keys: vec![],
        },
        Variant {
            name: "two revisions of ONE document (both revisions kept)",
            seed: vec![put_of(
                "design/plover",
                &design("Plover", 1),
                "2031-03-01",
                "DESIGN_DOC",
            )],
            a: put_of("design/plover", &design("Plover", 2), "2031-03-02", "DESIGN_DOC"),
            pause_at: "put:manifest_read",
            fail: None,
            others: vec![put_of(
                "design/plover",
                &design("Plover", 4),
                "2031-03-03",
                "DESIGN_DOC",
            )],
            expect_keys: vec!["design/plover"],
            absent_keys: vec![],
        },
        Variant {
            name: "three processes: create paused, then a create and a revision",
            seed: vec![put_of(
                "ticket/GN-3",
                &ticket("GN-3", "2030-02-11"),
                "2030-02-01",
                "DERIVED",
            )],
            a: put_of(
                "mail/m-0310",
                &mail("Gannet", "Juno Alba", "2030-02-14"),
                "2030-02-02",
                "RAW_TRANSCRIPT",
            ),
            pause_at: "put:manifest_read",
            fail: None,
            others: vec![
                put_of(
                    "meeting/gannet",
                    &meeting("Gannet", "2030-02-20"),
                    "2030-02-03",
                    "STT_SUMMARY",
                ),
                put_of(
                    "ticket/GN-3",
                    &ticket("GN-3", "2030-02-25"),
                    "2030-02-03",
                    "DERIVED",
                ),
            ],
            expect_keys: vec!["mail/m-0310", "meeting/gannet", "ticket/GN-3"],
            absent_keys: vec![],
        },
        Variant {
            name: "a failing create beside a committing create",
            seed: vec![],
            a: put_of("design/tern", &design("Tern", 1), "2029-06-10", "DESIGN_DOC"),
            pause_at: "put:before_commit",
            fail: Some("created:before_commit"),
            others: vec![put_of(
                "ticket/TN-7",
                &ticket("TN-7", "2029-06-30"),
                "2029-06-11",
                "DERIVED",
            )],
            expect_keys: vec!["ticket/TN-7"],
            absent_keys: vec!["design/tern"],
        },
        Variant {
            name: "a failing revision beside a committing revision",
            seed: vec![
                put_of(
                    "mail/m-7310",
                    &mail("Shrike", "Ola Penn", "2030-10-05"),
                    "2030-10-01",
                    "RAW_TRANSCRIPT",
                ),
                put_of(
                    "meeting/shrike",
                    &meeting("Shrike", "2030-10-08"),
                    "2030-10-01",
                    "STT_SUMMARY",
                ),
            ],
            a: put_of(
                "mail/m-7310",
                &mail("Shrike", "Ola Penn", "2030-10-19"),
                "2030-10-02",
                "RAW_TRANSCRIPT",
            ),
            pause_at: "put:before_commit",
            fail: Some("revision:before_commit"),
            others: vec![put_of(
                "meeting/shrike",
                &meeting("Shrike", "2030-10-22"),
                "2030-10-02",
                "STT_SUMMARY",
            )],
            expect_keys: vec!["mail/m-7310", "meeting/shrike"],
            absent_keys: vec![],
        },
        // the other process only records what the manifest lists (a `documents.get` or a seed beside an `add`): it must not record
        // the paused put's document from its manifest entry a second time
        Variant {
            name: "a backfill beside a create that wrote its manifest entry",
            seed: vec![],
            a: put_of(
                "mail/m-2207",
                &mail("Avocet", "Juno Alba", "2031-07-14"),
                "2031-07-01",
                "RAW_TRANSCRIPT",
            ),
            pause_at: "put:before_commit",
            fail: None,
            others: vec![put_of("", "", "", "")],
            expect_keys: vec!["mail/m-2207"],
            absent_keys: vec![],
        },
        Variant {
            name: "a backfill beside a revision that wrote its manifest entry",
            seed: vec![put_of(
                "design/egret",
                &design("Egret", 1),
                "2030-12-01",
                "DESIGN_DOC",
            )],
            a: put_of("design/egret", &design("Egret", 2), "2030-12-02", "DESIGN_DOC"),
            pause_at: "put:before_commit",
            fail: None,
            others: vec![put_of("", "", "", "")],
            expect_keys: vec!["design/egret"],
            absent_keys: vec![],
        },
        // near-miss: the other put is the same text again (a no-op): nothing to lose, no extra revision
        Variant {
            name: "near-miss: the other put changes nothing",
            seed: vec![put_of(
                "ticket/WR-1",
                &ticket("WR-1", "2031-06-01"),
                "2031-05-20",
                "DERIVED",
            )],
            a: put_of("design/wren", &design("Wren", 1), "2031-05-21", "DESIGN_DOC"),
            pause_at: "put:manifest_read",
            fail: None,
            others: vec![put_of(
                "ticket/WR-1",
                &ticket("WR-1", "2031-06-01"),
                "2031-05-21",
                "DERIVED",
            )],
            expect_keys: vec!["design/wren", "ticket/WR-1"],
            absent_keys: vec![],
        },
    ]
}

/// D05 (WP06, TLA `IncrementalIngest_asis_putlock`, `PutLock`): see the module documentation.
#[test]
#[allow(clippy::too_many_lines)] // spawn, barrier, wait, then every check of one variant
fn class_two_processes_put_documents_and_both_entries_survive() {
    let mut failures = Vec::new();
    for v in variants() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (ws, st) = new_ws(root);
        for p in &v.seed {
            put_in(&st, &ws, p).unwrap();
        }
        let seeded_revs: BTreeMap<String, i64> = st
            .query("SELECT external_key, current_revision FROM documents", &[])
            .unwrap()
            .iter()
            .map(|r| {
                (
                    row_str(r, "external_key").unwrap().to_string(),
                    row_i64(r, "current_revision").unwrap(),
                )
            })
            .collect();
        drop(st);
        let a = spawn(root, "a", &v.a, Some(v.pause_at), v.fail);
        assert!(
            wait_for(&a.sync.join("paused"), Duration::from_secs(60)),
            "{}: the paused put never reached {}",
            v.name,
            v.pause_at
        );
        let mut kids: Vec<Kid> = v
            .others
            .iter()
            .enumerate()
            .map(|(i, p)| spawn(root, &format!("b{i}"), p, None, None))
            .collect();
        // An unblocked put reads the manifest and runs to its end at once; one that waits for the write lock does neither. Wait
        // for the others' manifest read (2 s), then for them to finish (1.5 s), then let the paused one go on.
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(2) && !kids.iter().all(|k| k.sync.join("read").exists()) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(1500) && !kids.iter_mut().all(exited) {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::fs::write(a.sync.join("go"), "go").unwrap();
        let mut all = vec![a];
        all.append(&mut kids);
        for k in all {
            let fails = k.fails;
            let sync = k.sync.clone();
            let o = k.child.wait_with_output().unwrap();
            let res = std::fs::read_to_string(sync.join("result")).unwrap_or_default();
            if !fails && !o.status.success() {
                failures.push(format!(
                    "{}: a put failed: {res} {}",
                    v.name,
                    String::from_utf8_lossy(&o.stderr)
                        .lines()
                        .rev()
                        .take(3)
                        .collect::<Vec<_>>()
                        .join(" | ")
                ));
            }
            if fails && !res.starts_with("err") {
                failures.push(format!("{}: the armed put did not fail: {res}", v.name));
            }
        }
        let st = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, NOW).unwrap();
        for b in agree(&ws, &st) {
            failures.push(format!("{}: {b}", v.name));
        }
        let keys: BTreeMap<String, i64> = st
            .query("SELECT external_key, current_revision FROM documents", &[])
            .unwrap()
            .iter()
            .map(|r| {
                (
                    row_str(r, "external_key").unwrap().to_string(),
                    row_i64(r, "current_revision").unwrap(),
                )
            })
            .collect();
        for k in &v.expect_keys {
            if !keys.contains_key(*k) {
                failures.push(format!("{}: {k} is not stored", v.name));
            }
        }
        for k in &v.absent_keys {
            if keys.contains_key(*k) {
                failures.push(format!("{}: {k} (the failed put) is stored", v.name));
            }
        }
        // every successful revising put added exactly one revision
        let mut want: BTreeMap<String, i64> = seeded_revs.clone();
        let mut all: Vec<&Put> = vec![&v.a];
        all.extend(v.others.iter());
        for p in all {
            let failed = std::ptr::eq(p, &raw const v.a) && v.fail.is_some();
            if failed {
                continue;
            }
            if p.key.is_empty() {
                continue; // a backfill adds no revision
            }
            let same = v.seed.iter().any(|s| s.key == p.key && s.text == p.text);
            let e = want.entry(p.key.clone()).or_insert(0);
            if !same {
                *e += 1;
            }
        }
        if keys != want {
            failures.push(format!("{}: revisions {keys:?}, expected {want:?}", v.name));
        }
    }
    assert!(
        failures.is_empty(),
        "D05 lost or torn entries:\n{}",
        failures.join("\n")
    );
}
