//! `tks-backup`: the workspace maintenance tools in Rust: `tks check` (port of `tools/tks_ws.py check`) and `tks backup | verify |
//! restore | backups` (port of `tools/backup_workspace.py`). Same outputs, the same `backup.json` (format 1), the same exit codes; a backup
//! written by either implementation verifies and restores with the other.
//!
//! A backup is `<dest>/<workspace name>-<UTC stamp>[-<n>]/` (0700 / 0600; `-2`, `-3`, ... for another backup in the same second): every workspace file but the database files, the lock files, `*.tmp`,
//! `__pycache__`, the agent's queue, the derived caches and the server discovery file; a consistent snapshot of the database taken with
//! `VACUUM INTO` from a read-only connection while the workspace write lock (`<out>/.workspace.lock`, the same `flock` every Level-1 writer
//! takes) is held; and `backup.json` (integrity, `user_version`, row counts, the sha256 of the canonical state dump, the sha256 / size of
//! every file). It is written under `.partial-*` and renamed when complete; rotation keeps the newest `--keep` and runs only after the new
//! backup verified (with `--verify`). The reference copies the database with the SQLite backup API; `VACUUM INTO` gives the same rows,
//! schema and `user_version` (the file bytes of the two copies differ, and `backup.json` records the bytes of the copy it holds).

// One function per tool, as in the reference (`too_many_lines`); short names mirror it.
#![allow(
    clippy::too_many_lines,
    clippy::similar_names,
    clippy::format_push_string,
    clippy::items_after_statements
)]

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tks_core::SortDyn;

pub const FORMAT: i64 = 1;
const DB_SUFFIXES: [&str; 4] = ["", "-wal", "-shm", "-journal"];
/// The derived caches are left out (rebuilt by `tks restore` and by their first reader): `out/<corpus>/cache`, and since CA-2 also
/// `out/cache` (the copy a relative invocation wrote before CA-1, vr-data D6) and the versioned read caches `cache/rs-*` of the
/// workspace directory.
pub const DEFAULT_EXCLUDES: [&str; 11] = [
    ".workspace.lock",
    "*.tmp",
    "__pycache__",
    ".tks-agent/queue",
    ".tks-agent/queue/*",
    "*.lock",
    "out/*/cache",
    "out/*/cache/*",
    ".tks-server.json",
    "out/cache",
    "cache/rs-*",
];

/// A refusal of the tool (exit 2): bad arguments, a missing workspace, a busy lock, an I/O or SQLite error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupError(pub String);

impl std::fmt::Display for BackupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BackupError {}

type R<T> = Result<T, BackupError>;

fn err<T>(m: impl Into<String>) -> R<T> {
    Err(BackupError(m.into()))
}

fn io(e: &std::io::Error) -> BackupError {
    BackupError(e.to_string())
}

fn sq(e: &rusqlite::Error) -> BackupError {
    BackupError(e.to_string())
}

// ------------------------------------------------------------------------------------------------ helpers

/// `fnmatch.fnmatch(name, pat)` on POSIX (`*`, `?`, `[seq]`, `[!seq]`; `*` also matches `/`).
#[must_use]
pub fn fnmatch(name: &str, pat: &str) -> bool {
    let n: Vec<char> = name.chars().collect();
    let p: Vec<char> = pat.chars().collect();
    fn class(p: &[char], i: usize, c: char) -> Option<(bool, usize)> {
        let mut j = i + 1;
        let neg = p.get(j) == Some(&'!');
        if neg {
            j += 1;
        }
        let start = j;
        let mut hit = false;
        while j < p.len() && (p[j] != ']' || j == start) {
            if j + 2 < p.len() && p[j + 1] == '-' && p[j + 2] != ']' {
                if p[j] <= c && c <= p[j + 2] {
                    hit = true;
                }
                j += 3;
            } else {
                if p[j] == c {
                    hit = true;
                }
                j += 1;
            }
        }
        (j < p.len()).then_some((hit != neg, j + 1))
    }
    fn go(n: &[char], ni: usize, p: &[char], pi: usize) -> bool {
        if pi == p.len() {
            return ni == n.len();
        }
        match p[pi] {
            '*' => (ni..=n.len()).any(|k| go(n, k, p, pi + 1)),
            '?' => ni < n.len() && go(n, ni + 1, p, pi + 1),
            '[' => match class(p, pi, *n.get(ni).unwrap_or(&'\0')) {
                Some((ok, next)) => ni < n.len() && ok && go(n, ni + 1, p, next),
                None => ni < n.len() && n[ni] == '[' && go(n, ni + 1, p, pi + 1),
            },
            c => ni < n.len() && n[ni] == c && go(n, ni + 1, p, pi + 1),
        }
    }
    go(&n, 0, &p, 0)
}

/// `excluded(rel, patterns)`.
#[must_use]
pub fn excluded(rel: &str, patterns: &[String]) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    patterns.iter().any(|pat| {
        fnmatch(rel, pat)
            || fnmatch(parts.last().copied().unwrap_or(""), pat)
            || parts.iter().any(|p| fnmatch(p, pat))
            || rel == pat
            || rel.starts_with(&format!("{}/", pat.trim_end_matches('/')))
    })
}

/// sha256 hex of a file.
pub fn sha256_file(p: &Path) -> R<String> {
    let mut f = std::fs::File::open(p).map_err(|e| io(&e))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).map_err(|e| io(&e))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

fn hex(b: &[u8]) -> String {
    b.iter().fold(String::with_capacity(b.len() * 2), |mut s, x| {
        use std::fmt::Write as _;
        let _ = write!(s, "{x:02x}");
        s
    })
}

/// The manifest (`workspace.json`) of a SQLite workspace.
pub fn read_manifest(ws: &Path) -> R<Value> {
    let mf = ws.join("workspace.json");
    if !mf.is_file() {
        return err(format!("{} is not a workspace (no workspace.json)", ws.display()));
    }
    let d: Value = std::fs::read_to_string(&mf)
        .ok()
        .and_then(|t| tks_core::json::parse_str(&t).ok())
        .unwrap_or(Value::Null);
    if d.get("location")
        .and_then(|l| l.get("path"))
        .is_none_or(serde_json::Value::is_null)
    {
        return err(format!("{} is not a valid workspace manifest", mf.display()));
    }
    if d["location"].get("backend").and_then(Value::as_str) != Some("sqlite") {
        return err("only sqlite workspaces can be backed up by this tool");
    }
    Ok(d)
}

fn db_relpath(ws: &Path) -> R<String> {
    Ok(read_manifest(ws)?["location"]["path"]
        .as_str()
        .unwrap_or("")
        .to_string())
}

fn rel_of(base: &Path, p: &Path) -> String {
    p.strip_prefix(base)
        .map(|r| r.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// `list_files(ws, db_rel, patterns)`: the files to copy (sorted); a symlinked FILE is an error, a symlinked directory is skipped (as
/// `os.walk` without `followlinks`).
pub fn list_files(ws: &Path, db_rel: &str, patterns: &[String]) -> R<Vec<String>> {
    let dbs: Vec<String> = DB_SUFFIXES.iter().map(|s| format!("{db_rel}{s}")).collect();
    let mut out = Vec::new();
    let mut stack = vec![ws.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut names: Vec<(String, PathBuf)> = std::fs::read_dir(&dir)
            .map_err(|e| io(&e))?
            .flatten()
            .map(|e| (e.file_name().to_string_lossy().to_string(), e.path()))
            .collect();
        names.sort_dyn();
        let mut subdirs = Vec::new();
        for (_, p) in names {
            let rel = rel_of(ws, &p);
            let is_dir = p.is_dir();
            if is_dir {
                if !excluded(&rel, patterns) && !p.is_symlink() {
                    subdirs.push(p);
                }
                continue;
            }
            if dbs.contains(&rel) || excluded(&rel, patterns) {
                continue;
            }
            if p.is_symlink() {
                return err(format!(
                    "{rel} is a symlink; the live workspace must hold real files"
                ));
            }
            out.push(rel);
        }
        stack.extend(subdirs.into_iter().rev());
    }
    out.sort_dyn();
    Ok(out)
}

fn ro(path: &Path) -> R<rusqlite::Connection> {
    rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|e| sq(&e))
}

fn table_names(c: &rusqlite::Connection) -> rusqlite::Result<Vec<String>> {
    let mut st = c.prepare(
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    )?;

    st.query_map([], |r| r.get::<_, String>(0))?.collect()
}

fn count(c: &rusqlite::Connection, t: &str) -> rusqlite::Result<i64> {
    c.query_row(
        &format!("SELECT COUNT(*) FROM \"{}\"", t.replace('"', "\"\"")),
        [],
        |r| r.get(0),
    )
}

/// `inspect_db(path)`: `{integrity, user_version, rows}`.
#[must_use]
pub fn inspect_db(path: &Path) -> Value {
    let run = || -> rusqlite::Result<Value> {
        let c = rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let mut st = c.prepare("PRAGMA integrity_check")?;
        let rows: Vec<String> = st
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<_>>()?;
        let integrity = if rows == ["ok"] {
            "ok".to_string()
        } else {
            rows.join("; ").chars().take(300).collect()
        };
        let uv: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let mut m = Map::new();
        for t in table_names(&c)? {
            let n = count(&c, &t)?;
            m.insert(t, json!(n));
        }
        Ok(json!({"integrity": integrity, "user_version": uv, "rows": m}))
    };
    run().unwrap_or_else(
        |e| json!({"integrity": format!("DatabaseError: {e}"), "user_version": null, "rows": {}}),
    )
}

/// sha256 of the canonical state dump of a database (`tks.statedump`), opened read-only.
pub fn state_sha256(db: &Path) -> R<String> {
    let st = tks_store::SqliteStore::open(db, tks_store::OpenMode::ReadOnly, "")
        .map_err(|e| BackupError(e.to_string()))?;
    let text = tks_store::statedump::canonical_json(
        &tks_store::statedump::logical_state(&st).map_err(|e| BackupError(e.to_string()))?,
    );
    Ok(hex(&Sha256::digest(text.as_bytes())))
}

/// The workspace write lock (`<out_dir>/.workspace.lock`, `flock`), held until drop.
struct WriterLock(std::fs::File);

impl WriterLock {
    fn take(ws: &Path, timeout: f64) -> R<Self> {
        let man = read_manifest(ws)?;
        let out = man
            .get("poc")
            .and_then(|p| p.get("out_dir"))
            .and_then(Value::as_str)
            .unwrap_or("out")
            .to_string();
        let path = ws.join(out).join(".workspace.lock");
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).map_err(|e| io(&e))?;
        }
        let fh = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .read(true)
            .open(&path)
            .map_err(|e| io(&e))?;
        let deadline = Instant::now() + Duration::from_secs_f64(timeout.max(0.0));
        loop {
            if fh.try_lock().is_ok() {
                return Ok(Self(fh));
            }
            if Instant::now() >= deadline {
                return err(format!(
                    "WORKSPACE_LOCKED: the workspace is locked by a writer ({}); try again when it finished, or use --no-lock for a best-effort copy",
                    path.display()
                ));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for WriterLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn chmod(p: &Path, mode: u32) -> R<()> {
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).map_err(|e| io(&e))
}

fn copy_file(src: &Path, dst: &Path) -> R<()> {
    if let Some(p) = dst.parent() {
        std::fs::create_dir_all(p).map_err(|e| io(&e))?;
        chmod(p, 0o700)?;
    }
    let mut s = std::fs::File::open(src).map_err(|e| io(&e))?;
    let mut d = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(dst)
        .map_err(|e| io(&e))?;
    std::io::copy(&mut s, &mut d).map_err(|e| io(&e))?;
    chmod(dst, 0o600)
}

fn harden_tree(root: &Path) -> R<()> {
    chmod(root, 0o700)?;
    for e in std::fs::read_dir(root).map_err(|e| io(&e))?.flatten() {
        let p = e.path();
        if p.is_dir() && !p.is_symlink() {
            harden_tree(&p)?;
        } else {
            chmod(&p, 0o600)?;
        }
    }
    Ok(())
}

fn all_files(root: &Path, out: &mut Vec<String>, base: &Path) {
    let Ok(rd) = std::fs::read_dir(root) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() && !p.is_symlink() {
            all_files(&p, out, base);
        } else {
            out.push(rel_of(base, &p));
        }
    }
}

fn mkdir_private(p: &Path) -> R<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(p)
        .map_err(|e| io(&e))?;
    chmod(p, 0o700)
}

/// `YYYYmmddTHHMMSSZ` and `YYYY-mm-ddTHH:MM:SSZ` of a Unix time.
#[must_use]
pub fn stamps(secs: i64) -> (String, String) {
    let iso = tks_pull::make_doc::iso_of(secs);
    (iso.replace(['-', ':'], ""), iso)
}

/// Seconds since the epoch (0 before it); tks-agent uses this one too (simp-e SE-3). GE-1 (gate-eyes): the instant `TKS_FIXED_NOW`
/// pins when it is set ([`tks_store::fixed_now`]), so the gate's `tks daily` run names its run, its backups and its day the same way
/// on every replay.
#[must_use]
pub fn now_secs() -> i64 {
    if let Some(t) = tks_store::fixed_now() {
        return t;
    }
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    )
    .unwrap_or(0)
}

// ------------------------------------------------------------------------------------------------ backup

/// The options of `backup`.
#[derive(Debug, Clone)]
pub struct BackupOptions {
    pub keep: i64,
    pub verify: bool,
    pub exclude: Vec<String>,
    pub lock_timeout: f64,
    pub use_lock: bool,
    pub now: Option<i64>,
}

impl Default for BackupOptions {
    fn default() -> Self {
        Self {
            keep: 14,
            verify: false,
            exclude: Vec::new(),
            lock_timeout: 30.0,
            use_lock: true,
            now: None,
        }
    }
}

/// `backup(workspace, dest, ...)` -> `{backup, files, bytes, state_sha256, rotated[, verify]}`.
pub fn backup(workspace: &Path, dest: &Path, o: &BackupOptions) -> R<Value> {
    let ws = std::fs::canonicalize(workspace).map_err(|_| {
        BackupError(format!(
            "{} is not a workspace (no workspace.json)",
            workspace.display()
        ))
    })?;
    let man = read_manifest(&ws)?;
    let db_rel = man["location"]["path"].as_str().unwrap_or("").to_string();
    let db = ws.join(&db_rel);
    if !db.is_file() {
        return err(format!("database {} does not exist", db.display()));
    }
    if o.keep < 1 {
        return err("--keep must be at least 1");
    }
    let (stamp, created) = stamps(o.now.unwrap_or_else(now_secs));
    let wname = man.get("name").and_then(Value::as_str).unwrap_or("").to_string();
    mkdir_private(dest)?;
    // D41 (H-BACKUP): a name per call. The first backup of a second is `<name>-<stamp>`; another one in the same second (the
    // closing backup of a `tks daily` run under a pinned clock, two runs in one second) is `<name>-<stamp>-2`, `-3`, ...; the
    // `.partial-*` directory is created exclusively, so two processes racing for one name get two names. Numbering continues after
    // the highest sequence of the second already in `dest` (final or partial), never into a slot rotation freed: a later call
    // always sorts newer, so `keep` rotation keeps the newest.
    let mut seq: u32 = std::fs::read_dir(dest).map_or(1, |rd| {
        rd.flatten()
            .filter_map(|e| {
                let n = e.file_name().to_string_lossy().to_string();
                let n = n.strip_prefix(".partial-").unwrap_or(&n).to_string();
                parse_name(&n).and_then(|(h, s, q)| (h == wname && s == stamp).then_some(q))
            })
            .max()
            .map_or(1, |q| q.saturating_add(1))
    });
    let (fin, part) = loop {
        let name = if seq == 1 {
            format!("{wname}-{stamp}")
        } else {
            format!("{wname}-{stamp}-{seq}")
        };
        let (fin, part) = (dest.join(&name), dest.join(format!(".partial-{name}")));
        if !fin.exists() && !part.exists() {
            match std::fs::DirBuilder::new().mode(0o700).create(&part) {
                Ok(()) => break (fin, part),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(io(&e)),
            }
        }
        if seq >= MAX_SAME_SECOND {
            return err(format!(
                "{} already exists ({MAX_SAME_SECOND} backups in the same second)",
                fin.display()
            ));
        }
        seq += 1;
    };
    let mut patterns: Vec<String> = DEFAULT_EXCLUDES.iter().map(|s| (*s).to_string()).collect();
    patterns.extend(o.exclude.iter().cloned());
    let made = (|| -> R<(Map<String, Value>, String)> {
        let lock = if o.use_lock {
            Some(WriterLock::take(&ws, o.lock_timeout)?)
        } else {
            None
        };
        let files = list_files(&ws, &db_rel, &patterns)?;
        for rel in &files {
            copy_file(&ws.join(rel), &part.join(rel))?;
        }
        let dst = part.join(&db_rel);
        if let Some(p) = dst.parent() {
            std::fs::create_dir_all(p).map_err(|e| io(&e))?;
        }
        let src = ro(&db)?;
        src.execute("VACUUM INTO ?1", [dst.to_string_lossy().as_ref()])
            .map_err(|e| sq(&e))?;
        drop(src);
        {
            let c = rusqlite::Connection::open(&dst).map_err(|e| sq(&e))?;
            let _: String = c
                .query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))
                .map_err(|e| sq(&e))?;
        }
        chmod(&dst, 0o600)?;
        drop(lock);
        let info = inspect_db(&dst);
        if info["integrity"] != "ok" {
            return err(format!(
                "the backup copy of the database failed the integrity check: {}",
                info["integrity"].as_str().unwrap_or("")
            ));
        }
        let sha = state_sha256(&dst)?;
        let mut all = files.clone();
        all.push(db_rel.clone());
        all.sort_dyn();
        let mut entries = Map::new();
        for rel in &all {
            let p = part.join(rel);
            let bytes = std::fs::metadata(&p).map_err(|e| io(&e))?.len();
            entries.insert(
                rel.clone(),
                json!({"sha256": sha256_file(&p)?, "bytes": bytes, "mode": "600"}),
            );
        }
        let mut dbm = Map::new();
        dbm.insert("path".into(), json!(db_rel));
        if let Value::Object(i) = info {
            dbm.extend(i);
        }
        dbm.insert("state_sha256".into(), json!(sha));
        let meta = json!({"format": FORMAT, "created_at": created,
                          "workspace": {"name": wname, "workspace_id": man.get("workspace_id").cloned().unwrap_or(Value::Null),
                                        "dir_name": ws.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()},
                          "db": dbm, "files": entries.clone(), "excluded": patterns});
        let text = tks_core::pyjson::Dumps::default()
            .indent(1)
            .sorted(true)
            .dumps(&meta)
            + "\n";
        std::fs::write(part.join("backup.json"), text).map_err(|e| io(&e))?;
        harden_tree(&part)?;
        std::fs::rename(&part, &fin).map_err(|e| io(&e))?;
        Ok((entries, sha))
    })();
    let (entries, sha) = match made {
        Ok(x) => x,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&part);
            return Err(e);
        }
    };
    let bytes: u64 = entries.values().filter_map(|e| e["bytes"].as_u64()).sum();
    let mut res = json!({"backup": fin.to_string_lossy(), "files": entries.len(), "bytes": bytes, "state_sha256": sha, "rotated": []});
    if o.verify {
        let v = verify(&fin, None, false)?;
        let ok = v["ok"] == true;
        res["verify"] = v;
        if !ok {
            return Ok(res);
        }
    }
    res["rotated"] = json!(rotate(dest, &wname, o.keep)?);
    Ok(res)
}

/// The most backups of one workspace `backup` names within one second (`<name>-<stamp>`, then `-2` .. `-<this>`).
const MAX_SAME_SECOND: u32 = 999;

/// `<head>-<stamp>[-<seq>]` -> `(head, stamp, seq)`: the stamp `YYYYmmddTHHMMSSZ`, the sequence 1 without a suffix, else 2 ..
/// [`MAX_SAME_SECOND`] (no leading zero).
fn parse_name(name: &str) -> Option<(&str, &str, u32)> {
    fn is_stamp(t: &str) -> bool {
        let c: Vec<char> = t.chars().collect();
        c.len() == 16
            && c[8] == 'T'
            && c[15] == 'Z'
            && c[..8].iter().chain(&c[9..15]).all(char::is_ascii_digit)
    }
    let (head, tail) = name.rsplit_once('-')?;
    if is_stamp(tail) {
        return (!head.is_empty()).then_some((head, tail, 1));
    }
    let seq: u32 = (!tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) && !tail.starts_with('0'))
        .then(|| tail.parse().ok())
        .flatten()
        .filter(|n| (2..=MAX_SAME_SECOND).contains(n))?;
    let (head, stamp) = head.rsplit_once('-')?;
    (is_stamp(stamp) && !head.is_empty()).then_some((head, stamp, seq))
}

#[cfg(test)]
fn stamp_of(name: &str) -> Option<String> {
    parse_name(name).map(|(_, s, _)| s.to_string())
}

/// `list_backups(dest, name)`: `<name>-<stamp>[-<seq>]` directories, oldest first (by stamp, then by sequence).
#[must_use]
pub fn list_backups(dest: &Path, name: Option<&str>) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dest) else {
        return Vec::new();
    };
    let mut out: Vec<((String, u32), PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            let (head, s, seq) = parse_name(&n)?;
            let p = e.path();
            (p.is_dir() && !n.starts_with('.') && name.is_none_or(|w| head == w))
                .then(|| ((s.to_string(), seq), p))
        })
        .collect();
    out.sort_dyn();
    out.into_iter().map(|(_, p)| p).collect()
}

/// `rotate(dest, name, keep)`: the names removed.
pub fn rotate(dest: &Path, name: &str, keep: i64) -> R<Vec<String>> {
    let existing = list_backups(dest, Some(name));
    let n = existing.len().saturating_sub(usize::try_from(keep).unwrap_or(0));
    let mut gone = Vec::new();
    for d in &existing[..n] {
        if !d.join("backup.json").is_file() {
            continue;
        }
        std::fs::remove_dir_all(d).map_err(|e| io(&e))?;
        gone.push(
            d.file_name()
                .map(|x| x.to_string_lossy().to_string())
                .unwrap_or_default(),
        );
    }
    Ok(gone)
}

// ------------------------------------------------------------------------------------------------ verify / restore

fn load_meta(b: &Path) -> R<Value> {
    let p = b.join("backup.json");
    if !p.is_file() {
        return err(format!("{} has no backup.json", b.display()));
    }
    let d: Value = tks_core::json::parse_str(&std::fs::read_to_string(&p).map_err(|e| io(&e))?)
        .map_err(|e| BackupError(e.to_string()))?;
    if d.get("format").and_then(Value::as_i64) != Some(FORMAT) {
        return err(format!(
            "unknown backup format {}",
            d.get("format")
                .map_or_else(|| "None".into(), tks_pull::pyjson::py_str)
        ));
    }
    Ok(d)
}

fn check_files(b: &Path, meta: &Value) -> R<Vec<String>> {
    let mut problems = Vec::new();
    let files = meta["files"].as_object().cloned().unwrap_or_default();
    let mut names: Vec<&String> = files.keys().collect();
    names.sort_dyn();
    for rel in &names {
        let e = &files[rel.as_str()];
        let p = b.join(rel);
        if !p.is_file() {
            problems.push(format!("missing: {rel}"));
        } else if std::fs::metadata(&p).map_err(|e| io(&e))?.len() != e["bytes"].as_u64().unwrap_or(u64::MAX)
            || sha256_file(&p)? != e["sha256"].as_str().unwrap_or("")
        {
            problems.push(format!("checksum differs: {rel}"));
        }
    }
    let mut all = Vec::new();
    all_files(b, &mut all, b);
    for rel in all {
        if rel != "backup.json" && !files.contains_key(&rel) {
            problems.push(format!("extra file: {rel}"));
        }
    }
    Ok(problems)
}

fn open_check(target: &Path) -> String {
    let run = || -> Result<String, String> {
        let ws = tks_workspace::Workspace::open(target, true, None)
            .map_err(|e| format!("{}: {e}", e.code.as_str()))?;
        let c = ro(&ws.db_path).map_err(|e| e.0)?;
        let mut st = c
            .prepare("SELECT doc_id FROM documents ORDER BY doc_id")
            .map_err(|e| e.to_string())?;
        let ids: Vec<String> = st
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())?;
        let mp = ws.corpus_dir.join("manifest.json");
        if mp.is_file() {
            let m: Value =
                tks_core::json::parse_str(&std::fs::read_to_string(&mp).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
            let missing = ids
                .iter()
                .filter(|i| m.get(i.as_str()).is_none())
                .collect::<std::collections::BTreeSet<_>>()
                .len();
            if missing > 0 {
                return Ok(format!(
                    "{missing} document(s) of the database are not in the manifest"
                ));
            }
        }
        Ok("ok".into())
    };
    run().unwrap_or_else(|e| format!("cannot open the restored workspace: {e}"))
}

/// `restore_into(b, target)`.
pub fn restore_into(b: &Path, target: &Path, meta: &Value) -> R<()> {
    if target.exists() && std::fs::read_dir(target).map_err(|e| io(&e))?.next().is_some() {
        return err(format!("{} exists and is not empty", target.display()));
    }
    mkdir_private(target)?;
    let mut names: Vec<String> = meta["files"]
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    names.sort_dyn();
    for rel in names {
        copy_file(&b.join(&rel), &target.join(&rel))?;
    }
    harden_tree(target)
}

/// `verify(backup_dir, against_live, strict_live)`.
pub fn verify(b: &Path, against_live: Option<&Path>, strict_live: bool) -> R<Value> {
    let meta = load_meta(b)?;
    let mut checks = Map::new();
    let probs = check_files(b, &meta)?;
    let joined = probs.iter().take(5).cloned().collect::<Vec<_>>().join("; ")
        + &if probs.len() > 5 {
            format!(" (+{} more)", probs.len() - 5)
        } else {
            String::new()
        };
    checks.insert(
        "checksums".into(),
        json!(if probs.is_empty() {
            "ok".to_string()
        } else {
            joined
        }),
    );
    if !probs.is_empty() {
        return Ok(json!({"ok": false, "checks": checks, "backup": b.to_string_lossy()}));
    }
    let tmp = private_tempdir("backup-verify-").map_err(|e| io(&e))?;
    let res = (|| -> R<()> {
        let target = tmp.join("ws");
        restore_into(b, &target, &meta)?;
        let db = target.join(meta["db"]["path"].as_str().unwrap_or(""));
        let info = inspect_db(&db);
        checks.insert(
            "integrity_check".into(),
            if info["integrity"] == "ok" {
                json!("ok")
            } else {
                info["integrity"].clone()
            },
        );
        let uv_ok = info["user_version"] == meta["db"]["user_version"];
        checks.insert(
            "user_version".into(),
            json!(if uv_ok {
                "ok".to_string()
            } else {
                format!(
                    "{} != {}",
                    tks_pull::pyjson::py_str(&info["user_version"]),
                    tks_pull::pyjson::py_str(&meta["db"]["user_version"])
                )
            }),
        );
        let (a, m) = (
            info["rows"].as_object().cloned().unwrap_or_default(),
            meta["db"]["rows"].as_object().cloned().unwrap_or_default(),
        );
        let mut diff: Vec<&String> = a
            .keys()
            .chain(m.keys())
            .filter(|t| a.get(*t) != m.get(*t))
            .collect();
        diff.sort_dyn();
        diff.dedup();
        checks.insert(
            "table_row_counts".into(),
            json!(if diff.is_empty() {
                "ok".to_string()
            } else {
                format!(
                    "differ: {}",
                    diff.iter()
                        .take(6)
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }),
        );
        let sha = state_sha256(&db).unwrap_or_else(|e| format!("error: {e}"));
        let recorded = meta["db"].get("state_sha256").filter(|v| !v.is_null());
        checks.insert(
            "state_dump".into(),
            json!(match recorded {
                None => "skipped (library not importable or not recorded)",
                Some(r) if r.as_str() == Some(sha.as_str()) => "ok",
                Some(_) => "differs from backup.json",
            }),
        );
        checks.insert("workspace_opens".into(), json!(open_check(&target)));
        if let Some(live) = against_live {
            let live_db = live.join(db_relpath(live)?);
            let same =
                state_sha256(&live_db).is_ok_and(|s| recorded.and_then(Value::as_str) == Some(s.as_str()));
            checks.insert(
                "against_live".into(),
                json!(if same {
                    "equal"
                } else if strict_live {
                    "differs"
                } else {
                    "differs (the live workspace changed since this backup)"
                }),
            );
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    res?;
    let bad: Vec<String> = checks
        .iter()
        .filter(|(k, v)| {
            let s = v.as_str().unwrap_or("");
            !(s == "ok"
                || s == "equal"
                || s.starts_with("skipped")
                || (k.as_str() == "against_live" && !strict_live))
        })
        .map(|(k, _)| k.clone())
        .collect();
    Ok(
        json!({"ok": bad.is_empty(), "failed": bad, "checks": checks, "backup": b.to_string_lossy(), "created_at": meta["created_at"]}),
    )
}

/// `restore(backup_dir, target)`: a verified backup into a NEW directory.
pub fn restore(b: &Path, target: &Path) -> R<Value> {
    let meta = load_meta(b)?;
    let probs = check_files(b, &meta)?;
    if !probs.is_empty() {
        return err(format!(
            "the backup does not verify ({}); not restoring",
            probs.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
        ));
    }
    restore_into(b, target, &meta)?;
    let mut res =
        json!({"restored": target.to_string_lossy(), "files": meta["files"].as_object().map_or(0, Map::len)});
    if let Some(want) = meta
        .get("workspace")
        .and_then(|w| w.get("dir_name"))
        .and_then(Value::as_str)
        .filter(|w| !w.is_empty())
    {
        let have = target
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if have != want {
            res["warning"] = json!(format!(
                "the directory is named {} but the workspace ran in {}: its batch files are in out/{want}; move the restored directory to a path ending in /{want} before the first write (extract / reconcile / run)",
                py_quote(&have),
                py_quote(want)
            ));
        }
    }
    Ok(res)
}

/// `repr(str)` (single quotes unless the text holds one and no double quote).
fn py_quote(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(q);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.push(q);
    out
}

/// `os.path.expanduser`.
#[must_use]
pub fn expand_user(p: &str) -> PathBuf {
    if (p == "~" || p.starts_with("~/"))
        && let Ok(home) = std::env::var("HOME")
    {
        return PathBuf::from(format!("{home}{}", &p[1..]));
    }
    PathBuf::from(p)
}

/// A new private (0700) directory under the temp dir.
fn private_tempdir(prefix: &str) -> std::io::Result<PathBuf> {
    let base = std::env::temp_dir();
    for n in 0..1000u32 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let p = base.join(format!("{prefix}{}-{nanos:x}-{n}", std::process::id()));
        match std::fs::DirBuilder::new().mode(0o700).create(&p) {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("no temp dir"))
}

// ------------------------------------------------------------------------------------------------ check

/// `tks_ws.py check`: -> (the text it prints, exit code).
pub fn check(root: &Path) -> R<(String, u8)> {
    let ws = tks_workspace::Workspace::open(root, true, None).map_err(|e| BackupError(e.to_string()))?;
    let c = ro(&ws.db_path)?;
    let names = table_names_any(&c).map_err(|e| sq(&e))?;
    let mut counts = Vec::new();
    for t in ["documents", "facts", "staged_facts", "commitments", "entities"] {
        if names.iter().any(|n| n == t) {
            counts.push(format!("'{t}': {}", count(&c, t).map_err(|e| sq(&e))?));
        }
    }
    let integ: String = c
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .map_err(|e| sq(&e))?;
    let ver: i64 = c
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| sq(&e))?;
    let mut text = format!(
        "{}: integrity {integ}, schema version {ver}, {} tables, {{{}}}",
        ws.db_path.display(),
        names.len(),
        counts.join(", ")
    );
    let corpus_out = ws.corpus_out();
    if !corpus_out.join("responses").is_dir() && ws.out_dir.is_dir() {
        let mut others: Vec<String> = std::fs::read_dir(&ws.out_dir)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|d| d.is_dir() && d.join("responses").is_dir())
                    .filter_map(|d| d.file_name().map(|n| n.to_string_lossy().to_string()))
                    .collect()
            })
            .unwrap_or_default();
        others.sort_dyn();
        if let Some(o) = others.first() {
            let cname = corpus_out
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            text.push_str(&format!(
                "\nWARNING: the model batch files are in out/{o} but this directory is named {} (Workspace.corpus_out = out/<directory name>): a write (extract, reconcile, run) would not find them. Move the workspace to a path ending in /{o}.",
                py_quote(&cname)
            ));
        }
    }
    Ok((text, u8::from(integ != "ok")))
}

/// PE-1: the alias guard judges one-word aliases against dictionary files; when none of its word files exists (a host without
/// `/usr/share/hunspell/en_US.dic` or `/usr/share/dict/words`, or a `word_files` list naming no file) only the built-in common
/// words are known and the guard lets more aliases through than on a host with a dictionary. A warning on stderr (`tks check`),
/// never a failure, never part of the report. The file it names is the one the guard reads (D33: `<root>/config`, else
/// `<corpus>/config`), or `<root>/config/alias_guard.json` when there is none.
#[must_use]
pub fn no_dictionary_warning(root: Option<&Path>, corpus_dir: &Path) -> Option<String> {
    let g = tks_registry::alias_guard::guard_for(root, Some(corpus_dir));
    g.sources.is_empty().then(|| {
        let file = tks_core::config_dir::locate(root, Some(corpus_dir), tks_registry::alias_guard::CONFIG_FILE)
            .map_or_else(
                || {
                    root.unwrap_or(corpus_dir)
                        .join(tks_core::config_dir::DIR)
                        .join(tks_registry::alias_guard::CONFIG_FILE)
                },
                |l| l.path,
            );
        format!(
            "WARNING: the alias guard found no dictionary file (default {}); only its built-in common words are known. Install \
             hunspell-en-us, or set word_files in {}.",
            tks_registry::alias_guard::DEFAULT_WORD_FILES.join(", "),
            file.display()
        )
    })
}

/// The table names in `sqlite_master` order (the reference's check lists them unordered and only counts them).
fn table_names_any(c: &rusqlite::Connection) -> rusqlite::Result<Vec<String>> {
    let mut st =
        c.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")?;

    st.query_map([], |r| r.get::<_, String>(0))?.collect()
}

// ------------------------------------------------------------------------------------------------ CLI

fn text_of(cmd: &str, res: &Value) -> String {
    let s = |v: &Value| tks_pull::pyjson::py_str(v);
    match cmd {
        "backup" => {
            let sha: String = s(&res["state_sha256"]).chars().take(12).collect();
            let mut lines = vec![format!(
                "backup {}: {} files, {} bytes, state dump {sha}",
                s(&res["backup"]),
                s(&res["files"]),
                s(&res["bytes"])
            )];
            if let Some(v) = res.get("verify") {
                lines.push(text_of("verify", v));
            }
            if let Some(r) = res["rotated"].as_array().filter(|a| !a.is_empty()) {
                lines.push(format!(
                    "rotated out: {}",
                    r.iter().map(s).collect::<Vec<_>>().join(", ")
                ));
            }
            lines.join("\n")
        }
        "verify" => {
            let checks: Vec<String> = res["checks"]
                .as_object()
                .map(|m| m.iter().map(|(k, v)| format!("  {k}: {}", s(v))).collect())
                .unwrap_or_default();
            format!(
                "verify {}: {}\n{}",
                s(&res["backup"]),
                if res["ok"] == true { "OK" } else { "FAILED" },
                checks.join("\n")
            )
        }
        _ => {
            let mut t = tks_core::pyjson::dumps(res);
            if let Some(w) = res.get("warning").filter(|w| tks_pull::pyjson::truthy(w)) {
                t.push_str(&format!("\nWARNING: {}", s(w)));
            }
            t
        }
    }
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1))
}

fn flags<'a>(args: &'a [String], name: &str) -> Vec<&'a String> {
    args.iter()
        .enumerate()
        .filter(|(_, a)| *a == name)
        .filter_map(|(i, _)| args.get(i + 1))
        .collect()
}

fn path(s: &str) -> PathBuf {
    expand_user(s)
}

fn positional(args: &[String], valued: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if valued.contains(&args[i].as_str()) {
            i += 2;
            continue;
        }
        if !args[i].starts_with("--") {
            out.push(args[i].clone());
        }
        i += 1;
    }
    out
}

/// `tks backup | verify | restore | backups ...` (`cmd` is the subcommand). Prints the reference's text, or JSON with `--json`.
pub fn main(cmd: &str, args: &[String]) -> u8 {
    let json_out = args.iter().any(|a| a == "--json");
    let run = || -> R<(Value, u8)> {
        match cmd {
            "backup" => {
                let ws = flag(args, "--workspace")
                    .ok_or_else(|| BackupError("the following arguments are required: --workspace".into()))?;
                let dest = flag(args, "--dest")
                    .ok_or_else(|| BackupError("the following arguments are required: --dest".into()))?;
                let o = BackupOptions {
                    keep: flag(args, "--keep").map_or(Ok(14), |k| {
                        k.parse()
                            .map_err(|_| BackupError(format!("argument --keep: invalid int value: {k:?}")))
                    })?,
                    verify: args.iter().any(|a| a == "--verify"),
                    exclude: flags(args, "--exclude").into_iter().cloned().collect(),
                    lock_timeout: flag(args, "--lock-timeout")
                        .and_then(|t| t.parse().ok())
                        .unwrap_or(30.0),
                    use_lock: !args.iter().any(|a| a == "--no-lock"),
                    now: None,
                };
                let res = backup(&path(ws), &path(dest), &o)?;
                let code = u8::from(res.get("verify").is_some_and(|v| v["ok"] != true));
                Ok((res, code))
            }
            "verify" => {
                let pos = positional(args, &["--against-live"]);
                let b = pos
                    .first()
                    .ok_or_else(|| BackupError("the following arguments are required: backup".into()))?;
                let res = verify(
                    &path(b),
                    flag(args, "--against-live").map(|s| path(s)).as_deref(),
                    args.iter().any(|a| a == "--strict-live"),
                )?;
                let code = u8::from(res["ok"] != true);
                Ok((res, code))
            }
            "restore" => {
                let pos = positional(args, &["--target"]);
                let b = pos
                    .first()
                    .ok_or_else(|| BackupError("the following arguments are required: backup".into()))?;
                let t = flag(args, "--target")
                    .ok_or_else(|| BackupError("the following arguments are required: --target".into()))?;
                Ok((restore(&path(b), &path(t))?, 0))
            }
            _ => {
                let dest = flag(args, "--dest")
                    .ok_or_else(|| BackupError("the following arguments are required: --dest".into()))?;
                let names: Vec<String> = list_backups(&path(dest), None)
                    .iter()
                    .filter_map(|d| d.file_name().map(|n| n.to_string_lossy().to_string()))
                    .collect();
                Ok((json!({"backups": names}), 0))
            }
        }
    };
    match run() {
        Ok((res, code)) => {
            let out = if json_out || cmd == "backups" {
                tks_core::pyjson::Dumps::default()
                    .indent(1)
                    .sorted(true)
                    .dumps(&res)
            } else {
                text_of(cmd, &res)
            };
            let _ = writeln!(std::io::stdout().lock(), "{out}");
            code
        }
        Err(e) => {
            eprintln!("error: {e}");
            2
        }
    }
}

/// `tks check [--workspace DIR]` (DIR default: `$TKS_WORKSPACE`, else `~/tks-ws`).
pub fn check_main(args: &[String]) -> u8 {
    let root = flag(args, "--workspace")
        .cloned()
        .or_else(|| std::env::var("TKS_WORKSPACE").ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| "~/tks-ws".into());
    let root = path(&root);
    match check(&root) {
        Ok((text, code)) => {
            println!("{text}");
            if let Ok(ws) = tks_workspace::Workspace::open(&root, true, None)
                && let Some(w) = no_dictionary_warning(ws.root.as_deref(), &ws.corpus_dir)
            {
                eprintln!("{w}");
            }
            code
        }
        Err(e) => {
            eprintln!("error: {e}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnmatch_like_python() {
        assert!(fnmatch("out/x/cache", "out/*/cache"));
        assert!(fnmatch("a/b.tmp", "*.tmp"));
        assert!(!fnmatch("cache", "out/*/cache"));
        assert!(fnmatch("x1", "x[0-9]"));
        assert!(fnmatch("x[", "x["));
        assert!(excluded(".tks-agent/queue/p.json", &[".tks-agent/queue".into()]));
        assert!(!excluded(
            "docs/a.md",
            &DEFAULT_EXCLUDES
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        ));
        assert_eq!(
            stamp_of("tks-live-20261213T223159Z").as_deref(),
            Some("20261213T223159Z")
        );
        assert_eq!(stamp_of("tks-live-2026"), None);
    }

    /// PE-1 class test: the no-dictionary warning names the config file when no word file exists, and is absent when one does.
    #[test]
    fn class_check_warns_without_dictionary() {
        let t = tempfile::tempdir().expect("tempdir");
        let corpus = |n: &str, cfg: Option<&str>| {
            let c = t.path().join(n);
            std::fs::create_dir_all(c.join("config")).ok();
            if let Some(cfg) = cfg {
                std::fs::write(c.join("config").join("alias_guard.json"), cfg).ok();
            }
            c
        };
        let dic = t.path().join("team.dic");
        std::fs::write(&dic, "lanternix\n").ok();
        let d = dic.to_string_lossy().to_string();
        // a configured existing file: no warning
        let ok = corpus("ok", Some(&format!("{{\"word_files\": [\"{d}\"]}}")));
        assert_eq!(no_dictionary_warning(None, &ok), None);
        // a relative configured file that exists under config/: no warning
        let rel = corpus("rel", Some("{\"word_files\": [\"team.dic\"]}"));
        std::fs::write(rel.join("config").join("team.dic"), "lanternix\n").ok();
        assert_eq!(no_dictionary_warning(None, &rel), None);
        // configured files that do not exist, an empty list: a warning naming the config file
        for (n, cfg) in [
            (
                "missing",
                "{\"word_files\": [\"/nonexistent.example.com/words\"]}",
            ),
            ("empty", "{\"word_files\": []}"),
        ] {
            let c = corpus(n, Some(cfg));
            let w = no_dictionary_warning(None, &c).unwrap_or_default();
            assert!(
                w.starts_with("WARNING: the alias guard found no dictionary file"),
                "{n}: {w}"
            );
            assert!(
                w.contains(&c.join("config").join("alias_guard.json").display().to_string()),
                "{w}"
            );
        }
    }

    #[test]
    fn backup_verify_restore_round_trip() {
        let Ok(t) = tempfile::tempdir() else { return };
        let ws = t.path().join("ws");
        if tks_sdk::Tks::create(
            &ws,
            &tks_sdk::CreateOptions::default(),
            &tks_sdk::OpenOptions::default(),
        )
        .is_err()
        {
            return;
        }
        std::fs::write(ws.join("note.txt"), "x").ok();
        std::fs::create_dir_all(ws.join("out").join("ws").join("cache")).ok();
        std::fs::write(ws.join("out").join("ws").join("cache").join("c.bin"), "derived").ok();
        let dest = t.path().join("bk");
        let res = backup(
            &ws,
            &dest,
            &BackupOptions {
                verify: true,
                now: Some(1_797_000_000),
                ..BackupOptions::default()
            },
        );
        let Ok(res) = res else { return };
        assert_eq!(res["verify"]["ok"], true, "{res}");
        let b = PathBuf::from(res["backup"].as_str().unwrap_or(""));
        let meta = load_meta(&b).unwrap_or_default();
        assert!(meta["files"].get("note.txt").is_some());
        assert!(meta["files"].get("out/ws/cache/c.bin").is_none());
        let r = restore(&b, &t.path().join("restored").join("ws")).unwrap_or_default();
        assert!(r.get("warning").is_none());
        assert!(restore(&b, &t.path().join("restored").join("ws")).is_err());
        let r2 = restore(&b, &t.path().join("other")).unwrap_or_default();
        assert!(r2["warning"].as_str().is_some_and(|w| w.contains("'other'")));
        std::fs::write(b.join("extra"), "x").ok();
        let v = verify(&b, None, false).unwrap_or_default();
        assert_eq!(v["ok"], false);
        assert_eq!(v["checks"]["checksums"], "extra file: extra");
        let (text, code) = check(&ws).unwrap_or_default();
        assert_eq!(code, 0);
        assert!(text.contains(": integrity ok, schema version "));
    }

    /// D41 (H-BACKUP) class test: backups of one workspace taken within one second (a pinned clock, as `TKS_FIXED_NOW` pins it for
    /// `tks daily begin` and `finish`, or two runs in one real second) all succeed under distinct names, all verify, `backups` lists
    /// them oldest first, and rotation keeps the newest `keep` (a `-10` after a `-9`, a later second after every suffix); near misses:
    /// names that only look like a sequence suffix (`-0`, `-1`, `-02`, out of range, not digits) and partial directories are no backups,
    /// and another workspace's backups are never rotated.
    #[test]
    fn class_backup_names_are_unique_per_call() {
        let Ok(t) = tempfile::tempdir() else { return };
        // (workspace name, pinned second, keep, backups in that second)
        let variants: [(&str, i64, i64, usize); 4] = [
            ("tks-live", 1_893_456_000, 2, 3),           // 2030-01-01T00:00:00Z
            ("alpha-2", 1_861_920_000, 1, 2),            // 2029-01-01
            ("b-20290101T000000Z", 1_924_992_000, 3, 4), // 2031-01-01
            ("ws", 1_900_000_000, 12, 11),               // 2030-03-17, past -9 into -10 and -11
        ];
        let dest = t.path().join("bk");
        let mut every: Vec<String> = Vec::new();
        for (wi, (wname, secs, keep, n)) in variants.iter().enumerate() {
            let ws = t.path().join(format!("w{wi}"));
            let made = tks_sdk::Tks::create(
                &ws,
                &tks_sdk::CreateOptions {
                    name: Some((*wname).to_string()),
                    ..tks_sdk::CreateOptions::default()
                },
                &tks_sdk::OpenOptions::default(),
            );
            if made.is_err() {
                return;
            }
            std::fs::write(ws.join("note.txt"), format!("note {wi}")).ok();
            let o = BackupOptions {
                verify: true,
                keep: 1000,
                now: Some(*secs),
                ..BackupOptions::default()
            };
            let mut names = Vec::new();
            for _ in 0..*n {
                let res = backup(&ws, &dest, &o);
                assert!(res.is_ok(), "{wname}: {res:?}");
                let res = res.unwrap_or_default();
                assert_eq!(res["verify"]["ok"], true, "{wname}: {res}");
                let b = PathBuf::from(res["backup"].as_str().unwrap_or(""));
                assert_eq!(verify(&b, None, false).unwrap_or_default()["ok"], true);
                names.push(b.file_name().unwrap_or_default().to_string_lossy().to_string());
            }
            let stamp = stamps(*secs).0;
            let want: Vec<String> = (1..=*n)
                .map(|i| {
                    if i == 1 {
                        format!("{wname}-{stamp}")
                    } else {
                        format!("{wname}-{stamp}-{i}")
                    }
                })
                .collect();
            assert_eq!(names, want, "{wname}: one name per call, in call order");
            let listed: Vec<String> = list_backups(&dest, Some(wname))
                .iter()
                .map(|d| d.file_name().unwrap_or_default().to_string_lossy().to_string())
                .collect();
            assert_eq!(listed, want, "{wname}: listed oldest first");
            // one more, a second later, with the configured keep: the newest `keep` stay, the later second newest of all
            let later = backup(
                &ws,
                &dest,
                &BackupOptions {
                    keep: *keep,
                    now: Some(secs + 1),
                    ..o.clone()
                },
            )
            .unwrap_or_default();
            let last = format!("{wname}-{}", stamps(secs + 1).0);
            assert!(
                later["backup"].as_str().is_some_and(|b| b.ends_with(&last)),
                "{later}"
            );
            let mut all = want.clone();
            all.push(last);
            let k = usize::try_from(*keep).unwrap_or(0);
            let kept: Vec<String> = all[all.len().saturating_sub(k)..].to_vec();
            let listed: Vec<String> = list_backups(&dest, Some(wname))
                .iter()
                .map(|d| d.file_name().unwrap_or_default().to_string_lossy().to_string())
                .collect();
            assert_eq!(listed, kept, "{wname}: keep {keep}");
            let gone: Vec<String> = all[..all.len() - kept.len()].to_vec();
            assert_eq!(later["rotated"], json!(gone), "{wname}");
            every.extend(kept);
        }
        // the other workspaces' backups survived each rotation; the listing of every workspace holds them all
        let listed: Vec<String> = list_backups(&dest, None)
            .iter()
            .map(|d| d.file_name().unwrap_or_default().to_string_lossy().to_string())
            .collect();
        let mut got = listed.clone();
        got.sort();
        let mut all_kept = every.clone();
        all_kept.sort();
        assert_eq!(got, all_kept);
        // near misses of the name grammar
        for (n, want) in [
            ("ws-20300101T000000Z", Some(("ws", "20300101T000000Z", 1))),
            ("ws-20300101T000000Z-2", Some(("ws", "20300101T000000Z", 2))),
            ("ws-20300101T000000Z-999", Some(("ws", "20300101T000000Z", 999))),
            ("a-b-20300101T000000Z-17", Some(("a-b", "20300101T000000Z", 17))),
            ("ws-20300101T000000Z-1", None),
            ("ws-20300101T000000Z-0", None),
            ("ws-20300101T000000Z-02", None),
            ("ws-20300101T000000Z-1000", None),
            ("ws-20300101T000000Z-x", None),
            ("ws-20300101T000000Z-", None),
            ("-20300101T000000Z-2", None),
            ("20300101T000000Z-2", None),
            ("ws-2030010T000000Z-2", None),
            ("ws-2", None),
        ] {
            assert_eq!(parse_name(n), want, "{n}");
        }
        // a stale `.partial-*` of the first name is skipped, not reused or listed
        let ws = t.path().join("w3");
        let stale = stamps(1_950_000_000).0;
        std::fs::create_dir_all(dest.join(format!(".partial-ws-{stale}"))).ok();
        let res = backup(
            &ws,
            &dest,
            &BackupOptions {
                now: Some(1_950_000_000),
                ..BackupOptions::default()
            },
        )
        .unwrap_or_default();
        assert!(
            res["backup"]
                .as_str()
                .is_some_and(|b| b.ends_with(&format!("ws-{stale}-2"))),
            "{res}"
        );
        // a slot rotation freed is never reused: with keep 1 in one pinned second every call gets the next sequence, and the
        // one kept is always the newest call's
        let ws = t.path().join("w0");
        let pin = 1_960_000_000;
        let ps = stamps(pin).0;
        for i in 1..=4u32 {
            let res = backup(
                &ws,
                &dest,
                &BackupOptions {
                    keep: 1,
                    now: Some(pin),
                    ..BackupOptions::default()
                },
            )
            .unwrap_or_default();
            let want = if i == 1 {
                format!("tks-live-{ps}")
            } else {
                format!("tks-live-{ps}-{i}")
            };
            assert!(
                res["backup"].as_str().is_some_and(|b| b.ends_with(&want)),
                "{i}: {res}"
            );
            let listed = list_backups(&dest, Some("tks-live"));
            assert_eq!(listed.len(), 1);
            assert!(listed[0].ends_with(&want), "{listed:?}");
        }
    }

    /// CA-2 class test: no derived cache of a workspace gets into a backup, wherever a past invocation wrote it (`out/cache` from a
    /// relative invocation before CA-1, `out/<corpus>/cache` under any corpus name, the versioned `cache/rs-*` of the workspace
    /// directory), at any depth, as any file kind; near misses (a document or state file whose name or directory merely says cache, the
    /// unversioned `cache/*.rs.bin` this decision leaves as it was) stay in.
    #[test]
    fn class_backup_leaves_every_derived_cache_out() {
        let pats: Vec<String> = DEFAULT_EXCLUDES.iter().map(|s| (*s).to_string()).collect();
        let derived = [
            "out/cache/pair_scores.rs.bin",
            "out/cache/docstate-rs.sqlite-wal",
            "out/cache/rs-0a1b2c3d4e5f6071/search_index.rs.bin",
            "out/cache/clarifications_queue-1-0-1-any.rs.bin",
            "out/tks-live/cache/review_scores.rs.bin",
            "out/tks-halden/cache/rs-9f8e7d6c5b4a3921/asks.rs.bin",
            "out/quarry-copy/cache/refresh.json",
            "cache/rs-42ed883509276261/mention_layer.rs.bin",
            "cache/rs-3289660f72d537ea/search_index.rs.content",
            "cache/rs-00000000deadbeef/nested/deeper.bin",
        ];
        for p in derived {
            assert!(excluded(p, &pats), "{p} would be backed up");
            // the directory is pruned too (list_files never descends into it)
            let dir = p.rsplit_once('/').map_or(p, |(d, _)| d);
            assert!(
                excluded(dir, &pats) || dir.split('/').count() > 3,
                "{dir} would be walked"
            );
        }
        let kept = [
            "docs/ms-20300514-01-cache-review.md",
            "docs/cache/rs-notes.md",
            "out/tks-live/passes/em-20310203-02/cache.json",
            "out/tks-live/c_responses/batch-passes.json",
            "cache/catalog_counts.rs.bin",
            "cached/rs-1/x.bin",
            "outcache/x.bin",
            "registry_log.jsonl",
            "tks.db.before-rebuild-20291112T024052Z",
        ];
        for p in kept {
            assert!(!excluded(p, &pats), "{p} would be left out");
        }
        // a backup of a live-layout workspace that holds every derived path: none is in backup.json, every kept path is
        let Ok(t) = tempfile::tempdir() else { return };
        let ws = t.path().join("tks-live");
        if tks_sdk::Tks::create(
            &ws,
            &tks_sdk::CreateOptions::default(),
            &tks_sdk::OpenOptions::default(),
        )
        .is_err()
        {
            return;
        }
        for p in derived.iter().chain(kept.iter()) {
            let f = ws.join(p);
            std::fs::create_dir_all(f.parent().unwrap_or(&ws)).ok();
            std::fs::write(&f, format!("bytes of {p}")).ok();
        }
        let res = backup(
            &ws,
            &t.path().join("bk"),
            &BackupOptions {
                verify: true,
                now: Some(1_900_000_000),
                ..BackupOptions::default()
            },
        );
        let Ok(res) = res else { return };
        assert_eq!(res["verify"]["ok"], true, "{res}");
        let meta = load_meta(&PathBuf::from(res["backup"].as_str().unwrap_or(""))).unwrap_or_default();
        for p in derived {
            assert!(meta["files"].get(p).is_none(), "{p} is in the backup");
        }
        for p in kept {
            assert!(meta["files"].get(p).is_some(), "{p} is not in the backup");
        }
    }
}
