//! The SQLite implementation (`rusqlite`, bundled SQLite).

use crate::{Dialect, READ_COMPATIBLE_FROM, Result, Row, SCHEMA_VERSION, Store, internal, sha256_hex};
use rusqlite::types::{Value as Sv, ValueRef};
use rusqlite::{Connection, OpenFlags, params_from_iter};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;
use tks_core::{Error, ErrorCode};

/// How a database is opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenMode {
    /// Create or open for writing: WAL, foreign keys, the base DDL and forward-only migrations.
    ReadWrite,
    /// An EXISTING database, no write of any kind (no pragma, DDL, migration or seed): `mode=ro`, falling back to `immutable=1`
    /// when the WAL side files cannot be opened read-only.
    ReadOnly,
}

struct ClockCell(crate::ClockFn);

impl std::fmt::Debug for ClockCell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ClockFn")
    }
}

/// A SQLite database.
#[derive(Debug)]
pub struct SqliteStore {
    conn: RefCell<Connection>,
    /// read-only connections: how this one was opened, to tell when it must be opened again ([`SqliteStore::refresh_reader`])
    ro: RefCell<Option<RoOpen>>,
    /// process-unique number of this connection: part of [`Store::change_token`], so a new connection to the same file never
    /// matches a token of an earlier one
    serial: u64,
    path: String,
    read_only: bool,
    depth: Cell<u32>,
    /// D14: the open unit of work of a read-only store runs on the `immutable=1` connection (a `mode=ro` one could not be opened):
    /// its commit checks that the database did not change under it ([`Store::commit`])
    unit_validate: Cell<bool>,
    /// `total_changes` of the connection when the outermost unit of work began ([`Store::unit_written`])
    unit_base: Cell<Option<u64>>,
    /// savepoint numbering (`tks_sp<n>`)
    sp_seq: Cell<u64>,
    /// per open unit of work: the registry-log files it changed, as they were before (None = did not exist)
    logs: RefCell<Vec<BTreeMap<std::path::PathBuf, Option<Vec<u8>>>>>,
    /// the workspace clock (epoch seconds); `None` = the system clock. Metadata only.
    clock: RefCell<Option<ClockCell>>,
    /// the workspace actor (`TKS_ACTOR`): who the registry events of this connection are recorded for; `None` = `local`
    actor: RefCell<Option<String>>,
}

thread_local! {
    /// D14 test hook: called with the number of rows a statement of this thread has returned so far, after each row
    /// ([`set_row_step_hook`]). Nothing sets it in production.
    static ROW_STEP: Cell<Option<fn(usize)>> = const { Cell::new(None) };
}

/// Install (or clear) this thread's row-step hook of [`Store::query`] and [`Store::rows_digest`] (tests only): the class test of
/// the read-only reader commits and checkpoints a writer between two rows of one statement through it.
#[cfg(test)]
pub fn set_row_step_hook(f: Option<fn(usize)>) {
    ROW_STEP.with(|h| h.set(f));
}

fn row_step(n: usize) {
    if let Some(f) = ROW_STEP.with(Cell::get) {
        f(n);
    }
}

/// How many times [`SqliteStore::read_validated`] runs a statement again after the database changed under it.
const READ_RETRIES: u32 = 3;

/// The retryable answer of a read the database kept changing under (D14): `WORKSPACE_LOCKED`, retry after 1 s.
fn changed_under_read(what: &str) -> Error {
    let mut e = Error::new(ErrorCode::WorkspaceLocked, format!("{what}; retry"));
    e.retry_after_seconds = Some(1);
    e
}

static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_serial() -> u64 {
    SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Map a driver error to the workspace error. SQL text and paths are never included.
pub(crate) fn db_err(e: &rusqlite::Error) -> Error {
    use rusqlite::ErrorCode as C;
    if let rusqlite::Error::SqliteFailure(f, msg) = e {
        let text = msg.clone().unwrap_or_else(|| f.to_string());
        return match f.code {
            C::ReadOnly => Error::new(ErrorCode::ReadOnly, format!("database is read-only: {text}")),
            C::DatabaseBusy | C::DatabaseLocked => {
                Error::new(ErrorCode::WorkspaceLocked, format!("database is locked: {text}"))
            }
            _ => internal(format!("storage error: {text}")),
        };
    }
    internal(format!("storage error: {e}"))
}

fn to_sql(v: &Value) -> Sv {
    match v {
        Value::Null => Sv::Null,
        Value::Bool(b) => Sv::Integer(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .map_or_else(|| Sv::Real(n.as_f64().unwrap_or(0.0)), Sv::Integer),
        Value::String(s) => Sv::Text(s.clone()),
        other => Sv::Text(tks_core::pyval::py_json_dumps(other)),
    }
}

fn from_ref(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::from(i),
        ValueRef::Real(f) => serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number),
        ValueRef::Text(t) => Value::String(
            std::str::from_utf8(t).map_or_else(|_| String::from_utf8_lossy(t).into_owned(), str::to_string),
        ),
        ValueRef::Blob(b) => Value::String(crate::hex(b)),
    }
}

fn uri_of(path: &Path) -> String {
    let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut out = String::from("file:");
    for b in abs.to_string_lossy().bytes() {
        match b {
            b'%' | b'?' | b'#' | b' ' => {
                let _ = write!(out, "%{b:02X}");
            }
            _ => out.push(char::from(b)),
        }
    }
    out
}

/// The SQLite URI of a read-only open (`tks.store.readonly_uri`, D100): `mode=ro` always (the connection cannot write, never
/// checkpoints, never migrates). A database in WAL mode with no `-wal` content, no `-shm` and no `-journal` was closed cleanly
/// (everything is in the main file): `mode=ro` alone would CREATE empty `-wal` / `-shm` files next to it, so it is opened with
/// `immutable=1` too. With a non-empty `-wal` or an existing `-shm` / `-journal` (a live or crashed writer) only `mode=ro` is used,
/// so the pending WAL frames are read; SQLite then updates the shared-memory index `-shm` but never the main file or the `-wal`.
fn readonly_uri(path: &Path, snapshot: bool) -> String {
    let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let side = |suffix: &str| std::path::PathBuf::from(format!("{}{suffix}", abs.to_string_lossy()));
    let live = snapshot
        || std::fs::metadata(side("-wal")).is_ok_and(|m| m.len() > 0)
        || side("-shm").exists()
        || side("-journal").exists();
    format!(
        "{}{}",
        uri_of(path),
        if live { "?mode=ro" } else { "?mode=ro&immutable=1" }
    )
}

/// What a read-only connection was opened against: whether `immutable=1` was used, and the identity and state of the files then. An
/// `immutable=1` connection assumes the file never changes: it takes no lock, reads no `-wal` and keeps pages it has read. A writer
/// that starts later (an ingest's reconcile + apply) then appends to a `-wal` the reader never sees and checkpoints pages into the main
/// file under it, so a long-lived reader (`tks serve` / `tks mcp --read-only`) mixes old and new pages: stale answers, then
/// `database disk image is malformed`. [`SqliteStore::refresh_reader`] opens such a connection again before its next statement.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RoOpen {
    path: std::path::PathBuf,
    immutable: bool,
    /// `(device, inode, length, mtime ns)` of the main file at the open
    main: Option<(u64, u64, u64, i128)>,
    /// how many times this store opened its connection (part of the change token)
    generation: u64,
}

fn file_state(p: &Path) -> Option<(u64, u64, u64, i128)> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(p).ok()?;
    Some((
        m.dev(),
        m.ino(),
        m.len(),
        i128::from(m.mtime()) * 1_000_000_000 + i128::from(m.mtime_nsec()),
    ))
}

/// How long after its last modification a file's state is taken for [`RoOpen::stale`] (D14). The kernel stamps `mtime` from a
/// coarse clock (one tick is 1-10 ms), so a writer that checkpoints into the file in the same tick as the state was taken leaves
/// it with the same length and `mtime`, and the change would go unseen.
const MTIME_SETTLE: std::time::Duration = std::time::Duration::from_millis(20);

/// Wait until the file's `mtime` is at least [`MTIME_SETTLE`] old, so any later write gives it another `mtime`. Waits only right
/// after a writer finished (at most 20 ms).
fn settle_mtime(p: &Path) {
    let Ok(m) = std::fs::metadata(p).and_then(|m| m.modified()) else {
        return;
    };
    if let Ok(age) = std::time::SystemTime::now().duration_since(m)
        && let Some(rest) = MTIME_SETTLE.checked_sub(age)
    {
        std::thread::sleep(rest);
    }
}

fn side_live(p: &Path) -> bool {
    let side = |suffix: &str| std::path::PathBuf::from(format!("{}{suffix}", p.to_string_lossy()));
    std::fs::metadata(side("-wal")).is_ok_and(|m| m.len() > 0)
        || side("-shm").exists()
        || side("-journal").exists()
}

impl RoOpen {
    /// The connection no longer reads the database at `path`: an `immutable=1` one once a writer appeared (`-wal` / `-shm` /
    /// `-journal`) or the main file changed; any one once the path names another file (a swap / restore / rename-replace).
    fn stale(&self) -> bool {
        let now = file_state(&self.path);
        let ident = |s: Option<(u64, u64, u64, i128)>| s.map(|(d, i, _, _)| (d, i));
        if ident(now) != ident(self.main) {
            return true;
        }
        self.immutable && (now != self.main || side_live(&self.path))
    }
}

/// A read-only connection to `p` ([`readonly_uri`]); `snapshot`: `mode=ro` without `immutable=1` even for a cleanly closed file
/// (a unit of work needs SQLite's own snapshot; the `-shm` index it creates is the cost), an error when that cannot be opened.
fn open_read_only_connection(p: &Path, snapshot: bool) -> Result<(Connection, RoOpen)> {
    if !p.exists() {
        return Err(Error::new(ErrorCode::NotFound, "no such database"));
    }
    let abs = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let uri = readonly_uri(p, snapshot);
    let immutable = uri.ends_with("immutable=1");
    if immutable {
        settle_mtime(&abs);
    }
    let main = file_state(&abs);
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
    let conn = Connection::open_with_flags(uri, flags).map_err(|e| db_err(&e))?;
    conn.query_row("SELECT 1 FROM sqlite_master LIMIT 1", [], |_| Ok(()))
        .or_else(|e| {
            if matches!(e, rusqlite::Error::QueryReturnedNoRows) {
                Ok(())
            } else {
                Err(e)
            }
        })
        .map_err(|e| db_err(&e))?;
    Ok((
        conn,
        RoOpen {
            path: abs,
            immutable,
            main,
            generation: 0,
        },
    ))
}

impl SqliteStore {
    /// `Store.open(path, read_only=True)` (D100): an existing database opened without ANY write (no pragma, no DDL, no migration, no
    /// WAL checkpoint, no sidecar file for a cleanly closed database) and with the schema check of the reference: a database older
    /// than this binary is `MIGRATION_REQUIRED` (`details {found, required, fix}`; a read-only open cannot migrate), a newer one
    /// `SCHEMA_TOO_NEW` (`details {found, supported}`). [`SqliteStore::open`] with [`OpenMode::ReadOnly`] only refuses a newer one
    /// (the form the tooling that must read an outdated file BEFORE migrating it uses).
    pub fn open_read_only(path: impl AsRef<Path>) -> Result<Self> {
        let p = path.as_ref();
        let st = Self::open(p, OpenMode::ReadOnly, "")?;
        let mut have = st.schema_version()?;
        if have >= READ_COMPATIBLE_FROM && st.contiguous_version()? < READ_COMPATIBLE_FROM {
            have = st.contiguous_version()?; // a hole below the read-compatible version: read as the last complete one
        }
        if have < READ_COMPATIBLE_FROM {
            let mut e = Error::new(
                ErrorCode::MigrationRequired,
                format!(
                    "{} has storage schema version {have}, this binary needs {SCHEMA_VERSION}, and a read-only open cannot migrate; run `tks --workspace <ws> seed` (it opens the database for writing and applies the forward-only migrations), then retry",
                    st.path
                ),
            );
            e.details =
                Some(json!({"found": have, "required": SCHEMA_VERSION, "fix": "tks --workspace <ws> seed"}));
            return Err(e);
        }
        Ok(st)
    }

    /// Open (and, read-write, create and migrate) the database at `path` (`":memory:"` is allowed read-write).
    /// `now` is written to `schema_version.applied_at` for each migration this call applies.
    pub fn open(path: impl AsRef<Path>, mode: OpenMode, now: &str) -> Result<Self> {
        let p = path.as_ref();
        let shown = p.to_string_lossy().into_owned();
        match mode {
            OpenMode::ReadOnly => {
                if !p.exists() {
                    return Err(Error::new(ErrorCode::NotFound, "no such database"));
                }
                let (conn, ro) = open_read_only_connection(p, false)?;
                let st = Self {
                    conn: RefCell::new(conn),
                    ro: RefCell::new(Some(ro)),
                    path: shown,
                    read_only: true,
                    depth: Cell::new(0),
                    unit_validate: Cell::new(false),
                    unit_base: Cell::new(None),
                    sp_seq: Cell::new(0),
                    logs: RefCell::new(Vec::new()),
                    clock: RefCell::new(None),
                    actor: RefCell::new(None),
                    serial: next_serial(),
                };
                st.check_version()?;
                Ok(st)
            }
            OpenMode::ReadWrite => {
                let conn = Connection::open(p).map_err(|e| db_err(&e))?;
                let st = Self {
                    conn: RefCell::new(conn),
                    ro: RefCell::new(None),
                    path: shown,
                    read_only: false,
                    depth: Cell::new(0),
                    unit_validate: Cell::new(false),
                    unit_base: Cell::new(None),
                    sp_seq: Cell::new(0),
                    logs: RefCell::new(Vec::new()),
                    clock: RefCell::new(None),
                    actor: RefCell::new(None),
                    serial: next_serial(),
                };
                set_wal(&st.conn.borrow()).map_err(|e| db_err(&e))?;
                st.conn
                    .borrow()
                    .execute_batch("PRAGMA foreign_keys=ON")
                    .map_err(|e| db_err(&e))?;
                migrate(&st, now)?;
                Ok(st)
            }
        }
    }

    /// A plain read-write connection: no pragma, no DDL, no migration (what `sqlite3.connect` does). For tests and harnesses that
    /// need a database in an arbitrary legacy shape; production code uses [`SqliteStore::open`].
    pub fn open_raw(path: impl AsRef<Path>) -> Result<Self> {
        let p = path.as_ref();
        let conn = Connection::open(p).map_err(|e| db_err(&e))?;
        Ok(Self {
            conn: RefCell::new(conn),
            ro: RefCell::new(None),
            path: p.to_string_lossy().into_owned(),
            read_only: false,
            depth: Cell::new(0),
            unit_validate: Cell::new(false),
            unit_base: Cell::new(None),
            sp_seq: Cell::new(0),
            logs: RefCell::new(Vec::new()),
            clock: RefCell::new(None),
            actor: RefCell::new(None),
            serial: next_serial(),
        })
    }

    /// An in-memory read-write database (tests, scratch work).
    pub fn memory() -> Result<Self> {
        Self::open(":memory:", OpenMode::ReadWrite, "1970-01-01T00:00:00Z")
    }

    fn check_version(&self) -> Result<()> {
        if self.has_table("schema_migrations")? {
            let v = self.schema_version()?;
            if v > SCHEMA_VERSION {
                let mut e = Error::new(
                    ErrorCode::SchemaTooNew,
                    format!(
                        "{} has storage schema version {v}; this binary knows {SCHEMA_VERSION}",
                        self.path
                    ),
                );
                e.details = Some(json!({"found": v, "supported": SCHEMA_VERSION}));
                return Err(e);
            }
        }
        Ok(())
    }

    /// The largest n such that migrations 1..=n are all recorded (0 without the table).
    pub fn contiguous_version(&self) -> Result<i64> {
        if !self.has_table("schema_migrations")? {
            return Ok(0);
        }
        let have: std::collections::BTreeSet<i64> = self
            .query("SELECT version FROM schema_migrations ORDER BY version", &[])?
            .iter()
            .filter_map(|r| r.get("version").and_then(Value::as_i64))
            .collect();
        let mut n = 0;
        while have.contains(&(n + 1)) {
            n += 1;
        }
        Ok(n)
    }

    /// The highest migration recorded in `schema_migrations` (0 for a database that was never migrated).
    pub fn schema_version(&self) -> Result<i64> {
        if !self.has_table("schema_migrations")? {
            return Ok(0);
        }
        Ok(self
            .query("SELECT COALESCE(MAX(version), 0) v FROM schema_migrations", &[])?
            .first()
            .and_then(|r| r.get("v").and_then(Value::as_i64))
            .unwrap_or(0))
    }
}

impl Store for SqliteStore {
    fn as_dyn(&self) -> &dyn Store {
        self
    }
    fn dialect(&self) -> Dialect {
        Dialect::Sqlite
    }

    fn path(&self) -> &str {
        &self.path
    }

    fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// `<connection serial>:<PRAGMA data_version>:<total_changes>`: `data_version` moves when ANOTHER connection commits, `total_changes`
    /// when this one writes a row (also inside a transaction, also when it is rolled back later: a stale token only costs a rebuild).
    fn change_token(&self) -> Option<String> {
        self.refresh_reader().ok()?;
        let conn = self.conn.borrow();
        let dv: i64 = conn.query_row("PRAGMA data_version", [], |r| r.get(0)).ok()?;
        // a reader opened again is a new connection: its counters start over, so its generation is part of the token
        let gen_ = self.ro.borrow().as_ref().map_or(0, |r| r.generation);
        Some(format!("{}.{gen_}:{dv}:{}", self.serial, conn.total_changes()))
    }

    fn query(&self, sql: &str, params: &[Value]) -> Result<Vec<Row>> {
        self.read_validated(|conn| {
            let mut stmt = conn.prepare_cached(sql)?;
            let names: Vec<String> = stmt.column_names().iter().map(|s| (*s).to_string()).collect();
            let mut rows = stmt.query(params_from_iter(params.iter().map(to_sql)))?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                let mut m = Row::with_capacity(names.len());
                for (i, n) in names.iter().enumerate() {
                    m.insert(n.clone(), from_ref(r.get_ref(i)?));
                }
                out.push(m);
                row_step(out.len());
            }
            Ok(out)
        })
    }

    /// ST-1: every value hashed where SQLite holds it (no row map is built): a table of 14,000 commitments in about 15 ms.
    fn rows_digest(&self, sql: &str) -> Result<String> {
        self.read_validated(|conn| {
            let mut stmt = conn.prepare_cached(sql)?;
            let n = stmt.column_count();
            let mut rows = stmt.query([])?;
            let mut acc = crate::RowsDigest::default();
            let mut seen = 0usize;
            while let Some(r) = rows.next()? {
                let mut row = crate::RowsDigest::row();
                for i in 0..n {
                    match r.get_ref(i)? {
                        ValueRef::Null => row.put(b"n"),
                        ValueRef::Integer(x) => {
                            row.put(b"i");
                            row.put(&x.to_le_bytes());
                        }
                        ValueRef::Real(x) => {
                            row.put(b"r");
                            row.put(&x.to_bits().to_le_bytes());
                        }
                        ValueRef::Text(t) => {
                            row.put(b"t");
                            row.put(t);
                        }
                        ValueRef::Blob(b) => {
                            row.put(b"b");
                            row.put(b);
                        }
                    }
                }
                acc.add(&row);
                seen += 1;
                row_step(seen);
            }
            Ok(acc.hex())
        })
    }

    fn execute(&self, sql: &str, params: &[Value]) -> Result<usize> {
        self.refresh_reader()?;
        let conn = self.conn.borrow();
        let mut stmt = conn.prepare_cached(sql).map_err(|e| db_err(&e))?;
        stmt.execute(params_from_iter(params.iter().map(to_sql)))
            .map_err(|e| db_err(&e))
    }

    fn execute_batch(&self, sql: &str) -> Result<()> {
        self.refresh_reader()?;
        self.conn.borrow().execute_batch(sql).map_err(|e| db_err(&e))
    }

    fn in_write_unit(&self) -> bool {
        self.depth.get() > 0 || !self.conn.borrow().is_autocommit()
    }

    fn unit_written(&self) -> bool {
        if !self.in_write_unit() {
            return false;
        }
        // a transaction opened by a raw BEGIN has no base: counted as written
        match (self.depth.get() > 0, self.unit_base.get()) {
            (true, Some(b)) => self.conn.borrow().total_changes() != b,
            _ => true,
        }
    }

    fn begin(&self) -> Result<()> {
        // One atomic unit of work (D90): the outermost unit is an explicit BEGIN, a nested one is a savepoint, so a caller may
        // catch the error of an inner unit and go on with the outer one.
        //
        // D05: on a read-write connection the outermost unit is `BEGIN IMMEDIATE`: it takes the database write lock before its
        // first read, so the files a unit reads, changes and writes (the manifest, the passes files) are read and written under that
        // lock, and a second writer waits at its own `begin` (the busy timeout) instead of working from what it read before.
        // D14: on a read-only store the unit runs on a `mode=ro` connection (one snapshot for all its statements); when that cannot
        // be opened, on the immutable one, and its commit checks that nothing changed.
        let d = self.depth.get();
        if d == 0 {
            self.refresh_reader()?;
            if self.read_only {
                self.unit_on_snapshot();
            }
            self.conn
                .borrow()
                .execute_batch(if self.read_only {
                    "BEGIN"
                } else {
                    "BEGIN IMMEDIATE"
                })
                .map_err(|e| db_err(&e))?;
            self.unit_base.set(Some(self.conn.borrow().total_changes()));
        } else {
            self.sp_seq.set(self.sp_seq.get() + 1);
            self.conn
                .borrow()
                .execute_batch(&format!("SAVEPOINT tks_sp{d}"))
                .map_err(|e| db_err(&e))?;
        }
        self.depth.set(d + 1);
        self.logs.borrow_mut().push(BTreeMap::new());
        Ok(())
    }

    fn commit(&self) -> Result<()> {
        let d = self.depth.get();
        if d == 0 {
            return Ok(());
        }
        let snaps = self.logs.borrow_mut().pop().unwrap_or_default();
        self.depth.set(d - 1);
        if d == 1 {
            self.unit_base.set(None);
            let changed =
                self.unit_validate.replace(false) && self.ro.borrow().as_ref().is_some_and(RoOpen::stale);
            self.conn
                .borrow()
                .execute_batch("COMMIT")
                .map_err(|e| db_err(&e))?;
            if changed {
                return Err(changed_under_read(
                    "the database changed during a read-only unit of work",
                ));
            }
            Ok(())
        } else {
            self.conn
                .borrow()
                .execute_batch(&format!("RELEASE tks_sp{}", d - 1))
                .map_err(|e| db_err(&e))?;
            // the parent must be able to undo what this level wrote
            if let Some(parent) = self.logs.borrow_mut().last_mut() {
                for (p, data) in snaps {
                    parent.entry(p).or_insert(data);
                }
            }
            Ok(())
        }
    }

    fn rollback(&self) -> Result<()> {
        let d = self.depth.get();
        if d == 0 {
            return Ok(());
        }
        let snaps = self.logs.borrow_mut().pop().unwrap_or_default();
        self.depth.set(d - 1);
        let r = if d == 1 {
            self.unit_base.set(None);
            self.unit_validate.set(false);
            self.conn.borrow().execute_batch("ROLLBACK")
        } else {
            let n = d - 1;
            self.conn
                .borrow()
                .execute_batch(&format!("ROLLBACK TO tks_sp{n}; RELEASE tks_sp{n}"))
        };
        for (path, data) in snaps {
            match data {
                Some(bytes) => {
                    let _ = std::fs::write(&path, bytes);
                }
                None => {
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
        r.map_err(|e| db_err(&e))
    }

    fn note_log_change(&self, path: &Path) {
        if let Some(top) = self.logs.borrow_mut().last_mut() {
            top.entry(path.to_path_buf())
                .or_insert_with(|| std::fs::read(path).ok());
        }
    }

    fn actor(&self) -> Option<String> {
        self.actor.borrow().clone()
    }

    fn now_epoch(&self) -> i64 {
        match self.clock.borrow().as_ref() {
            Some(c) => (c.0)(),
            None => crate::system_epoch(),
        }
    }
}

impl SqliteStore {
    /// A read-only connection outside a unit of work whose view is stale ([`RoOpen::stale`]) is opened again (`mode=ro` once a
    /// writer is live, so SQLite itself keeps it consistent from then on). Read-write connections and open units of work: nothing.
    fn refresh_reader(&self) -> Result<()> {
        if !self.read_only || self.depth.get() != 0 {
            return Ok(());
        }
        let stale = self.ro.borrow().as_ref().is_some_and(RoOpen::stale);
        if !stale {
            return Ok(());
        }
        self.reopen_reader(false)
    }

    /// Open the read-only connection again (`snapshot`: as `mode=ro`, see [`open_read_only_connection`]).
    fn reopen_reader(&self, snapshot: bool) -> Result<()> {
        let path = self
            .ro
            .borrow()
            .as_ref()
            .map(|r| r.path.clone())
            .unwrap_or_default();
        let (conn, mut ro) = open_read_only_connection(&path, snapshot)?;
        ro.generation = self.ro.borrow().as_ref().map_or(0, |r| r.generation) + 1;
        *self.conn.borrow_mut() = conn;
        *self.ro.borrow_mut() = Some(ro);
        Ok(())
    }

    /// D14: the outermost unit of a read-only store reads one snapshot. An `immutable=1` connection has none (it takes no lock and
    /// never looks at a writer's `-wal`), so the unit moves to a `mode=ro` connection; when that cannot be opened (no `-shm` can be
    /// created next to the file, e.g. a read-only directory) it stays where it is and [`Store::commit`] validates.
    fn unit_on_snapshot(&self) {
        let immutable = self.ro.borrow().as_ref().is_some_and(|r| r.immutable);
        if immutable && self.reopen_reader(true).is_err() {
            self.unit_validate.set(true);
        }
    }

    /// D14: one read statement (`f`) whose result is of one database version. On an `immutable=1` connection outside a unit, a
    /// writer that starts and checkpoints while the statement runs gives it pages of two versions (stale rows, or `database disk
    /// image is malformed`), so after the statement the files are checked again ([`RoOpen::stale`]): when they changed or the
    /// statement failed as corrupt, the result is discarded and the statement runs again on a connection opened again, at most
    /// [`READ_RETRIES`] times; then a retryable `WORKSPACE_LOCKED`. Other connections answer as they are (SQLite's own snapshot).
    fn read_validated<T>(&self, mut f: impl FnMut(&Connection) -> rusqlite::Result<T>) -> Result<T> {
        let mut attempt = 0;
        loop {
            self.refresh_reader()?;
            let r = f(&self.conn.borrow());
            let checked = self.read_only
                && self.depth.get() == 0
                && self.ro.borrow().as_ref().is_some_and(|o| o.immutable);
            if !checked {
                return r.map_err(|e| db_err(&e));
            }
            let corrupt = matches!(&r, Err(rusqlite::Error::SqliteFailure(e, _))
                if matches!(e.code, rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase));
            let stale = self.ro.borrow().as_ref().is_some_and(RoOpen::stale);
            if !stale && !corrupt {
                return r.map_err(|e| db_err(&e));
            }
            if attempt == READ_RETRIES {
                return Err(changed_under_read(
                    "the database changed during every attempt of a read",
                ));
            }
            attempt += 1;
            if !stale {
                self.reopen_reader(false)?;
            }
        }
    }

    /// The outermost unit of work as `BEGIN IMMEDIATE`: the write lock is taken at once, waiting out the busy timeout when another
    /// connection holds it (a plain `BEGIN` that read first and then writes fails at once with `SQLITE_BUSY`).
    fn begin_immediate(&self) -> Result<()> {
        // every outermost unit of a read-write connection is `BEGIN IMMEDIATE` now (D05, [`Store::begin`])
        self.begin()
    }

    /// Use `clock` (epoch seconds) for every `created_at` / `decided_at` this store writes: the workspace clock. Metadata only.
    pub fn set_clock(&self, clock: crate::ClockFn) {
        *self.clock.borrow_mut() = Some(ClockCell(clock));
    }

    /// Record the registry events of this connection for `actor` (the workspace's `TKS_ACTOR`; `W.of(store).actor`).
    pub fn set_actor(&self, actor: Option<String>) {
        *self.actor.borrow_mut() = actor;
    }
}

/// The numbered migrations of the reference (`tks.store.MIGRATIONS`; generated into `sql/poc_migrations.json` by
/// `rust/tools/gen_schema.py`, so the descriptions and checksums cannot drift). Forward-only, idempotent, recorded in
/// `schema_migrations(version, description, checksum, applied_at)`; `PRAGMA user_version` holds the newest one.
///
/// 1. baseline: the guarded columns of the early POC (clarification suggestions, fact dates, staged flags, entity definitions).
/// 2. eager schema: `commitments` (with `flags`), `staged_entities`, `term_evidence`, `entity_external_refs` exist in every
///    database ([`Store::ensure_eager_schema`]).
/// 3. `commitments.stated_by` / `commitments.stated_at` (D62), nullable, appended after the existing columns
///    ([`Store::ensure_stated_columns`]).
///
/// The base DDL and migration 1 run on every read-write open, as the reference does (every statement is `IF NOT EXISTS` or
/// guarded by a column check). A database built by the earlier Rust binary may still carry its own `schema_version` table: it is
/// left alone and ignored.
fn numbered() -> Result<Vec<(i64, String)>> {
    let list: Vec<(i64, String)> = serde_json::from_str(include_str!("../sql/poc_migrations.json"))
        .map_err(|e| internal(format!("sql/poc_migrations.json: {e}")))?;
    Ok(list)
}

/// `hashlib.sha256(f"{version}|{description}".encode()).hexdigest()[:16]`.
fn checksum(version: i64, description: &str) -> String {
    sha256_hex(format!("{version}|{description}").as_bytes())[..16].to_string()
}

/// How long [`set_wal`] retries a busy switch to WAL (the connection's busy timeout: rusqlite's default 5 s).
const WAL_SWITCH_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// `PRAGMA journal_mode=WAL`, waiting for the lock. Switching a database into WAL needs an exclusive lock, and SQLite answers
/// `SQLITE_BUSY` at once instead of calling the busy handler while another connection holds one: several processes opening one fresh
/// file together (the agent's parallel `next` / `answer`) then fail with `database is locked`. A database already in WAL needs no
/// switch (the mode is read first, which takes no lock); a busy switch is retried until [`WAL_SWITCH_WAIT`] has passed.
fn set_wal(conn: &Connection) -> rusqlite::Result<()> {
    let mode = |sql: &str| -> rusqlite::Result<Option<String>> {
        match conn.query_row(sql, [], |r| r.get::<_, String>(0)) {
            Ok(m) => Ok(Some(m)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    };
    if mode("PRAGMA journal_mode")?.is_some_and(|m| m.eq_ignore_ascii_case("wal")) {
        return Ok(());
    }
    let start = std::time::Instant::now();
    let mut pause = std::time::Duration::from_millis(1);
    loop {
        match mode("PRAGMA journal_mode=WAL") {
            Err(rusqlite::Error::SqliteFailure(f, _))
                if matches!(
                    f.code,
                    rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
                ) && start.elapsed() < WAL_SWITCH_WAIT =>
            {
                std::thread::sleep(pause);
                pause = (pause * 2).min(std::time::Duration::from_millis(50));
            }
            r => return r.map(|_| ()),
        }
    }
}

/// Apply the migrations the database lacks. `SCHEMA_TOO_NEW` when it is ahead of this binary.
pub fn migrate(store: &SqliteStore, now: &str) -> Result<()> {
    let list = numbered()?;
    // A current database needs no write: every statement below is a no-op on it. Skipping them keeps concurrent read-write opens
    // from contending for the write lock (a deferred transaction that read and then writes fails with SQLITE_BUSY at once instead of
    // waiting out the busy timeout).
    if is_current(store, &list)? {
        return Ok(());
    }
    // the write lock first, so a concurrent open waits (busy timeout) instead of failing; then the state again under the lock
    store.begin_immediate()?;
    let r = migrate_locked(store, &list, now);
    match r {
        Ok(()) => store.commit(),
        Err(e) => {
            let _ = store.rollback();
            Err(
                if matches!(e.code, ErrorCode::SchemaTooNew | ErrorCode::MigrationFailed) {
                    e
                } else {
                    Error::new(ErrorCode::MigrationFailed, format!("migration: {}", e.message))
                },
            )
        }
    }
}

/// `PRAGMA user_version` is this binary's and every numbered migration is recorded.
fn is_current(store: &SqliteStore, list: &[(i64, String)]) -> Result<bool> {
    let uv = store
        .conn
        .borrow()
        .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
        .map_err(|e| db_err(&e))?;
    if uv != SCHEMA_VERSION || !store.has_table("schema_migrations")? {
        return Ok(false);
    }
    let recorded: BTreeSet<i64> = store
        .query("SELECT version FROM schema_migrations ORDER BY version", &[])?
        .iter()
        .filter_map(|r| r.get("version").and_then(Value::as_i64))
        .collect();
    // a recorded migration newer than this binary is SCHEMA_TOO_NEW, decided by the full path
    if recorded.iter().any(|v| *v > SCHEMA_VERSION) || !list.iter().all(|(v, _)| recorded.contains(v)) {
        return Ok(false);
    }
    // and every table and index the every-open DDL creates is there (a statement added to it later is not a numbered migration)
    let have: BTreeSet<String> = store
        .query(
            "SELECT name FROM sqlite_master WHERE type IN ('table','index')",
            &[],
        )?
        .iter()
        .filter_map(|r| r.get("name").and_then(Value::as_str).map(str::to_string))
        .collect();
    Ok(every_open_ddl_names().iter().all(|n| have.contains(n)))
}

/// The names of the tables and indexes `CREATE ... IF NOT EXISTS <name>` of the DDL [`migrate`] runs on every open.
fn every_open_ddl_names() -> Vec<String> {
    let mut out = Vec::new();
    for sql in [
        include_str!("../sql/poc_migrations.sql"),
        include_str!("../sql/poc_base.sql"),
        include_str!("../sql/poc_history.sql"),
    ] {
        for part in sql.split("IF NOT EXISTS").skip(1) {
            let name: String = part
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() {
                out.push(name);
            }
        }
    }
    out
}

/// The migration under the write lock taken by [`migrate`].
fn migrate_locked(store: &SqliteStore, list: &[(i64, String)], now: &str) -> Result<()> {
    store.execute_batch(include_str!("../sql/poc_migrations.sql"))?;
    let have = store.schema_version()?;
    if have > SCHEMA_VERSION {
        return Err(Error::new(
            ErrorCode::SchemaTooNew,
            format!("database schema version {have} is newer than this binary ({SCHEMA_VERSION})"),
        ));
    }
    let recorded: Vec<i64> = store
        .query("SELECT version FROM schema_migrations ORDER BY version", &[])?
        .iter()
        .filter_map(|r| r.get("version").and_then(Value::as_i64))
        .collect();
    let step = (|| -> Result<()> {
        store.execute_batch(include_str!("../sql/poc_base.sql"))?;
        store.ensure_columns(
            "clarifications",
            &[
                ("suggested_entity_id", "TEXT"),
                ("suggestion_score", "REAL"),
                ("suggestion_reasons", "TEXT"),
                ("suggestion_band", "TEXT"),
                ("type_guess", "TEXT"),
                ("doc_count", "INTEGER"),
            ],
        )?;
        store.ensure_columns("facts", &[("date_basis", "TEXT"), ("date_confidence", "TEXT")])?;
        store.ensure_columns("staged_facts", &[("reject_reason", "TEXT"), ("flags", "TEXT")])?;
        store.ensure_columns("entities", &[("definition", "TEXT")])?;
        for (version, description) in list {
            if recorded.contains(version) {
                continue;
            }
            match *version {
                1 => {} // the guarded columns above run on every open
                2 => store.ensure_eager_schema()?,
                3 => store.ensure_stated_columns()?,
                // docrev (docs/DOCUMENT_REVISIONS.md): new tables only
                4 => store.execute_batch(include_str!("../sql/poc_revisions.sql"))?,
                5 => store.ensure_doc_id_columns()?,
                6 => store.ensure_project_columns()?,
                v => return Err(internal(format!("no code for migration {v}"))),
            }
            store.execute(
                &store.dialect().insert_ignore(
                    "schema_migrations",
                    &["version", "description", "checksum", "applied_at"],
                ),
                &[
                    Value::from(*version),
                    Value::from(description.as_str()),
                    Value::from(checksum(*version, description)),
                    Value::from(now),
                ],
            )?;
        }
        store.execute_batch(&format!("PRAGMA user_version={SCHEMA_VERSION}"))?;
        // read indexes of the change-over-time views (`tks.store.HISTORY_DDL`): every read-write open
        store.execute_batch(include_str!("../sql/poc_history.sql"))
    })();
    step.map_err(|e| Error::new(ErrorCode::MigrationFailed, format!("migration: {}", e.message)))
}
