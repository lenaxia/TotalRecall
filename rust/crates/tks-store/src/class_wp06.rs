//! D14 (WP06): a read-only reader never returns a result that mixes two database versions.
//!
//! - `class_read_only_reader_never_returns_a_torn_result`: a long-lived read-only store opened on a cleanly closed database (the
//!   open that uses `immutable=1`) runs one statement; between two of its rows a writer (another thread, its own connection)
//!   commits a change of every row and checkpoints it into the main file. The statement's answer must be ONE version: every row of
//!   the old state or every row of the new one, or a retryable `WORKSPACE_LOCKED` when the database changed under every attempt.
//! - `class_read_only_store_unit_runs_on_a_mode_ro_connection`: a unit of work of a read-only store reads one snapshot: it runs on a
//!   `mode=ro` connection (the `-shm` index exists while it runs), so a writer's commit between its statements is not seen; where
//!   that connection cannot be opened (a read-only directory) the unit stays on the immutable one and its commit answers a
//!   retryable `WORKSPACE_LOCKED` when the database changed.

use crate::sqlite::set_row_step_hook;
use crate::{OpenMode, SqliteStore, Store};
use serde_json::Value;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use tks_core::ErrorCode;

const NOW: &str = "2030-04-01T00:00:00Z";
const ROWS: i64 = 1200;

/// A database with table `wp06(id, v, pad)`: `ROWS` rows of version 0, closed cleanly (no `-wal`, no `-shm`).
fn clean_db(dir: &Path) -> PathBuf {
    let p = dir.join("live.db");
    {
        let s = SqliteStore::open(&p, OpenMode::ReadWrite, NOW).unwrap();
        s.execute_batch("CREATE TABLE wp06 (id INTEGER PRIMARY KEY, v INTEGER NOT NULL, pad TEXT NOT NULL)")
            .unwrap();
        s.begin().unwrap();
        for i in 1..=ROWS {
            s.execute(
                "INSERT INTO wp06(id, v, pad) VALUES (?, 0, ?)",
                &[Value::from(i), Value::from(format!("{i:06}-{}", "q".repeat(180)))],
            )
            .unwrap();
        }
        s.commit().unwrap();
    }
    for side in ["-wal", "-shm"] {
        assert!(
            !Path::new(&format!("{}{side}", p.display())).exists(),
            "not closed cleanly: {side}"
        );
    }
    p
}

/// A writer: moves every row to version `v + 1`, with a change of shape, then checkpoints and closes.
#[derive(Clone, Copy, Debug)]
enum Writer {
    Update,
    Insert,
    Delete,
    Grow,
    Vacuum,
}

fn write_once(path: &Path, w: Writer, checkpoint: bool) -> Option<rusqlite::Connection> {
    let c = rusqlite::Connection::open(path).unwrap();
    c.busy_timeout(std::time::Duration::from_secs(10)).unwrap();
    let sql = match w {
        Writer::Update => "UPDATE wp06 SET v = v + 1".to_string(),
        Writer::Insert => format!(
            "UPDATE wp06 SET v = v + 1; INSERT INTO wp06(v, pad) SELECT v, pad || 'n' FROM wp06 WHERE id <= {}",
            ROWS / 4
        ),
        Writer::Delete => "UPDATE wp06 SET v = v + 1; DELETE FROM wp06 WHERE id % 3 = 0".to_string(),
        Writer::Grow => "UPDATE wp06 SET v = v + 1, pad = pad || pad".to_string(),
        Writer::Vacuum => "UPDATE wp06 SET v = v + 1; DELETE FROM wp06 WHERE id % 5 = 0".to_string(),
    };
    c.execute_batch(&format!("BEGIN IMMEDIATE; {sql}; COMMIT"))
        .unwrap();
    if matches!(w, Writer::Vacuum) {
        c.execute_batch("VACUUM").unwrap();
    }
    if checkpoint {
        c.execute_batch("PRAGMA wal_checkpoint(PASSIVE)").unwrap();
        drop(c);
        None
    } else {
        Some(c)
    }
}

struct HookCfg {
    path: PathBuf,
    writer: Writer,
    at_row: usize,
    /// how many statements the writer disturbs (`usize::MAX`: every attempt)
    times: usize,
    checkpoint: bool,
    /// writer processes kept alive (no checkpoint) and their release files
    kept: Vec<(std::process::Child, PathBuf)>,
    /// writers started so far (names their sync files)
    started: usize,
}

thread_local! {
    static HOOK: RefCell<Option<HookCfg>> = const { RefCell::new(None) };
}

/// The writer of the hook, as a real separate process (this test binary again, [`writer_child`]): a writer thread of the same
/// process would share SQLite's in-process lock bookkeeping with the reader.
fn hook(n: usize) {
    HOOK.with(|h| {
        let mut h = h.borrow_mut();
        let Some(cfg) = h.as_mut() else { return };
        if n != cfg.at_row || cfg.times == 0 {
            return;
        }
        cfg.times = cfg.times.saturating_sub(1);
        cfg.started += 1;
        let done = cfg.path.with_extension(format!("w{}.done", cfg.started));
        let release = cfg.path.with_extension(format!("w{}.release", cfg.started));
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "class_wp06::writer_child",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("TKS_WP06_W_DB", &cfg.path)
            .env("TKS_WP06_W_KIND", format!("{:?}", cfg.writer))
            .env("TKS_WP06_W_CKPT", if cfg.checkpoint { "1" } else { "0" })
            .env("TKS_WP06_W_DONE", &done)
            .env("TKS_WP06_W_RELEASE", &release)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        if cfg.checkpoint {
            assert!(child.wait().unwrap().success(), "writer process failed");
        } else {
            let t = std::time::Instant::now();
            while !done.exists() && t.elapsed() < std::time::Duration::from_secs(30) {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            cfg.kept.push((child, release));
        }
    });
}

/// One writer process ([`writer_child`]) that commits, checkpoints and exits.
fn write_by_process(path: &Path, w: Writer) {
    let st = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "class_wp06::writer_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("TKS_WP06_W_DB", path)
        .env("TKS_WP06_W_KIND", format!("{w:?}"))
        .env("TKS_WP06_W_CKPT", "1")
        .env("TKS_WP06_W_DONE", path.with_extension("wp.done"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(st.success(), "writer process failed");
}

/// The writer process of [`hook`]: one [`write_once`]; without a checkpoint it keeps its connection open until released.
#[test]
fn writer_child() {
    let Ok(db) = std::env::var("TKS_WP06_W_DB") else {
        return;
    };
    let w = match std::env::var("TKS_WP06_W_KIND").unwrap_or_default().as_str() {
        "Insert" => Writer::Insert,
        "Delete" => Writer::Delete,
        "Grow" => Writer::Grow,
        "Vacuum" => Writer::Vacuum,
        _ => Writer::Update,
    };
    let ckpt = std::env::var("TKS_WP06_W_CKPT").is_ok_and(|v| v == "1");
    let kept = write_once(Path::new(&db), w, ckpt);
    let _ = std::fs::write(std::env::var("TKS_WP06_W_DONE").unwrap_or_default(), "done");
    if kept.is_some() {
        let rel = PathBuf::from(std::env::var("TKS_WP06_W_RELEASE").unwrap_or_default());
        let t = std::time::Instant::now();
        while !rel.exists() && t.elapsed() < std::time::Duration::from_secs(60) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

/// `(version, count)` of the whole table now, through a fresh read-only store (`immutable=1` on a cleanly closed file, so it
/// leaves no side file that would change how the reader under test opens).
fn state_now(path: &Path) -> (i64, i64) {
    let s = SqliteStore::open(path, OpenMode::ReadOnly, "").unwrap();
    let r = s.query("SELECT MAX(v) v, COUNT(*) n FROM wp06", &[]).unwrap();
    (r[0]["v"].as_i64().unwrap_or(-1), r[0]["n"].as_i64().unwrap_or(-1))
}

fn digest_now(path: &Path) -> String {
    SqliteStore::open(path, OpenMode::ReadOnly, "")
        .unwrap()
        .rows_digest("SELECT id, v, pad FROM wp06 ORDER BY id")
        .unwrap()
}

/// What one statement of the reader answered: one version (`Ok`), or the reason it is torn (`Err`).
fn one_version(rows: &[crate::Row], before: (i64, i64), after: (i64, i64)) -> Result<(), String> {
    let vs: std::collections::BTreeSet<i64> = rows
        .iter()
        .filter_map(|r| r.get("v").and_then(Value::as_i64))
        .collect();
    if vs.len() != 1 {
        return Err(format!("{} rows with versions {vs:?}", rows.len()));
    }
    let v = *vs.iter().next().unwrap_or(&-1);
    let want = if v == before.0 {
        before.1
    } else if v == after.0 {
        after.1
    } else {
        -1
    };
    let n = i64::try_from(rows.len()).unwrap_or(-1);
    if n != want {
        return Err(format!("version {v} with {n} rows (that version has {want})"));
    }
    let ids: Vec<i64> = rows
        .iter()
        .filter_map(|r| r.get("id").and_then(Value::as_i64))
        .collect();
    if ids.windows(2).any(|w| w[0] >= w[1]) {
        return Err("ids out of order".into());
    }
    Ok(())
}

fn gen_of(s: &SqliteStore) -> String {
    s.change_token()
        .and_then(|t| t.split(':').next().map(str::to_string))
        .unwrap_or_default()
}

/// D14 (TLA `WalOpen_asis_postvalidate`, `WalOpen_asis_postvalidate_fresh`: `PostValidate`).
#[test]
#[allow(clippy::too_many_lines)] // the table of variants and the check of each
fn class_read_only_reader_never_returns_a_torn_result() {
    struct V {
        name: &'static str,
        writer: Writer,
        at_row: usize,
        times: usize,
        checkpoint: bool,
        digest: bool,
    }
    let variants = [
        V {
            name: "update every row, mid-statement",
            writer: Writer::Update,
            at_row: 600,
            times: 1,
            checkpoint: true,
            digest: false,
        },
        V {
            name: "insert rows (page splits), early",
            writer: Writer::Insert,
            at_row: 40,
            times: 1,
            checkpoint: true,
            digest: false,
        },
        V {
            name: "delete rows, late",
            writer: Writer::Delete,
            at_row: 1100,
            times: 1,
            checkpoint: true,
            digest: false,
        },
        V {
            name: "rows grow (overflow pages)",
            writer: Writer::Grow,
            at_row: 300,
            times: 1,
            checkpoint: true,
            digest: false,
        },
        V {
            name: "vacuum rewrites the file",
            writer: Writer::Vacuum,
            at_row: 500,
            times: 1,
            checkpoint: true,
            digest: false,
        },
        V {
            name: "rows_digest, update mid-way",
            writer: Writer::Update,
            at_row: 700,
            times: 1,
            checkpoint: true,
            digest: true,
        },
        V {
            name: "rows_digest, insert early",
            writer: Writer::Insert,
            at_row: 10,
            times: 1,
            checkpoint: true,
            digest: true,
        },
        V {
            name: "a writer under every attempt",
            writer: Writer::Update,
            at_row: 200,
            times: usize::MAX,
            checkpoint: true,
            digest: false,
        },
        // near-miss: the writer only appends to its WAL and stays open (the main file is unchanged under the statement)
        V {
            name: "near-miss: WAL only, no checkpoint",
            writer: Writer::Update,
            at_row: 600,
            times: 1,
            checkpoint: false,
            digest: false,
        },
    ];
    let mut bad = Vec::new();
    for v in &variants {
        let dir = tempfile::tempdir().unwrap();
        let p = clean_db(dir.path());
        let reader = SqliteStore::open_read_only(&p).unwrap();
        // the long-lived reader has answered before (as `tks mcp --read-only` has), from other tables: the pages of `wp06` are not
        // in its cache yet
        reader
            .query("SELECT COUNT(*) n FROM schema_migrations", &[])
            .unwrap();
        let before = state_now(&p);
        let before_digest = digest_now(&p);
        HOOK.with(|h| {
            *h.borrow_mut() = Some(HookCfg {
                path: p.clone(),
                writer: v.writer,
                at_row: v.at_row,
                times: v.times,
                checkpoint: v.checkpoint,
                kept: Vec::new(),
                started: 0,
            });
        });
        set_row_step_hook(Some(hook));
        let r = if v.digest {
            reader
                .rows_digest("SELECT id, v, pad FROM wp06 ORDER BY id")
                .map(|d| (Vec::new(), Some(d)))
        } else {
            reader
                .query("SELECT id, v FROM wp06 ORDER BY id", &[])
                .map(|rows| (rows, None))
        };
        set_row_step_hook(None);
        let kept = HOOK
            .with(|h| h.borrow_mut().take())
            .map(|c| c.kept)
            .unwrap_or_default();
        let after = state_now(&p);
        let after_digest = digest_now(&p);
        for (mut child, release) in kept {
            let _ = std::fs::write(&release, "go");
            let _ = child.wait();
        }
        match r {
            Ok((_, Some(d))) => {
                if d != before_digest && d != after_digest {
                    bad.push(format!("{}: digest of neither version", v.name));
                }
            }
            Ok((rows, None)) => {
                if let Err(why) = one_version(&rows, before, after) {
                    bad.push(format!("{}: torn result: {why}", v.name));
                }
            }
            Err(e) if e.code == ErrorCode::WorkspaceLocked && e.retryable && v.times == usize::MAX => {}
            Err(e) => bad.push(format!("{}: error {:?} {}", v.name, e.code, e.message)),
        }
    }
    // near-miss: no writer at all: one version, and the connection is not opened again for nothing
    let dir = tempfile::tempdir().unwrap();
    let p = clean_db(dir.path());
    let reader = SqliteStore::open_read_only(&p).unwrap();
    let g = gen_of(&reader);
    let rows = reader.query("SELECT id, v FROM wp06 ORDER BY id", &[]).unwrap();
    if let Err(why) = one_version(&rows, (0, ROWS), (0, ROWS)) {
        bad.push(format!("no writer: {why}"));
    }
    if gen_of(&reader) != g {
        bad.push("no writer: the reader was opened again".into());
    }
    assert!(bad.is_empty(), "D14 torn reads:\n{}", bad.join("\n"));
}

/// D14 (TLA `WalOpen_asis_unit`: `UnitOnRo`).
#[test]
fn class_read_only_store_unit_runs_on_a_mode_ro_connection() {
    let mut bad = Vec::new();
    let shm = |p: &Path| PathBuf::from(format!("{}-shm", p.display()));
    for (name, writer) in [
        ("update", Some(Writer::Update)),
        ("insert", Some(Writer::Insert)),
        ("delete", Some(Writer::Delete)),
        ("vacuum", Some(Writer::Vacuum)),
        ("near-miss: no writer", None),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let p = clean_db(dir.path());
        let ro = SqliteStore::open_read_only(&p).unwrap();
        ro.query("SELECT COUNT(*) n FROM schema_migrations", &[]).unwrap();
        ro.begin().unwrap();
        let first = ro.query("SELECT v FROM wp06 WHERE id <= 50", &[]).unwrap();
        if !shm(&p).exists() {
            bad.push(format!(
                "{name}: the unit does not run on a mode=ro connection (no -shm)"
            ));
        }
        if let Some(w) = writer {
            write_by_process(&p, w);
        }
        let all = match ro.query("SELECT COUNT(*) n, MIN(v) lo, MAX(v) hi FROM wp06", &[]) {
            Ok(a) => a,
            Err(e) => {
                bad.push(format!(
                    "{name}: the unit's second statement failed: {}",
                    e.message
                ));
                let _ = ro.rollback();
                continue;
            }
        };
        let (n, lo, hi) = (
            all[0]["n"].as_i64().unwrap_or(-1),
            all[0]["lo"].as_i64().unwrap_or(-1),
            all[0]["hi"].as_i64().unwrap_or(-1),
        );
        if first.len() != 50 || (n, lo, hi) != (ROWS, 0, 0) {
            bad.push(format!(
                "{name}: the unit saw another version: {n} rows, versions {lo}..{hi}"
            ));
        }
        if let Err(e) = ro.commit() {
            bad.push(format!("{name}: commit {:?} {}", e.code, e.message));
        }
        // after the unit the store reads the newest state
        let (v_now, n_now) = state_now(&p);
        let after = ro.query("SELECT COUNT(*) n, MAX(v) hi FROM wp06", &[]).unwrap();
        if after[0]["n"].as_i64() != Some(n_now) || after[0]["hi"].as_i64() != Some(v_now) {
            bad.push(format!(
                "{name}: after the unit the store does not read the newest state"
            ));
        }
    }
    // a directory the reader cannot create `-shm` in: the unit stays on the immutable connection and its commit validates
    #[cfg(unix)]
    for (name, writer) in [
        ("read-only directory, a writer", Some(Writer::Update)),
        ("read-only directory, no writer", None),
    ] {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("ro");
        std::fs::create_dir(&sub).unwrap();
        let p = clean_db(&sub);
        let ro = SqliteStore::open_read_only(&p).unwrap();
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o555)).unwrap();
        let begun = ro.begin();
        let q1 = ro.query("SELECT v FROM wp06 WHERE id <= 50", &[]);
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();
        if let Err(e) = begun.and(q1.map(|_| ())) {
            bad.push(format!("{name}: {:?} {}", e.code, e.message));
            continue;
        }
        if let Some(w) = writer {
            write_by_process(&p, w);
        }
        // one version (the snapshot of the unit's first read), or a commit that says the unit must run again
        let q2 = ro.query("SELECT COUNT(*) n, MIN(v) lo, MAX(v) hi FROM wp06", &[]);
        let one = q2.as_ref().is_ok_and(|r| {
            (r[0]["n"].as_i64(), r[0]["lo"].as_i64(), r[0]["hi"].as_i64()) == (Some(ROWS), Some(0), Some(0))
        });
        match ro.commit() {
            Ok(()) if one => {}
            Err(e) if writer.is_some() && e.code == ErrorCode::WorkspaceLocked && e.retryable => {}
            Ok(()) => bad.push(format!(
                "{name}: the commit of a unit that read two versions succeeded"
            )),
            Err(e) => bad.push(format!("{name}: commit {:?} {}", e.code, e.message)),
        }
    }
    assert!(bad.is_empty(), "D14 read-only units:\n{}", bad.join("\n"));
}
