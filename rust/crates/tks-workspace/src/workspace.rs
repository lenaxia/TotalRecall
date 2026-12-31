//! The `Workspace` handle (spec `Workspace` plus the proof-of-concept layout hints).

use crate::clock::{Clock, SystemClock, iso};
use crate::policies::WorkspacePolicies;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tks_core::{Error, ErrorCode};
use tks_store::{OpenMode, SqliteStore, pyjson, sha256_hex};

pub const SPEC_VERSION: &str = "1.0.0-draft.1";
pub const ONTOLOGY_VERSION: i64 = 3;
pub const STORAGE_SCHEMA_VERSION: i64 = tks_store::SCHEMA_VERSION; // one number: the store's last migration (as the reference)
pub const MANIFEST: &str = "workspace.json";
const LOCK_NAME: &str = ".workspace.lock";

type Result<T> = std::result::Result<T, Error>;

use tks_core::error::io_err;

/// simp-f SIF-2: `policies.threads.status_lines` of `root/workspace.json` for [`Workspace::from_env`]: false when the file, its
/// `policies` or its `threads` is absent or the file is no JSON object; a `threads` value the policy parser refuses is an error, as in
/// [`Workspace::open`].
fn status_lines_at(root: &Path) -> Result<bool> {
    let Ok(text) = std::fs::read_to_string(root.join(MANIFEST)) else {
        return Ok(false);
    };
    let Some(threads) = tks_core::json::parse_str(&text)
        .ok()
        .and_then(|d: Value| d.pointer("/policies/threads").cloned())
    else {
        return Ok(false);
    };
    WorkspacePolicies::from_value(Some(&json!({ "threads": threads })))
        .map(|p| p.status_lines)
        .map_err(|f| {
            Error::new(
                ErrorCode::InvalidRequest,
                format!("workspace.json: {}", f.message),
            )
        })
}

/// `tks/workspace.py::_canon`: strings and keys NFC, keys sorted, compact separators, non-ASCII raw.
#[must_use]
pub fn canon(v: &Value) -> String {
    fn nfc(v: &Value) -> Value {
        match v {
            Value::String(s) => Value::String(tks_textnorm::nfc(s)),
            Value::Array(a) => Value::Array(a.iter().map(nfc).collect()),
            Value::Object(m) => Value::Object(
                m.iter()
                    .map(|(k, x)| (tks_textnorm::nfc(k), nfc(x)))
                    .collect::<Map<_, _>>(),
            ),
            other => other.clone(),
        }
    }
    pyjson::dumps_compact(&nfc(v))
}

/// One user's data: paths, policies, the clock. Cloning shares the clock.
#[derive(Debug, Clone)]
pub struct Workspace {
    pub corpus_dir: PathBuf,
    pub out_dir: PathBuf,
    pub db_path: PathBuf,
    pub name: String,
    /// the directory holding `workspace.json` (`None` for an environment workspace)
    pub root: Option<PathBuf>,
    pub policies: WorkspacePolicies,
    /// explicit replacement of the per-corpus passes base (env `TKS_PASSES_OUT`)
    pub passes_out: Option<PathBuf>,
    /// who is recorded for review decisions (env `TKS_ACTOR`)
    pub actor: Option<String>,
    pub created_at: String,
    pub read_only: bool,
    pub clock: Arc<dyn Clock>,
}

/// The advisory write lock; released when dropped.
#[derive(Debug)]
pub struct LockGuard {
    file: File,
    recorded: bool,
}

impl LockGuard {
    /// Write `holder` (one JSON object: `pid`, `kind`, ...) into the lock file, so [`Workspace::lock_holder`] can name a long-lived
    /// holder (a writable `tks serve` / `tks mcp`). Cleared again when the guard drops. Best effort: a failure only loses the name.
    pub fn record_holder(&mut self, holder: &Value) {
        use std::io::Write as _;
        if self.file.set_len(0).is_ok()
            && self
                .file
                .write_all(tks_core::pyjson::dumps(holder).as_bytes())
                .is_ok()
        {
            self.recorded = true;
        }
    }
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        if self.recorded {
            let _ = self.file.set_len(0);
        }
        let _ = self.file.unlock();
    }
}

impl Workspace {
    /// An explicit database file and corpus directory (what `TKS(db, corpus)` always meant).
    #[must_use]
    pub fn at(
        db: impl Into<PathBuf>,
        corpus: impl Into<PathBuf>,
        out_dir: Option<PathBuf>,
        name: Option<&str>,
    ) -> Self {
        let db: PathBuf = db.into();
        let corpus: PathBuf = corpus.into();
        let name = name.map_or_else(|| file_name(&corpus), str::to_string);
        Self {
            out_dir: out_dir.unwrap_or_else(|| db.parent().map_or_else(PathBuf::new, Path::to_path_buf)),
            corpus_dir: corpus,
            db_path: db,
            name,
            root: None,
            policies: WorkspacePolicies::default(),
            passes_out: None,
            actor: None,
            created_at: "1970-01-01T00:00:00Z".into(),
            read_only: false,
            clock: Arc::new(SystemClock),
        }
    }

    /// The environment behaviour of the reference, with the variables passed in: `TKS_CORPUS` (relative to `root`, default
    /// `corpus`), `TKS_DB` (file under `root/out`, default `tks.db`), `TKS_AUTO=0`, `TKS_DERIVE=0`,
    /// `TKS_LEASES=on`, `TKS_PASSES_OUT`, `TKS_ACTOR` (the `TKS_SOURCES*` variables are ignored since SP-3).
    /// `policies.threads.status_lines` comes from `root/workspace.json` when it exists (simp-f SIF-2), not from the environment.
    pub fn from_env(root: &Path, env: &BTreeMap<String, String>) -> Result<Self> {
        let get = |k: &str| env.get(k).map(String::as_str);
        let corpus = root.join(get("TKS_CORPUS").unwrap_or("corpus"));
        let out = root.join("out");
        let db = out.join(get("TKS_DB").unwrap_or("tks.db"));
        let mut pol = WorkspacePolicies::default();
        pol.auto_promotion.enabled = get("TKS_AUTO").unwrap_or("1") != "0";
        pol.derive = get("TKS_DERIVE").unwrap_or("1").trim() != "0";
        if get("TKS_LEASES")
            .unwrap_or("off")
            .trim()
            .eq_ignore_ascii_case("on")
        {
            pol.leases = "on".into();
        }
        let mut ws = Self::at(db, corpus.clone(), Some(out), Some(&file_name(&corpus)));
        ws.policies = pol;
        ws.passes_out = get("TKS_PASSES_OUT").filter(|s| !s.is_empty()).map(PathBuf::from);
        ws.actor = get("TKS_ACTOR").filter(|s| !s.is_empty()).map(str::to_string);
        ws.policies.owner = get("TKS_OWNER")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        ws.policies.derive_rule_version = get("TKS_DERIVE_RULE_VERSION").and_then(|v| v.trim().parse().ok());
        ws.policies.passes = crate::policies::passes_from_env(get)
            .map_err(|f| Error::new(ErrorCode::InvalidRequest, f.message))?;
        ws.policies.promote_gate = get("TKS_PROMOTE_GATE").unwrap_or("1").trim() != "0";
        // simp-f SIF-2 (critic3 C3-16): `policies.threads.status_lines` is the one setting; the `tks passes` binary reads it from
        // `root/workspace.json`, the file the daily opens (it was the variable `TKS_STATUS_LINES`, WX-5)
        ws.policies.status_lines = status_lines_at(root)?;
        Ok(ws)
    }

    /// Create `root/workspace.json` with the standard layout (`root/corpus`, `root/out/tks.db`) and its directories. `seed` (a
    /// `seed.json` object) and an empty `manifest.json` are written when the files do not exist; existing files are kept.
    pub fn create(
        root: &Path,
        name: Option<&str>,
        policies: Option<WorkspacePolicies>,
        clock: Option<Arc<dyn Clock>>,
        exist_ok: bool,
        seed: Option<&Value>,
    ) -> Result<Self> {
        if root.join(MANIFEST).exists() && !exist_ok {
            return Err(Error::new(
                ErrorCode::WorkspaceExists,
                "workspace.json already exists",
            ));
        }
        let clk: Arc<dyn Clock> = clock.unwrap_or_else(|| Arc::new(SystemClock));
        let mut ws = Self::at(
            root.join("out").join("tks.db"),
            root.join("corpus"),
            Some(root.join("out")),
            None,
        );
        ws.name = name.map_or_else(
            || {
                if file_name(root).is_empty() {
                    "workspace".to_string()
                } else {
                    file_name(root)
                }
            },
            str::to_string,
        );
        ws.root = Some(root.to_path_buf());
        ws.policies = policies.unwrap_or_default();
        ws.created_at = iso(clk.now_epoch());
        ws.clock = clk;
        ws.ensure_dirs()?;
        for (fname, content) in [
            // `seed or {}`: a falsy seed is `{}`
            (
                "seed.json",
                seed.filter(|v| tks_core::pyval::truthy(v))
                    .cloned()
                    .unwrap_or_else(|| json!({})),
            ),
            ("manifest.json", json!({})),
        ] {
            let f = ws.corpus_dir.join(fname);
            if !f.exists() {
                // `json.dumps(content, indent=2)`: the seed's own key order (CJ-5), not sorted
                std::fs::write(&f, tks_core::pyval::py_dumps(&content, Some(2), true))
                    .map_err(|e| io_err("write", &e))?;
            }
        }
        ws.write_manifest()?;
        Ok(ws)
    }

    /// Open `root/workspace.json`.
    pub fn open(root: &Path, read_only: bool, clock: Option<Arc<dyn Clock>>) -> Result<Self> {
        let mf = root.join(MANIFEST);
        let text = std::fs::read_to_string(&mf).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Error::new(ErrorCode::NotFound, "no workspace manifest")
            } else {
                io_err("read manifest", &e)
            }
        })?;
        let d: Value = tks_core::json::parse_str(&text).map_err(|e| {
            Error::new(
                ErrorCode::InvalidRequest,
                format!("workspace.json is not JSON: {e}"),
            )
        })?;
        let bad = |what: &str| Error::new(ErrorCode::InvalidRequest, format!("workspace.json: {what}"));
        let loc = d.get("location").ok_or_else(|| bad("no location"))?;
        if loc.get("backend").and_then(Value::as_str) != Some("sqlite") {
            return Err(Error::new(
                ErrorCode::UnsupportedBackend,
                "only the sqlite backend is available",
            ));
        }
        let poc = match d.get("poc") {
            None | Some(Value::Null) => json!({}),
            Some(p @ Value::Object(_)) => p.clone(),
            Some(_) => return Err(bad("poc must be an object")),
        };
        // D31: a layout key is text or absent (a number was read as the default here and as its digits by `tks pull`)
        let text_of = |k: &str| -> Result<Option<&str>> {
            match poc.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(s)) => Ok(Some(s.as_str())),
                Some(_) => Err(bad(&format!("poc.{k} must be text"))),
            }
        };
        let (corpus_rel, out_rel, passes_rel) = (
            text_of("corpus_dir")?,
            text_of("out_dir")?,
            text_of("passes_out")?,
        );
        // `.` components dropped (CX-1: `corpus_dir = "."` printed `<ws>/./manifest.json`); `..` is kept (it may cross a symlink)
        let rel = |v: Option<&str>, default: &str| -> PathBuf {
            root.join(v.unwrap_or(default))
                .components()
                .filter(|c| !matches!(c, std::path::Component::CurDir))
                .collect()
        };
        let mut ws = Self::at(
            root.join(
                loc.get("path")
                    .and_then(Value::as_str)
                    .ok_or_else(|| bad("no location.path"))?,
            ),
            rel(corpus_rel, "corpus"),
            Some(rel(out_rel, "out")),
            Some(
                d.get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| bad("no name"))?,
            ),
        );
        ws.root = Some(root.to_path_buf());
        ws.policies = WorkspacePolicies::from_value(d.get("policies")).map_err(|f| bad(&f.message))?;
        ws.passes_out = passes_rel.map(|p| root.join(p));
        ws.created_at = d
            .get("created_at")
            .and_then(Value::as_str)
            .ok_or_else(|| bad("no created_at"))?
            .to_string();
        // D31: `read_only` is a boolean (a text `"true"` read as false here)
        let stored_read_only = match d.get("read_only") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(bad("read_only must be a boolean")),
        };
        ws.read_only = read_only || stored_read_only;
        if let Some(c) = clock {
            ws.clock = c;
        }
        Ok(ws)
    }

    // -- derived locations --------------------------------------------------------------------------
    #[must_use]
    pub fn registry_log(&self) -> PathBuf {
        self.corpus_dir.join("registry_log.jsonl")
    }

    #[must_use]
    pub fn manifest_path(&self) -> PathBuf {
        self.corpus_dir.join("manifest.json")
    }

    /// `out/<corpus>`: prompts, responses, `c_responses`, `extractions.json`, the commitment corrections sidecar, ...
    ///
    /// FR-1: when the corpus directory IS the workspace directory (`poc.corpus_dir = "."`, as live), its name is only where the
    /// directory happens to be, so a copy under another name would read the empty `out/<copy name>/` (and plan corrections against an
    /// empty sidecar, silently). The workspace's own identity is its `workspace.json` `name`: when `out/<name>/` exists it is the
    /// corpus output. A standard layout (`corpus/` under the workspace) and a workspace whose name matches its directory are unchanged.
    #[must_use]
    pub fn corpus_out(&self) -> PathBuf {
        let by_dir = self.out_dir.join(dir_name(&self.corpus_dir));
        if let Some(own) = self.identity_out()
            && own != by_dir
            && own.is_dir()
        {
            return own;
        }
        by_dir
    }

    /// `out/<name>` when the corpus directory is the workspace directory and the workspace has a name (FR-1), else `None`.
    #[must_use]
    pub fn identity_out(&self) -> Option<PathBuf> {
        let root = self.root.as_ref()?;
        // CA-1: `--workspace .` drops the `.` and leaves an EMPTY corpus directory, which `canonicalize` refuses: it is `.`
        let same = |a: &Path, b: &Path| a == b || (canonical(a).is_some() && canonical(a) == canonical(b));
        let name = self.name.trim();
        if name.is_empty()
            || name.contains(['/', '\\'])
            || name == "."
            || name == ".."
            || !same(&self.corpus_dir, root)
        {
            return None;
        }
        Some(self.out_dir.join(name))
    }

    /// FR-1: the corpus output directory named after the corpus directory, when it differs from [`Self::corpus_out`] (a renamed or
    /// copied workspace); `None` when they agree.
    #[must_use]
    pub fn corpus_out_by_dir(&self) -> Option<PathBuf> {
        let by_dir = self.out_dir.join(dir_name(&self.corpus_dir));
        (by_dir != self.corpus_out()).then_some(by_dir)
    }

    /// Where `passes/<doc>/` state lives (`passes_out` replaces `corpus_out`).
    #[must_use]
    pub fn passes_base(&self) -> PathBuf {
        self.passes_out.clone().unwrap_or_else(|| self.corpus_out())
    }

    #[must_use]
    pub fn lock_path(&self) -> PathBuf {
        self.out_dir.join(LOCK_NAME)
    }

    // -- time -----------------------------------------------------------------------------------------
    #[must_use]
    pub fn now_epoch(&self) -> i64 {
        self.clock.now_epoch()
    }

    #[must_use]
    pub fn now_iso(&self) -> String {
        iso(self.clock.now_epoch())
    }

    /// The user's local day by the workspace clock (DY-2, `tks_dates::tz::local_day`): the default `as_of` / `today` of every read.
    #[must_use]
    pub fn today(&self) -> String {
        tks_dates::tz::local_day(self.clock.now_epoch())
    }

    // -- copies -------------------------------------------------------------------------------------------
    #[must_use]
    pub fn with_policies(&self, policies: WorkspacePolicies) -> Self {
        Self {
            policies,
            ..self.clone()
        }
    }

    #[must_use]
    pub fn with_clock(&self, clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            ..self.clone()
        }
    }

    // -- manifest -------------------------------------------------------------------------------------------
    /// `ws_` + 16 hex: sha256 of the canonical JSON of `["workspace", name, created_at]`; stable across moves of the directory.
    #[must_use]
    pub fn workspace_id(&self) -> String {
        format!(
            "ws_{}",
            &sha256_hex(canon(&json!(["workspace", self.name, self.created_at])).as_bytes())[..16]
        )
    }

    fn rel(&self, p: &Path) -> String {
        match &self.root {
            Some(r) => p
                .strip_prefix(r)
                .map_or_else(|_| p.display().to_string(), |x| x.display().to_string()),
            None => p.display().to_string(),
        }
    }

    /// The spec `Workspace` object (plus `poc` layout hints), JSON-ready.
    #[must_use]
    pub fn manifest(&self) -> Value {
        let mut poc = Map::new();
        poc.insert("corpus_dir".into(), json!(self.rel(&self.corpus_dir)));
        poc.insert("out_dir".into(), json!(self.rel(&self.out_dir)));
        if let Some(p) = &self.passes_out {
            poc.insert("passes_out".into(), json!(self.rel(p)));
        }
        json!({
            "workspace_id": self.workspace_id(), "name": self.name,
            "location": {"backend": "sqlite", "path": self.rel(&self.db_path)},
            "policies": self.policies.to_value(), "spec_version": SPEC_VERSION,
            "storage_schema_version": STORAGE_SCHEMA_VERSION, "ontology_version": ONTOLOGY_VERSION,
            "created_at": self.created_at, "read_only": self.read_only, "poc": poc,
        })
    }

    /// Write `workspace.json` atomically (`json.dumps(indent=2, sort_keys=True)` + newline).
    pub fn write_manifest(&self) -> Result<PathBuf> {
        let Some(root) = &self.root else {
            return Err(Error::new(
                ErrorCode::InvalidRequest,
                "an environment workspace has no root; use Workspace::create",
            ));
        };
        std::fs::create_dir_all(root).map_err(|e| io_err("create root", &e))?;
        let p = root.join(MANIFEST);
        let tmp = root.join("workspace.json.tmp");
        std::fs::write(
            &tmp,
            format!("{}\n", pyjson::dumps_indent_ascii(&self.manifest(), 2)),
        )
        .map_err(|e| io_err("write manifest", &e))?;
        std::fs::rename(&tmp, &p).map_err(|e| io_err("replace manifest", &e))?;
        Ok(p)
    }

    /// Create the directories the layout needs.
    pub fn ensure_dirs(&self) -> Result<&Self> {
        std::fs::create_dir_all(self.corpus_dir.join("docs")).map_err(|e| io_err("create corpus", &e))?;
        std::fs::create_dir_all(&self.out_dir).map_err(|e| io_err("create out", &e))?;
        Ok(self)
    }

    // -- identity for conformance ---------------------------------------------------------------------------------
    /// sha256 hex of the configuration that decides behaviour, independent of where the directory is. D07: `policies` is the full
    /// manifest form, so a key the policy type does not model (`poc.precheck`, `poc.entities`, any other) changes it too.
    #[must_use]
    pub fn fingerprint(&self) -> String {
        sha256_hex(
            canon(&json!({
                "spec_version": SPEC_VERSION, "ontology_version": ONTOLOGY_VERSION, "storage_schema_version": STORAGE_SCHEMA_VERSION,
                "policies": self.policies.to_value(), "corpus": file_name(&self.corpus_dir), "db": file_name(&self.db_path),
                "passes_out": self.passes_out.is_some(), "sources": [null, null]}))
            .as_bytes(),
        )
    }

    // -- single writer ---------------------------------------------------------------------------------------------
    /// Exclusive advisory file lock (`out_dir/.workspace.lock`): `WORKSPACE_LOCKED` (retryable, retry after 1 s) when another
    /// holder keeps it past `timeout_seconds`. Not reentrant per handle.
    pub fn lock(&self, timeout_seconds: f64, poll_seconds: f64) -> Result<LockGuard> {
        std::fs::create_dir_all(&self.out_dir).map_err(|e| io_err("create out", &e))?;
        let file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .open(self.lock_path())
            .map_err(|e| io_err("open lock", &e))?;
        let deadline = Instant::now() + Duration::from_secs_f64(timeout_seconds.max(0.0));
        loop {
            match file.try_lock() {
                Ok(()) => {
                    // a holder that was killed (no drop) left its record: it is not this holder
                    let _ = file.set_len(0);
                    return Ok(LockGuard {
                        file,
                        recorded: false,
                    });
                }
                Err(std::fs::TryLockError::WouldBlock) => {
                    if Instant::now() >= deadline {
                        let mut e = Error::new(
                            ErrorCode::WorkspaceLocked,
                            "workspace is locked by another process",
                        );
                        e.retry_after_seconds = Some(1);
                        return Err(e);
                    }
                    std::thread::sleep(Duration::from_secs_f64(poll_seconds.max(0.001)));
                }
                Err(std::fs::TryLockError::Error(e)) => return Err(io_err("lock", &e)),
            }
        }
    }

    /// The holder a live process recorded ([`LockGuard::record_holder`]) while it holds the lock now, else `None` (the lock is free,
    /// or held by a process that recorded nothing, such as a maintenance command, or the recorded process is gone). Never waits and
    /// never keeps the lock.
    #[must_use]
    pub fn lock_holder(&self) -> Option<Value> {
        let file = OpenOptions::new().read(true).open(self.lock_path()).ok()?;
        match file.try_lock() {
            Ok(()) => {
                let _ = file.unlock();
                return None;
            }
            Err(std::fs::TryLockError::WouldBlock) => {}
            Err(std::fs::TryLockError::Error(_)) => return None,
        }
        let text = std::fs::read_to_string(self.lock_path()).ok()?;
        let v = tks_core::json::parse_str(&text).ok().filter(Value::is_object)?;
        let pid = v.get("pid").and_then(Value::as_u64)?;
        Path::new(&format!("/proc/{pid}")).exists().then_some(v)
    }

    // -- stores ---------------------------------------------------------------------------------------------------------
    /// Open the database of this workspace WITHOUT replaying the registry (the engine's `open_store` seeds).
    pub fn open_store_raw(&self, readonly: bool) -> Result<SqliteStore> {
        if readonly {
            let st = SqliteStore::open(&self.db_path, OpenMode::ReadOnly, &self.now_iso())?;
            st.set_clock(self.store_clock());
            st.set_actor(self.actor.clone());
            return Ok(st);
        }
        std::fs::create_dir_all(&self.out_dir).map_err(|e| io_err("create out", &e))?;
        let st = SqliteStore::open(&self.db_path, OpenMode::ReadWrite, &self.now_iso())?;
        st.set_clock(self.store_clock());
        st.set_actor(self.actor.clone());
        Ok(st)
    }

    /// The workspace clock as a store clock (`Store::now_iso` is `created_at` / `decided_at` metadata, never part of an id).
    #[must_use]
    pub fn store_clock(&self) -> tks_store::ClockFn {
        let c = self.clock.clone();
        std::sync::Arc::new(move || c.now_epoch())
    }
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// CA-1: the name of the directory `p` names. A path whose last component is a name keeps it (every absolute invocation is
/// unchanged); a path without one (`""` from `--workspace .` once its `.` is dropped, `..`, `sub/..`) is resolved against the current
/// directory and its `.` / `..` components folded, so `cd <ws> && tks --workspace . ...` writes `out/<ws name>/cache`, as the absolute
/// path does, instead of `out/cache` (vr-data D6: 144.7 MB in every backup).
fn dir_name(p: &Path) -> String {
    let direct = file_name(p);
    if direct.is_empty() {
        canonical(p)
            .or_else(|| lexical_absolute(p))
            .as_deref()
            .map(file_name)
            .unwrap_or_default()
    } else {
        direct
    }
}

/// `p.canonicalize()`, with the empty path read as `.` (the current directory).
fn canonical(p: &Path) -> Option<PathBuf> {
    if p.as_os_str().is_empty() {
        Path::new(".").canonicalize().ok()
    } else {
        p.canonicalize().ok()
    }
}

/// `p` made absolute against the current directory with `.` and `..` folded by text (for a path that does not exist yet); `None`
/// when the current directory cannot be read.
fn lexical_absolute(p: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let full = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(p)
    };
    let mut out = PathBuf::new();
    for c in full.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    Some(out)
}
