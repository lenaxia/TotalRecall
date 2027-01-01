//! The deterministic half of the unattended daily ingest (docs/sop/daily.md). An agent runs it step by
//! step: this does the locking, the backups, the fetching, the bookkeeping, the closing run and the digest; the agent decides which
//! candidate is worth a document and answers the model prompts (`tks agent next / answer`).
//!
//! ```text
//! tks daily [--workspace W] [--config C] [--run-root R] [--run ID] [--backup-dest D] [--keep N] [--review-dir D] [--pull-lock-wait S]
//!           [--mcp-cmd CMD]
//!   begin [--max-items 15] [--lock-max-age-hours 3] | candidates --source S [--since X] [--until Y (slack)] [--max-items N] | take --source S --key K...
//!   drop --source S --key K --reason R | make --source S --meta M [--body-html F|--body-text F] | source --source S --status ok|skipped|error
//!   add | pending | finish [--no-recall-check] | digest | abort --reason R
//! ```
//! One run at a time (`<workspace>/out/.daily.lock`, created exclusively under the guard `out/.daily.lock.guard`; the steps, `tks agent
//! next` / `answer` under the run's answerer ids and `tks agent drain --daily-run` keep it fresh; a lock untouched for
//! `--lock-max-age-hours` is presumed dead and taken over by one `begin`, and its run resumed with the same answerer ids, so `next --as`
//! gets the dead session's leases back); writes wait for
//! the pull SOP's `out/.pull.lock`; marks move only at `finish`, only for sources handled completely; a run log per run (ids and counts).
//!
//! Boundaries: fetching, `make_doc`, `known_ids` and the agent steps are this binary (the agent steps run as `tks agent ...` child
//! processes, as the reference runs `python3 -m tks_agent`); the workspace check and the backups are `tks-backup` in process (`tks check`,
//! `tks backup`), the digest's asks and slips are `commitments.asks` / `facts.history` through the agent's Level-1 client; the recall check talks
//! MCP to `tks mcp --read-only` (or `--mcp-cmd`).

use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use tks_core::CollectBTree;
use tks_core::SortDyn;
use tks_pull::make_doc::{self, iso_of, utc_now_iso, write_private};
use tks_pull::pyjson::{py_str, str_or_empty, truthy};
use tks_pull::state as pull_state;

use crate::config::expand_user;

const FINAL: [&str; 5] = ["written", "skipped", "excluded", "not_addressed", "dropped"];
const DIGEST_MAX_LINES: usize = 15;
pub const EXIT_OK: u8 = 0;
pub const EXIT_REFUSED: u8 = 2;
pub const EXIT_LOCKED: u8 = 3;

/// The sources of the workspace's `config/pull_sources.json` (`tks_pull::sources`), with the file's value.
fn load_specs(ws: &Path) -> R<(Value, Vec<tks_pull::sources::Source>)> {
    let cfgdir = ws.join("config");
    let src =
        tks_pull::fetch::load_sources(&cfgdir).map_err(|e| DailyError::Refused(format!("refused: {e}")))?;
    let specs = tks_pull::sources::sources(&src).map_err(|e| DailyError::Refused(format!("refused: {e}")))?;
    Ok((src, specs))
}

/// The source names of a run: fixed at `begin` (`source_names`), so every step of one run sees one set of sources.
fn run_source_names(state: &Value) -> Option<Vec<String>> {
    state
        .get("source_names")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(py_str).collect())
}

/// A refusal (exit 2) or a live lock (exit 3).
#[derive(Debug, Clone)]
pub enum DailyError {
    Refused(String),
    Locked(String),
}

type R<T> = Result<T, DailyError>;

fn refused<T>(m: impl Into<String>) -> R<T> {
    Err(DailyError::Refused(m.into()))
}

use tks_backup::now_secs;

/// D15: the one reader of a candidate's `last` lives beside the adapter client that checks it (`tks_pull::chatkey::to_utc_iso`);
/// the daily run compares and orders `last` values only in its form.
pub use tks_pull::chatkey::to_utc_iso;

fn parse_iso_z(s: &str) -> Option<i64> {
    let c: Vec<char> = s.chars().collect();
    if c.len() != 20 || c[19] != 'Z' {
        return None;
    }
    to_utc_iso(s).and_then(|_| {
        let n = |a: usize, b: usize| c[a..b].iter().collect::<String>().parse::<i64>().ok();
        tks_pull::tz::civil_secs(n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?)
    })
}

fn dumps_sorted_indent(v: &Value) -> String {
    tks_core::pyjson::Dumps::default().indent(1).sorted(true).dumps(v)
}

// ------------------------------------------------------------------ the run
/// One run directory: `state.json`, `run.log`, `tmp/`.
#[derive(Debug)]
pub struct Run {
    pub dir: PathBuf,
    pub state: Value,
    /// `state.json` as this process last read or wrote it: [`Run::save`] applies the changes since then onto the file (DY-1).
    base: Value,
}

impl Run {
    #[must_use]
    pub fn open(dir: &Path) -> Self {
        let state = read_state(&dir.join("state.json"));
        Self {
            dir: dir.to_path_buf(),
            base: state.clone(),
            state,
        }
    }

    fn tmp(&self) -> PathBuf {
        self.dir.join("tmp")
    }

    fn log_path(&self) -> PathBuf {
        self.dir.join("run.log")
    }

    /// Read-modify-write under `state.json.lock` (DY-1): a `take` or `add` running beside another one keeps both sides' items.
    fn save(&mut self) -> R<()> {
        let merged = crate::statefile::save_merged(
            &self.dir.join("state.json"),
            &self.base,
            &self.state,
            read_state,
            |p, v| write_private(p, &(dumps_sorted_indent(v) + "\n")),
        )
        .map_err(|e| DailyError::Refused(e.to_string()))?;
        self.state = merged;
        self.base = self.state.clone();
        Ok(())
    }

    fn log(&self, event: &str, kw: &[(&str, Value)]) {
        self.log_map(
            event,
            kw.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect(),
        );
    }

    fn log_map(&self, event: &str, kw: Map<String, Value>) {
        let mut rec = Map::new();
        rec.insert("at".into(), json!(utc_now_iso()));
        rec.insert("event".into(), json!(event));
        rec.extend(kw);
        let line = tks_core::pyjson::Dumps::default()
            .sorted(true)
            .dumps(&Value::Object(rec));
        let _ = make_doc::append_private(&self.log_path(), &format!("{line}\n"));
    }

    fn source(&mut self, name: &str) -> R<&mut Map<String, Value>> {
        let known = run_source_names(&self.state).map_or_else(
            || tks_pull::sources::valid_name(name),
            |n| n.iter().any(|x| x == name),
        );
        if !known {
            return refused(format!(
                "unknown source {name:?} (allowed: {})",
                run_source_names(&self.state).unwrap_or_default().join(", ")
            ));
        }
        let srcs = obj_entry(&mut self.state, "sources");
        let e = srcs
            .entry(name.to_string())
            .or_insert_with(|| json!({"status": "open", "candidates": [], "truncated": false}));
        e.as_object_mut()
            .ok_or_else(|| DailyError::Refused("bad source state".into()))
    }

    fn items(&mut self) -> &mut Map<String, Value> {
        obj_entry(&mut self.state, "items")
    }

    fn items_ref(&self) -> Map<String, Value> {
        self.state
            .get("items")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    }

    fn id(&self) -> String {
        str_or_empty(self.state.get("run_id"))
    }
}

fn read_state(path: &Path) -> Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| tks_core::json::parse_str(&t).ok())
        .unwrap_or_else(|| json!({}))
}

fn obj_entry<'a>(v: &'a mut Value, k: &str) -> &'a mut Map<String, Value> {
    if !v.is_object() {
        *v = json!({});
    }
    let Value::Object(m) = v else {
        unreachable!("made an object above")
    };
    let e = m.entry(k.to_string()).or_insert_with(|| json!({}));
    if !e.is_object() {
        *e = json!({});
    }
    let Value::Object(inner) = e else {
        unreachable!("made an object above")
    };
    inner
}

fn runs(run_root: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(run_root)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with('2'))
                        && p.join("state.json").exists()
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key_dyn(|p| {
        crate::digest::run_order(
            &p.file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
        )
    });
    v
}

/// D42 (digest-review): the id of a new run started at `stamp`: the stamp, or `<stamp>-2`, `-3`, ... when a run of that second
/// already exists under `run_root` (a second `begin` under a pinned clock, or two runs in one second), so the new run never collides
/// with a finished one (which made `begin` fail and `finish` answer the earlier run's digest again).
fn new_run_id(run_root: &Path, stamp: &str) -> String {
    if !run_root.join(stamp).exists() {
        return stamp.to_string();
    }
    (2u32..=u32::MAX)
        .map(|n| format!("{stamp}-{n}"))
        .find(|id| !run_root.join(id).exists())
        .unwrap_or_else(|| stamp.to_string())
}

fn pick_run(run_root: &Path, run_id: Option<&str>) -> R<Run> {
    if let Some(id) = run_id {
        let p = run_root.join(id);
        if !p.join("state.json").exists() {
            return refused(format!("no run {id} under {}", run_root.display()));
        }
        return Ok(Run::open(&p));
    }
    runs(run_root).last().map(|p| Run::open(p)).ok_or_else(|| {
        DailyError::Refused(format!(
            "no run under {}: start one with `begin`",
            run_root.display()
        ))
    })
}

// ------------------------------------------------------------------ locks
// The run lock `out/.daily.lock` names the run that holds it (`run_id`, pid, host, time); its modification time is its age. Every
// daily step (`check_lock`), `tks agent next` / `answer` under one of the run's answerer ids and each round of a `drain --daily-run`
// ([`touch_run_lock`]) refresh it; a lock untouched for `--lock-max-age-hours` is presumed dead and the next `begin` takes it over.
//
// D09: every read-decide-write of the lock file happens under the guard `out/.daily.lock.guard`, an exclusive kernel `flock` the
// kernel drops when the holder exits ([`with_run_lock_guard`]): `begin` holds it across scanning the open runs, choosing resume or a
// new run, judging the lock stale, removing it, creating its own and making the new run's directory ([`begin_lock`]), and
// `release_lock` holds it across its check and removal. So two `begin`s that both find a stale lock cannot both hold it: the second
// one to get the guard finds the first one's fresh lock and is `locked`. The guard is held only for those file operations; no other
// lock is taken while it is held, so it composes with the workspace lock `out/.workspace.lock` (taken per step by the backup, the
// post-passes and the fixes, and for its life by a writable `tks serve` / `tks mcp`, which `begin` refuses beside before it touches
// the run lock: [`refuse_beside_a_server`]) and the pull lock `out/.pull.lock` (the writes of `take`, `add` and `finish`).
//
// #5, a documented limit: the run lock names a run, not a session. `check_lock` compares run ids, and a takeover resumes the same run,
// so a session that was presumed dead but is still alive passes `check_lock` beside the session that took the run over; nothing can
// fence it (the daily procedure is a sequence of separate commands with no channel for a fencing token). The protection is that a
// live session never leaves the lock untouched for the takeover age (docs/sop/daily.md rule 5).
fn lock_path(ws: &Path) -> PathBuf {
    ws.join("out").join(".daily.lock")
}

fn guard_path(ws: &Path) -> PathBuf {
    ws.join("out").join(".daily.lock.guard")
}

/// How long a `begin` or a release waits for another one's guard (it is held for a few file operations).
const GUARD_WAIT_S: f64 = 30.0;

fn nodename() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// D09: `f` under the exclusive guard of the run lock (`out/.daily.lock.guard`; released by the kernel on any exit). Not re-entrant:
/// `f` calls only the `_held` functions.
fn with_run_lock_guard<T>(ws: &Path, f: impl FnOnce() -> R<T>) -> R<T> {
    use std::os::unix::fs::OpenOptionsExt;
    let p = guard_path(ws);
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let fh = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .read(true)
        .mode(0o600)
        .open(&p)
        .map_err(|e| DailyError::Refused(format!("{}: {e}", p.display())))?;
    let deadline = Instant::now() + Duration::from_secs_f64(GUARD_WAIT_S);
    loop {
        match fh.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(DailyError::Locked(format!(
                    "{} is held by another begin for more than {GUARD_WAIT_S:.0} s",
                    p.display()
                )));
            }
            Err(std::fs::TryLockError::Error(e)) => return refused(format!("{}: {e}", p.display())),
        }
    }
    let r = f();
    let _ = fh.unlock();
    r
}

/// `take_lock`: create the run lock exclusively, under the guard; -> the stale lock it replaced.
#[cfg(test)]
fn take_lock(ws: &Path, run_id: &str, max_age_h: f64) -> R<Option<Value>> {
    with_run_lock_guard(ws, || take_lock_held(ws, run_id, max_age_h))
}

/// [`take_lock`] with the guard held by the caller.
fn take_lock_held(ws: &Path, run_id: &str, max_age_h: f64) -> R<Option<Value>> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt;
    let p = lock_path(ws);
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let body = tks_core::pyjson::dumps(
        &json!({"run_id": run_id, "pid": std::process::id(), "host": nodename(), "at": utc_now_iso()}),
    );
    let mut stale = None;
    for _ in 0..2 {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&p)
        {
            Ok(mut f) => {
                f.write_all(body.as_bytes())
                    .map_err(|e| DailyError::Refused(e.to_string()))?;
                return Ok(stale);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let old: Value = std::fs::read_to_string(&p)
                    .ok()
                    .and_then(|t| tks_core::json::parse_str(if t.is_empty() { "{}" } else { &t }).ok())
                    .unwrap_or_else(|| json!({}));
                let mtime = std::fs::metadata(&p)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0.0, |d| d.as_secs_f64());
                #[allow(clippy::cast_precision_loss)]
                let age_h = (std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0.0, |d| d.as_secs_f64())
                    - mtime)
                    / 3600.0;
                if age_h < max_age_h {
                    return Err(DailyError::Locked(format!(
                        "run {} holds {} (age {age_h:.1} h < {max_age_h} h)",
                        old.get("run_id").map_or_else(|| "None".into(), py_str),
                        p.display()
                    )));
                }
                let _ = std::fs::remove_file(&p);
                let mut o = old.as_object().cloned().unwrap_or_default();
                o.insert("age_hours".into(), json!((age_h * 100.0).round() / 100.0));
                stale = Some(Value::Object(o));
            }
            Err(e) => return refused(e.to_string()),
        }
    }
    Err(DailyError::Locked(format!("could not take {}", p.display())))
}

/// D09, D10: the guarded half of `begin`: scan the open runs, choose to resume the newest or to start a new run, take the lock (a
/// stale one is taken over) and, for a new run, make its directory, all under the guard. -> (the run to resume, the run id, the
/// stale lock replaced). A failure after the lock is taken releases it before the guard is let go.
fn begin_lock(o: &Opts, lock_max_age: f64) -> R<(Option<Run>, String, Option<Value>)> {
    use std::os::unix::fs::DirBuilderExt;
    with_run_lock_guard(&o.workspace, || {
        let open_runs: Vec<Run> = runs(&o.run_root)
            .iter()
            .map(|p| Run::open(p))
            .filter(|r| r.state.get("status").and_then(Value::as_str) == Some("open"))
            .collect();
        let resume = open_runs.into_iter().last();
        let run_id = resume
            .as_ref()
            .map_or_else(|| new_run_id(&o.run_root, &compact_stamp(now_secs())), Run::id);
        let stale = take_lock_held(&o.workspace, &run_id, lock_max_age)?;
        if resume.is_none() {
            let dir = o.run_root.join(&run_id);
            if let Err(e) = std::fs::DirBuilder::new().mode(0o700).create(&dir) {
                release_lock_held(&o.workspace, &run_id);
                return refused(if e.kind() == std::io::ErrorKind::AlreadyExists {
                    format!("run {run_id} exists (two begins in one second); run begin again")
                } else {
                    format!("{}: {e}", dir.display())
                });
            }
        }
        Ok((resume, run_id, stale))
    })
}

/// D11: refresh the run lock when it names `run_id` (a lock of another run, or none, is left alone; nothing creates one). Called by
/// `tks agent next` / `answer` under one of the run's answerer ids and by each round of `tks agent drain --daily-run <run>`. Not under
/// the guard: when a `begin` took the lock over between the check and the touch, the touch only refreshes that live lock. -> touched.
#[must_use]
pub fn touch_run_lock(ws: &Path, run_id: &str) -> bool {
    let p = lock_path(ws);
    let names = std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| tks_core::json::parse_str(&t).ok())
        .is_some_and(|v: Value| v.get("run_id").and_then(Value::as_str) == Some(run_id));
    names && touch_lock(ws)
}

/// D11: the daily run an answerer id works for: `daily-<run_id>-x` (the extractor) or `daily-<run_id>-r` (the reviewer), the ids
/// `begin` writes into the run's `answerers`, or one of them with a helper number (`daily-<run_id>-x-2`: a sub-agent the run's
/// session starts to answer for it); any other id names no run.
#[must_use]
pub fn run_of_answerer(id: &str) -> Option<&str> {
    let rest = id.strip_prefix("daily-")?;
    let base = rest
        .rsplit_once('-')
        .filter(|(b, n)| {
            !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) && (b.ends_with("-x") || b.ends_with("-r"))
        })
        .map_or(rest, |(b, _)| b);
    let run = base.strip_suffix("-x").or_else(|| base.strip_suffix("-r"))?;
    (!run.is_empty()).then_some(run)
}

fn touch_lock(ws: &Path) -> bool {
    std::fs::OpenOptions::new()
        .append(true)
        .open(lock_path(ws))
        .is_ok_and(|f| f.set_modified(std::time::SystemTime::now()).is_ok())
}

/// Remove the run lock when it names `run_id`, under the guard (so it never removes a lock a `begin` just took over). -> removed.
fn release_lock(ws: &Path, run_id: &str) -> bool {
    with_run_lock_guard(ws, || Ok(release_lock_held(ws, run_id))).unwrap_or(false)
}

/// [`release_lock`] with the guard held by the caller.
fn release_lock_held(ws: &Path, run_id: &str) -> bool {
    let p = lock_path(ws);
    let Some(old) = std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| tks_core::json::parse_str(if t.is_empty() { "{}" } else { &t }).ok())
    else {
        return false;
    };
    if old.get("run_id").and_then(Value::as_str) != Some(run_id) {
        return false;
    }
    std::fs::remove_file(&p).is_ok()
}

fn check_lock(ws: &Path, run: &Run) -> R<()> {
    let p = lock_path(ws);
    let Some(old) = std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| tks_core::json::parse_str(if t.is_empty() { "{}" } else { &t }).ok())
    else {
        return refused(format!(
            "run {} does not hold {}: run `begin` again (it resumes this run)",
            run.id(),
            p.display()
        ));
    };
    if old.get("run_id").and_then(Value::as_str) != Some(run.id().as_str()) {
        return Err(DailyError::Locked(format!(
            "{} is held by run {}, not {}",
            p.display(),
            old.get("run_id").map_or_else(|| "None".into(), py_str),
            run.id()
        )));
    }
    touch_lock(ws);
    Ok(())
}

/// lock-fix: a daily run writes the workspace in process (the backup, the post-passes, the commitment fixes take `out/.workspace.lock`
/// per step), so `begin` refuses at once (`locked`, exit 3) while a writable `tks serve` / `tks mcp` holds that lock for its life,
/// instead of its backup waiting 30 s and its fixes 60 s for a lock that is never released. The run takes no lifetime lock itself:
/// its own steps (and the `tks agent` processes it starts) take the lock one after another, and would wait for the run.
fn refuse_beside_a_server(ws: &Path) -> R<()> {
    let Ok(w) = tks_workspace::Workspace::open(ws, true, None) else {
        return Ok(());
    };
    match w.lock_holder() {
        None => Ok(()),
        Some(h) => Err(DailyError::Locked(format!(
            "WORKSPACE_LOCKED: {} is held by a writable `{}` (pid {}); stop it (or restart it with --read-only) for the daily run",
            w.lock_path().display(),
            h.get("kind").and_then(Value::as_str).unwrap_or("tks"),
            h.get("pid").and_then(Value::as_u64).unwrap_or(0)
        ))),
    }
}

/// The pull SOP's writer lock, waited for up to `wait_s`.
fn with_pull_lock<T>(ws: &Path, wait_s: f64, f: impl FnOnce() -> R<T>) -> R<T> {
    let p = ws.join("out").join(".pull.lock");
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let fh = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .read(true)
        .open(&p)
        .map_err(|e| DailyError::Refused(e.to_string()))?;
    let deadline = Instant::now() + Duration::from_secs_f64(wait_s.max(0.0));
    loop {
        if fh.try_lock().is_ok() {
            break;
        }
        if Instant::now() >= deadline {
            return Err(DailyError::Locked(format!(
                "{} is held by another writer (a manual pull?) for more than {wait_s:.0} s",
                p.display()
            )));
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    let r = f();
    let _ = fh.unlock();
    r
}

// ------------------------------------------------------------------ subprocesses
/// The options of a daily command.
#[derive(Debug, Clone)]
pub struct Opts {
    pub workspace: PathBuf,
    pub config: PathBuf,
    pub run_root: PathBuf,
    pub run: Option<String>,
    pub backup_dest: String,
    pub keep: i64,
    pub review_dir: String,
    pub pull_lock_wait: f64,
    pub mcp_cmd: Option<Vec<String>>,
}

struct Proc {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run_cmd(argv: &[String], cwd: &Path, ok: &[i32], timeout: Option<f64>) -> R<Proc> {
    let mut c = Command::new(&argv[0]);
    c.args(&argv[1..])
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = c
        .spawn()
        .map_err(|e| DailyError::Refused(format!("{}: {e}", argv[0])))?;
    let mut so = child.stdout.take();
    let mut se = child.stderr.take();
    let ro = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(x) = so.as_mut() {
            let _ = std::io::Read::read_to_string(x, &mut s);
        }
        s
    });
    let re = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(x) = se.as_mut() {
            let _ = std::io::Read::read_to_string(x, &mut s);
        }
        s
    });
    let deadline = timeout.map(|t| Instant::now() + Duration::from_secs_f64(t));
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {
                if deadline.is_some_and(|d| Instant::now() >= d) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return refused(format!(
                        "Command '{}' timed out after {} seconds",
                        argv.join(" "),
                        timeout.unwrap_or(0.0)
                    ));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return refused(e.to_string()),
        }
    };
    let (stdout, stderr) = (ro.join().unwrap_or_default(), re.join().unwrap_or_default());
    let code = status.code().unwrap_or(-1);
    if !ok.contains(&code) {
        let src = if stderr.trim().is_empty() {
            &stdout
        } else {
            &stderr
        };
        let lines: Vec<&str> = src.trim().lines().collect();
        let tail = lines[lines.len().saturating_sub(3)..].join(" | ");
        let head: Vec<&str> = argv.iter().skip(1).take(3).map(String::as_str).collect();
        return refused(format!(
            "{} ... exit {code}: {}",
            head.join(" "),
            tks_pull::pystr::head(&tail, 400)
        ));
    }
    Ok(Proc { code, stdout, stderr })
}

impl Opts {
    fn agent(&self, args: &[String], ok: &[i32], timeout: Option<f64>) -> R<Proc> {
        let exe = std::env::current_exe().map_err(|e| DailyError::Refused(e.to_string()))?;
        let mut argv = vec![
            exe.to_string_lossy().to_string(),
            "agent".into(),
            "--config".into(),
            self.config.to_string_lossy().to_string(),
        ];
        argv.extend(args.iter().cloned());
        run_cmd(&argv, &std::env::current_dir().unwrap_or_default(), ok, timeout)
    }

    fn ws(&self) -> String {
        self.workspace.to_string_lossy().to_string()
    }
}

/// The JSON object a tool printed (the whole output, else its last line that parses).
#[must_use]
pub fn last_json(text: &str) -> Option<Value> {
    let t = text.trim();
    if let Ok(v) = tks_core::json::parse_str(t) {
        return Some(v);
    }
    t.lines().rev().find_map(|l| tks_core::json::parse_str(l).ok())
}

fn s(x: &str) -> String {
    x.to_string()
}

// ------------------------------------------------------------------ commands
/// What `begin` prepares before the run exists: the backup, the windows, and the source names and their metadata.
type Prep = (Value, Value, (Vec<String>, Vec<Value>));

fn cmd_begin(o: &Opts, max_items: i64, lock_max_age: f64) -> R<Value> {
    use std::os::unix::fs::DirBuilderExt;
    check_site_for_adapters(&o.workspace)?;
    refuse_beside_a_server(&o.workspace)?;
    let _ = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&o.run_root);
    // D09, D10: resume or new, the stale lock and the new run's directory are decided under the guard; from here on, every failure
    // releases the lock this begin took
    let (resume, run_id, stale) = begin_lock(o, lock_max_age)?;
    if let Some(mut run) = resume {
        let n = run.state.get("resumed").and_then(Value::as_i64).unwrap_or(0) + 1;
        run.state["resumed"] = json!(n);
        run.log("resumed", &[("stale_lock", stale.clone().unwrap_or(Value::Null))]);
        if let Err(e) = run.save() {
            release_lock(&o.workspace, &run_id);
            return Err(e);
        }
        return Ok(
            json!({"run_id": run_id, "run_dir": run.dir.to_string_lossy(), "resumed": true, "windows": run.state["windows"], "answerers": run.state["answerers"],
                         "items": run.items_ref().len(), "docs": run.state.get("docs").cloned().unwrap_or_else(|| json!([]))}),
        );
    }
    let dir = o.run_root.join(&run_id);
    let started = utc_now_iso();
    let prep = (|| -> R<Prep> {
        let (text, code) = tks_backup::check(&o.workspace)
            .map_err(|e| DailyError::Refused(format!("check ... exit 2: error: {e}")))?;
        if code != 0 {
            return refused(format!(
                "check ... exit {code}: {}",
                tks_pull::pystr::head(text.lines().last().unwrap_or(""), 400)
            ));
        }
        let bk = backup_now(o).map_err(|e| DailyError::Refused(format!("backup ... exit 2: error: {e}")))?;
        if bk.get("verify").is_some_and(|v| v["ok"] != true) {
            return refused(format!(
                "backup ... exit 1: the new backup {} did not verify",
                py_str(&bk["backup"])
            ));
        }
        let backup = bk["backup"].clone();
        let (known, dups) =
            pull_state::known_scan(&o.workspace).map_err(|e| DailyError::Refused(e.to_string()))?;
        if !dups.is_empty() {
            eprintln!(
                "warning: {} source id(s) appear in more than one document",
                dups.len()
            );
        }
        write_private(
            &dir.join("known.json"),
            &(dumps_sorted_indent(&Value::Object(known)) + "\n"),
        )
        .map_err(|e| DailyError::Refused(e.to_string()))?;
        let st = pull_state::load(&o.workspace.join("config").join("pull_state.json"))
            .map_err(|e| DailyError::Refused(e.to_string()))?;
        let (_, specs) = load_specs(&o.workspace)?;
        let mut windows = Map::new();
        for spec in &specs {
            let src = spec.name.as_str();
            let last = st["sources"]
                .get(src)
                .and_then(|x| x.get("last_pull"))
                .filter(|v| truthy(v))
                .map(py_str);
            let Some(last) = last else {
                windows.insert(src.into(), Value::Null);
                continue;
            };
            let t = parse_iso_z(&last).ok_or_else(|| {
                DailyError::Refused(format!(
                    "time data {last:?} does not match format '%Y-%m-%dT%H:%M:%SZ'"
                ))
            })? - 86_400;
            windows.insert(
                src.into(),
                json!(if spec.day_window {
                    iso_of(t)[..10].to_string()
                } else {
                    iso_of(t)
                }),
            );
        }
        let names: Vec<String> = specs.iter().map(|s| s.name.clone()).collect();
        let meta: Vec<Value> = specs
            .iter()
            .map(|s| json!({"name": s.name, "prefix": s.prefix(), "label": s.label, "pulled": s.pulled}))
            .collect();
        Ok((backup, Value::Object(windows), (names, meta)))
    })();
    let (backup, windows, (names, source_meta)) = match prep {
        Ok(x) => x,
        Err(e) => {
            release_lock(&o.workspace, &run_id);
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
    };
    let mut run = Run::open(&dir);
    run.state = json!({"run_id": run_id, "status": "open", "started": started, "workspace": o.ws(), "config": o.config.to_string_lossy(),
                       "backup_before": backup, "windows": windows, "max_items": max_items, "items": {}, "docs": crate::redo::pending_docs(&o.workspace), "sources": {},
                       "answerers": {"extractor": format!("daily-{run_id}-x"), "reviewer": format!("daily-{run_id}-r")}, "resumed": 0,
                       "source_names": names, "source_meta": source_meta});
    if let Err(e) = run.save() {
        release_lock(&o.workspace, &run_id);
        let _ = std::fs::remove_dir_all(&dir);
        return Err(e);
    }
    run.log(
        "begin",
        &[
            ("backup", backup.clone()),
            ("windows", windows.clone()),
            ("stale_lock", stale.unwrap_or(Value::Null)),
        ],
    );
    Ok(
        json!({"run_id": run_id, "run_dir": dir.to_string_lossy(), "resumed": false, "windows": windows, "answerers": run.state["answerers"], "backup": backup}),
    )
}

/// `backup_workspace.py backup --workspace W --dest D --keep N --verify`, in process.
fn backup_now(o: &Opts) -> Result<Value, tks_backup::BackupError> {
    let bo = tks_backup::BackupOptions {
        keep: o.keep,
        verify: true,
        ..tks_backup::BackupOptions::default()
    };
    tks_backup::backup(&o.workspace, &expand_user(&o.backup_dest), &bo)
}

/// `%Y%m%dT%H%M%SZ` of a Unix time.
#[must_use]
pub fn compact_stamp(secs: i64) -> String {
    iso_of(secs).replace(['-', ':'], "")
}

/// The outcomes of a candidate the agent (or the pull rules) decided on: an earlier run that ended so needs no second look while the
/// candidate is unchanged (`written` only when its document was added without an error).
const DECIDED: [&str; 5] = ["dropped", "excluded", "not_addressed", "skipped", "written"];

/// How many of the newest earlier runs [`decided_before`] reads.
const DECIDED_RUNS: usize = 60;

/// `{key: last}` of the candidates of `src` that one of the newest earlier runs under the run root listed and decided ([`DECIDED`]),
/// with the `last` (UTC) they were listed with; a later decision of the same key wins.
/// A `written` candidate whose add failed is offered again.
fn decided_before(o: &Opts, run: &Run, src: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let all = runs(&o.run_root);
    for dir in all
        .iter()
        .rev()
        .take(DECIDED_RUNS)
        .rev()
        .filter(|d| **d != run.dir)
    {
        let st = Run::open(dir).state;
        let lasts: BTreeMap<String, String> = st["sources"][src]["candidates"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| {
                Some((
                    str_or_empty(c.get("key")),
                    to_utc_iso(&str_or_empty(c.get("last")))?,
                ))
            })
            .collect_btree();
        for (k, v) in st.get("items").and_then(Value::as_object).into_iter().flatten() {
            if v.get("source").and_then(Value::as_str) == Some(src)
                && DECIDED.contains(&str_or_empty(v.get("outcome")).as_str())
                && !v.get("add_error").is_some_and(truthy)
                && !rejudged(v)
                && let Some(l) = lasts.get(k)
            {
                out.insert(k.clone(), l.clone());
            }
        }
    }
    out
}

/// D47: a `dropped` decision the automation rule makes (an automation reason, [`tks_pull::automation::is_automation_reason`]) under
/// another rule version than the current [`tks_pull::automation::RULE`] (or none: every drop before D47) is made again: the item is
/// offered again, and `take` / `drop` judge it by the current rule. `written`, `excluded`, `not_addressed`, `skipped` and every other
/// drop stay decided.
fn rejudged(v: &Value) -> bool {
    v.get("outcome").and_then(Value::as_str) == Some("dropped")
        && tks_pull::automation::is_automation_reason(&str_or_empty(v.get("reason")))
        && v.get("rule").and_then(Value::as_str) != Some(tks_pull::automation::RULE)
}

/// D47: how far back [`reoffer_since`] opens a window.
const REOFFER_DAYS: i64 = 30;

/// D47: the oldest `last` of the candidates of `src` the earlier runs dropped under an older automation rule ([`rejudged`]), when it
/// is before the window start `since` (and at most [`REOFFER_DAYS`] before it); the run lists from there, once: the judged items are
/// then decided under the current rule.
fn reoffer_since(o: &Opts, run: &Run, src: &str, since: &str) -> Option<String> {
    let start = tks_pull::chatkey::secs_of_iso(since)
        .or_else(|| tks_pull::chatkey::secs_of_iso(&format!("{since}T00:00:00Z")))?;
    let floor = start - REOFFER_DAYS * 86_400;
    let mut oldest: Option<i64> = None;
    let all = runs(&o.run_root);
    for dir in all.iter().rev().take(DECIDED_RUNS).filter(|d| **d != run.dir) {
        let st = Run::open(dir).state;
        let lasts: BTreeMap<String, String> = st["sources"][src]["candidates"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| {
                Some((
                    str_or_empty(c.get("key")),
                    to_utc_iso(&str_or_empty(c.get("last")))?,
                ))
            })
            .collect_btree();
        for (k, v) in st.get("items").and_then(Value::as_object).into_iter().flatten() {
            if v.get("source").and_then(Value::as_str) == Some(src)
                && rejudged(v)
                && let Some(t) = lasts.get(k).and_then(|l| tks_pull::chatkey::secs_of_iso(l))
                && t < start
            {
                oldest = Some(oldest.map_or(t.max(floor), |x: i64| x.min(t.max(floor))));
            }
        }
    }
    let t = oldest?;
    let iso = iso_of(t);
    Some(if since.len() == 10 {
        iso[..10].to_string()
    } else {
        iso
    })
}

/// LV-3: take out of a listing the candidates an earlier run already decided and that are unchanged since (same `last`: a new
/// message or comment is a new `last` and is offered again), counted as `dropped.decided_before`, then apply the per-run limit
/// (`over_limit`, `truncated`). Without it the window's one-day overlap re-offered every candidate the previous run had dropped,
/// and a day with more of them than the limit kept the source's mark from ever moving.
///
/// PW-1 (pull watermarks): the listing stays `truncated` when the adapter cut it (`truncated` of its summary) whatever the limit did,
/// and `listed_last` is the newest `last` the mark may move to when the listing was cut: the newest listed `last` older than every
/// candidate the limit cut (all of them when only the adapter cut), so a window full of already-decided items moves the mark.
fn drop_decided(out: &mut Value, decided: &BTreeMap<String, String>, limit: usize) {
    let mut cands = out["candidates"].as_array().cloned().unwrap_or_default();
    let adapter_truncated = out.get("truncated").is_some_and(truthy);
    let listed: Vec<String> = cands
        .iter()
        .filter_map(|c| to_utc_iso(&str_or_empty(c.get("last"))))
        .collect();
    let n0 = cands.len();
    cands.retain(|c| {
        let last = to_utc_iso(&str_or_empty(c.get("last")));
        !(last.is_some() && decided.get(&str_or_empty(c.get("key"))) == last.as_ref())
    });
    let gone = n0 - cands.len();
    let mut over = 0;
    let mut cut_from: Option<String> = None;
    if limit > 0 && cands.len() > limit {
        over = cands.len() - limit;
        cut_from = cands[limit..]
            .iter()
            .filter_map(|c| to_utc_iso(&str_or_empty(c.get("last"))))
            .min();
        cands.truncate(limit);
    }
    let bound = listed
        .into_iter()
        .filter(|l| cut_from.as_ref().is_none_or(|c| l < c))
        .max();
    let dropped = obj_entry(out, "dropped");
    if gone > 0 {
        dropped.insert("decided_before".into(), json!(gone));
    }
    if over > 0 {
        dropped.insert("over_limit".into(), json!(over));
    }
    out["candidates"] = json!(cands);
    out["truncated"] = json!(adapter_truncated || over > 0);
    out["listed_last"] = bound.map_or(Value::Null, Value::from);
}

fn cmd_candidates(
    o: &Opts,
    run: &mut Run,
    src_name: &str,
    since: Option<&str>,
    until: Option<&str>,
    max_items: Option<i64>,
) -> R<Value> {
    let (src, specs) = load_specs(&o.workspace)?;
    let spec = tks_pull::sources::find(&specs, src_name)
        .map_err(|e| DailyError::Refused(format!("candidates: {e}")))?;
    let adapter = match &spec.adapter {
        tks_pull::sources::AdapterKind::Command(a) => Some(a),
        tks_pull::sources::AdapterKind::DropFolder => None,
    };
    let caps = match adapter {
        Some(a) => {
            let h = a
                .hello(&o.workspace.join("config"))
                .map_err(|e| DailyError::Refused(format!("refused: {e}")))?;
            Some(
                h.caps_for(src_name, &spec.kind)
                    .map_err(|e| DailyError::Refused(format!("refused: {e}")))?
                    .clone(),
            )
        }
        None => None,
    };
    let per_channel = caps.as_ref().is_some_and(|c| c.per_channel);
    // SL-9: `--until` bounds a listing that takes it (a per-channel chat source), so a backfill runs in windows oldest first
    let until = match until {
        Some(_) if !caps.as_ref().is_some_and(|c| c.until) => {
            return refused(format!(
                "--until applies to a source whose adapter takes it, not {src_name}"
            ));
        }
        Some(u) => Some(
            tks_pull::chatkey::secs_of_iso(u)
                .map(|_| u.to_string())
                .ok_or_else(|| DailyError::Refused(format!("--until {u:?} is not an ISO time")))?,
        ),
        None => None,
    };
    // D17 (ADP-13): an owner's `--since` is checked before it reaches any adapter, as `--until` is
    if let Some(s) = since {
        tks_pull::fetched::check_since(s).map_err(DailyError::Refused)?;
    }
    let win = run.state["windows"]
        .get(src_name)
        .filter(|v| truthy(v))
        .map(py_str);
    // a source never pulled starts where the owner says (`--since`); the refusal names that option, so it must be enough (SL-8)
    let Some(win) = win.or_else(|| since.map(str::to_string)) else {
        return refused(format!(
            "{src_name}: never pulled (config/pull_state.json); ask the owner for a start date and pass --since"
        ));
    };
    let limit = max_items
        .filter(|x| *x != 0)
        .or_else(|| run.state.get("max_items").and_then(Value::as_i64))
        .unwrap_or(0);
    let cfgdir = o.workspace.join("config");
    let rules = make_doc::load_config(&cfgdir).map_err(|e| DailyError::Refused(format!("refused: {e}")))?;
    let known_file = run.dir.join("known.json");
    let known: Value = std::fs::read_to_string(&known_file)
        .ok()
        .and_then(|t| tks_core::json::parse_str(&t).ok())
        .unwrap_or_else(|| json!({}));
    let lim = usize::try_from(limit).unwrap_or(0);
    // listed without the limit: the candidates an earlier run decided are taken out before the limit applies (LV-3)
    let explicit_since = since.is_some();
    let mut since = since.map_or(win, str::to_string);
    // D47: an item an earlier run dropped as automation under an older rule is offered again: the window opens back to the oldest
    // such item (at most REOFFER_DAYS before the window), so an item whose `last` never changed is listed again
    if !explicit_since && let Some(r) = reoffer_since(o, run, src_name, &since) {
        since = r;
    }
    let since = if spec.day_window {
        tks_pull::pystr::head(&since, 10)
    } else {
        since
    };
    // PW-2: the adapter is told which items earlier runs decided ({key: last}), so it can leave them out before its own caps
    let decided = decided_before(o, run, src_name);
    let decided_file = run.dir.join(format!("decided-{src_name}.json"));
    write_private(&decided_file, &tks_core::pyjson::dumps(&json!(decided)))
        .map_err(|e| DailyError::Refused(e.to_string()))?;
    let mut out = match adapter {
        None => tks_pull::inbox::list(&src, &spec.spec, Some(&rules), &since, &known, 0),
        Some(a) => {
            // SL-6: a per-channel source gets each channel's mark (newest ts handled); an explicit --since lists every channel from there
            let mut marks_file = None;
            if per_channel {
                let st = pull_state::load(&cfgdir.join("pull_state.json"))
                    .map_err(|e| DailyError::Refused(e.to_string()))?;
                let marks = if explicit_since {
                    json!({})
                } else {
                    st["sources"][src_name]
                        .get("channels")
                        .cloned()
                        .unwrap_or_else(|| json!({}))
                };
                let mf = run.dir.join(format!("marks-{src_name}.json"));
                write_private(&mf, &tks_core::pyjson::dumps(&marks))
                    .map_err(|e| DailyError::Refused(e.to_string()))?;
                marks_file = Some(mf);
            }
            // D47: an adapter that declared `automation: judge` sends automated items as documents; the run judges them
            let mut a = a.clone();
            a.judge_automation = caps.as_ref().is_some_and(|c| c.automation_judge);
            a.list(
                src_name,
                &since,
                until.as_deref(),
                &cfgdir,
                &known_file,
                marks_file.as_deref(),
                Some(&decided_file),
            )
        }
    }
    .map_err(|e| DailyError::Refused(format!("refused: {e}")))?;
    // D02: no secret of a display field (title, preview, senders, ...) is kept in the run directory or shown; a candidate whose key
    // holds one is dropped (`dropped.secret_key`), since take needs the key as listed
    let redacted = tks_pull::redact::screen_listing(&mut out, &rules);
    let before_limit = out["candidates"].as_array().cloned().unwrap_or_default();
    drop_decided(&mut out, &decided, lim);
    // SL-6: a channel with a candidate the limit cut keeps its mark (the candidate is listed again next run)
    let mut held: Vec<Value> = out
        .get("held")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if per_channel {
        let kept: std::collections::BTreeSet<String> = out["candidates"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| str_or_empty(c.get("key")))
            .collect();
        for c in &before_limit {
            let k = str_or_empty(c.get("key"));
            let last = to_utc_iso(&str_or_empty(c.get("last")));
            let was_decided = last.is_some() && decided.get(&k) == last.as_ref();
            if !kept.contains(&k) && !was_decided {
                let ch = c.get("channel").cloned().unwrap_or(Value::Null);
                if !held.contains(&ch) {
                    held.push(ch);
                }
            }
        }
    }
    let done: Vec<String> = run
        .items_ref()
        .iter()
        .filter(|(_, v)| {
            v.get("source").and_then(Value::as_str) == Some(src_name)
                && FINAL.contains(&str_or_empty(v.get("outcome")).as_str())
        })
        .map(|(k, _)| k.clone())
        .collect();
    let cands = out["candidates"].as_array().cloned().unwrap_or_default();
    {
        let srcm = run.source(src_name)?;
        srcm.insert(
            "candidates".into(),
            json!(
                cands
                    .iter()
                    .map(|c| {
                        let mut e =
                            json!({"key": c["key"], "last": c.get("last").cloned().unwrap_or(Value::Null)});
                        if let Some(ch) = c.get("channel") {
                            e["channel"] = ch.clone();
                        }
                        e
                    })
                    .collect::<Vec<_>>()
            ),
        );
        srcm.insert(
            "truncated".into(),
            json!(out.get("truncated").is_some_and(truthy)),
        );
        srcm.insert("listed".into(), json!(true));
        srcm.insert(
            "listed_last".into(),
            out.get("listed_last").cloned().unwrap_or(Value::Null),
        );
        if per_channel {
            srcm.insert("per_channel".into(), json!(true));
            srcm.insert(
                "channels".into(),
                out.get("channels").cloned().unwrap_or_else(|| json!({})),
            );
            srcm.insert("held".into(), json!(held));
        }
        srcm.insert(
            "dropped_by_list".into(),
            out.get("dropped").cloned().unwrap_or_else(|| json!({})),
        );
        srcm.insert("redacted".into(), json!(redacted));
        if caps.as_ref().is_some_and(|c| c.automation_judge) {
            srcm.insert("automation".into(), json!(tks_pull::automation::JUDGE_VALUE));
        }
    }
    run.save()?;
    run.log(
        "candidates",
        &[
            ("source", json!(src_name)),
            ("n", json!(cands.len())),
            ("dropped", out.get("dropped").cloned().unwrap_or(Value::Null)),
            ("truncated", json!(out.get("truncated").is_some_and(truthy))),
            ("redacted", json!(redacted)),
        ],
    );
    let mut res = out.clone();
    res["candidates"] = json!(
        cands
            .into_iter()
            .map(|mut c| {
                let h = done.contains(&str_or_empty(c.get("key")));
                c["handled"] = json!(h);
                c
            })
            .collect::<Vec<_>>()
    );
    Ok(res)
}

fn record(run: &mut Run, source: &str, key: &str, kw: &[(&str, Value)]) -> R<Value> {
    {
        let items = run.items();
        let it = items
            .entry(key.to_string())
            .or_insert_with(|| json!({"source": source}));
        // a retried item that now has an outcome other than `error` drops the earlier attempt's error
        if kw
            .iter()
            .any(|(k, v)| *k == "outcome" && v.as_str() != Some("error"))
            && let Some(m) = it.as_object_mut()
        {
            m.remove("error");
        }
        for (k, v) in kw {
            it[*k] = v.clone();
        }
    }
    run.save()?;
    let mut logkw = vec![("source", json!(source)), ("key", json!(key))];
    logkw.extend(
        kw.iter()
            .filter(|(k, _)| matches!(*k, "outcome" | "reason" | "doc_file" | "flags" | "error"))
            .cloned(),
    );
    run.log("item", &logkw);
    Ok(run.items_ref().get(key).cloned().unwrap_or(Value::Null))
}

fn make_item(
    o: &Opts,
    run: &mut Run,
    source: &str,
    key: &str,
    meta_path: &Path,
    body_html: Option<&str>,
    body_text: Option<&str>,
) -> R<Value> {
    let read = |p: &Path| std::fs::read_to_string(p).map_err(|e| e.to_string());
    let made = (|| -> Result<Value, String> {
        let mut meta: Value = tks_core::json::parse_str(&read(meta_path)?).map_err(|e| e.to_string())?;
        if !meta.is_object() {
            return Err("the metadata file must hold one JSON object".into());
        }
        if let Some(t) = body_text {
            meta["body_text"] = json!(read(&expand_user(t))?);
        }
        if let Some(h) = body_html {
            meta["body_html"] = json!(read(&expand_user(h))?);
        }
        let known: Value =
            tks_core::json::parse_str(&read(&run.dir.join("known.json"))?).map_err(|e| e.to_string())?;
        make_doc::make(
            &meta,
            &run.tmp().join("docs"),
            &o.workspace.join("config"),
            None,
            None,
            Some(&known),
        )
        .map_err(|e| e.to_string())
    })();
    match made {
        Ok(res) => match res["status"].as_str() {
            Some("written") => record(
                run,
                source,
                key,
                &[
                    ("outcome", json!("written")),
                    ("doc_file", res["path"].clone()),
                    ("flags", res.get("flags").cloned().unwrap_or_else(|| json!([]))),
                    ("date", res["date"].clone()),
                ],
            ),
            Some("excluded") => record(
                run,
                source,
                key,
                &[("outcome", json!("excluded")), ("reason", res["reason"].clone())],
            ),
            _ => record(
                run,
                source,
                key,
                &[("outcome", json!("skipped")), ("reason", res["reason"].clone())],
            ),
        },
        Err(e) => record(
            run,
            source,
            key,
            &[
                ("outcome", json!("error")),
                ("error", json!(tks_pull::pystr::head(&format!("error: {e}"), 300))),
            ],
        ),
    }
}

fn summary_of(it: &Value, key: &str) -> Value {
    let mut o = Map::new();
    o.insert("key".into(), json!(key));
    o.insert("outcome".into(), it["outcome"].clone());
    for k in ["flags", "reason", "error"] {
        if it.get(k).is_some_and(truthy) {
            o.insert(k.into(), it[k].clone());
        }
    }
    Value::Object(o)
}

fn cmd_take(o: &Opts, run: &mut Run, src: &str, keys: &[String]) -> R<Value> {
    // SG-7: a key this run's `candidates` did not list is refused before anything is fetched (a stray key fetched nothing useful and
    // its error kept the source's mark from moving, 12-25 PM)
    let bad = unlisted_keys(run, src, keys);
    if !bad.is_empty() {
        let listed = run.state["sources"][src].get("listed").is_some_and(truthy);
        return refused(if listed {
            format!(
                "take: {} not a candidate of {src} in run {} (take only a key `candidates --source {src}` listed)",
                bad.iter()
                    .map(|k| format!("{k:?}"))
                    .collect::<Vec<_>>()
                    .join(", ")
                    + if bad.len() == 1 { " is" } else { " are" },
                run.id()
            )
        } else {
            format!(
                "take: run {} has not listed {src}; run `candidates --source {src}` first and take a key it lists",
                run.id()
            )
        });
    }
    let (pull_src, specs) = load_specs(&o.workspace)?;
    let spec = tks_pull::sources::find(&specs, src).map_err(|e| DailyError::Refused(format!("take: {e}")))?;
    let mut out = Vec::new();
    for key in keys {
        if let Some(prev) = run
            .items_ref()
            .get(key)
            .filter(|p| FINAL.contains(&str_or_empty(p.get("outcome")).as_str()))
        {
            out.push(json!({"key": key, "outcome": prev["outcome"], "again": false}));
            continue;
        }
        let it = take_one(o, run, src, &pull_src, spec, key)?;
        out.push(summary_of(&it, key));
    }
    Ok(json!({"source": src, "items": out}))
}

/// One key of `take` (and of an automation `drop`, D47): fetch, judge an automated item, make the document.
fn take_one(
    o: &Opts,
    run: &mut Run,
    src: &str,
    pull_src: &Value,
    spec: &tks_pull::sources::Source,
    key: &str,
) -> R<Value> {
    {
        let items_dir = run.tmp().join("items");
        let stem = claim_stem(&items_dir, src, run.items_ref().len() + 1);
        let cfgdir = o.workspace.join("config");
        let fetched = match &spec.adapter {
            tks_pull::sources::AdapterKind::DropFolder => tks_pull::fetch::fetch_drop_folder(
                pull_src,
                &spec.spec,
                key,
                &items_dir,
                &cfgdir,
                Some(&stem),
            ),
            tks_pull::sources::AdapterKind::Command(a) => {
                let mut a = a.clone();
                a.judge_automation = run.state["sources"][src]
                    .get("automation")
                    .and_then(Value::as_str)
                    == Some(tks_pull::automation::JUDGE_VALUE);
                a.fetch(src, key, &cfgdir).and_then(|(mut meta, body)| {
                    // D17 (ADP-5, ADP-4): the document is of the source's kind, and gets the source's header_source / name_prefix
                    tks_pull::fetched::check_fetched(&mut meta, &spec.kind, &spec.spec)
                        .map_err(tks_pull::fetch::FetchError::Refused)?;
                    tks_pull::fetch::write_meta(&meta, body.as_deref(), key, &items_dir, Some(&stem))
                })
            }
        };
        let it = match fetched {
            Err(tks_pull::fetch::FetchError::Excluded(_)) => record(
                run,
                src,
                key,
                &[
                    ("outcome", json!("excluded")),
                    ("reason", json!("exclusion rule (fetch)")),
                ],
            )?,
            Err(tks_pull::fetch::FetchError::Automated(_)) => record(
                run,
                src,
                key,
                &[
                    ("outcome", json!("dropped")),
                    ("reason", json!("automation only (fetch)")),
                    ("rule", json!(tks_pull::automation::RULE)),
                ],
            )?,
            Err(tks_pull::fetch::FetchError::NotAddressed(_)) => record(
                run,
                src,
                key,
                &[
                    ("outcome", json!("not_addressed")),
                    ("reason", json!("owner not a sender or direct recipient")),
                ],
            )?,
            Err(tks_pull::fetch::FetchError::Refused(e)) => record(
                run,
                src,
                key,
                &[
                    ("outcome", json!("error")),
                    (
                        "error",
                        json!(tks_pull::pystr::head(&format!("refused: {e}"), 300)),
                    ),
                ],
            )?,
            Ok(res) => {
                let meta = PathBuf::from(py_str(&res["meta"]));
                let html = res.get("body_html").filter(|v| truthy(v)).map(py_str);
                match automation_drop(pull_src, &meta) {
                    Some(reason) => record(
                        run,
                        src,
                        key,
                        &[
                            ("outcome", json!("dropped")),
                            ("reason", json!(reason)),
                            ("rule", json!(tks_pull::automation::RULE)),
                        ],
                    )?,
                    None => make_item(o, run, src, key, &meta, html.as_deref(), None)?,
                }
            }
        };
        Ok(it)
    }
}

/// D47: the drop reason of a fetched item the automation rule drops ([`tks_pull::automation::judge`] with the owner of
/// `pull_sources.json`); `None` when it is taken (not automated, or addressed to the owner with an instruction).
fn automation_drop(pull_src: &Value, meta_path: &Path) -> Option<&'static str> {
    let meta: Value = tks_core::json::parse_str(&std::fs::read_to_string(meta_path).ok()?).ok()?;
    let owner = tks_pull::automation::Owner::from_config(pull_src);
    match tks_pull::automation::judge(&tks_pull::automation::facts_of(&meta), &owner) {
        tks_pull::automation::Verdict::Drop(r) => Some(r),
        tks_pull::automation::Verdict::Keep(_) => None,
    }
}

/// SG-7: the keys of `keys` that `candidates --source <src>` did not list in this run (the source not listed yet: every key).
fn unlisted_keys(run: &Run, src: &str, keys: &[String]) -> Vec<String> {
    let listed: std::collections::BTreeSet<String> = run.state["sources"][src]
        .get("candidates")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|c| str_or_empty(c.get("key")))
        .collect();
    keys.iter().filter(|k| !listed.contains(*k)).cloned().collect()
}

/// `<src>-NNN`, the first NNN from `n` whose `<stem>.claim` this process created (DY-1): two `take`s side by side never write
/// the same `tmp/items` metadata file. Alone, it is `n` as before.
fn claim_stem(dir: &Path, src: &str, n: usize) -> String {
    let _ = std::fs::create_dir_all(dir);
    for k in n..n + 10_000 {
        let stem = format!("{src}-{k:03}");
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join(format!("{stem}.claim")))
        {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            _ => return stem,
        }
    }
    format!("{src}-{n:03}-{}", std::process::id())
}

fn cmd_make(
    o: &Opts,
    run: &mut Run,
    src: &str,
    meta: &str,
    body_html: Option<&str>,
    body_text: Option<&str>,
) -> R<Value> {
    let mp = expand_user(meta);
    let m: Value = tks_core::json::parse_str(
        &std::fs::read_to_string(&mp).map_err(|e| DailyError::Refused(e.to_string()))?,
    )
    .map_err(|e| DailyError::Refused(e.to_string()))?;
    let key = str_or_empty(m.get("external_key"));
    if key.is_empty() {
        return refused("the metadata has no external_key");
    }
    if let Some(prev) = run
        .items_ref()
        .get(&key)
        .filter(|p| FINAL.contains(&str_or_empty(p.get("outcome")).as_str()))
    {
        return Ok(json!({"key": key, "outcome": prev["outcome"], "again": false}));
    }
    let it = make_item(o, run, src, &key, &mp, body_html, body_text)?;
    let mut r = json!({"key": key, "outcome": it["outcome"]});
    if it.get("flags").is_some_and(truthy) {
        r["flags"] = it["flags"].clone();
    }
    Ok(r)
}

fn cmd_add(o: &Opts, run: &mut Run) -> R<Value> {
    let (_, specs) = load_specs(&o.workspace)?;
    let add_kind = |source: &str| -> Option<String> {
        specs
            .iter()
            .find(|x| x.name == source)
            .and_then(|x| x.add_kind.clone())
    };
    let mut added = Vec::new();
    with_pull_lock(&o.workspace, o.pull_lock_wait, || {
        let mut items: Vec<(String, Value)> = run.items_ref().into_iter().collect();
        items.sort_by_dyn(|a, b| a.0.cmp(&b.0));
        for (key, it) in items {
            if it.get("outcome").and_then(Value::as_str) != Some("written")
                || it.get("doc_id").is_some_and(truthy)
            {
                continue;
            }
            let source = str_or_empty(it.get("source"));
            let res = match o.agent(
                &add_argv(add_kind(&source).as_deref(), str_or_empty(it.get("doc_file"))),
                &[0],
                Some(600.0),
            ) {
                Ok(p) => last_json(&p.stdout).unwrap_or_else(|| json!({})),
                Err(DailyError::Refused(e) | DailyError::Locked(e)) => {
                    record(
                        run,
                        &source,
                        &key,
                        &[("add_error", json!(tks_pull::pystr::head(&e, 300)))],
                    )?;
                    continue;
                }
            };
            let change = if res.get("created").is_some_and(truthy) {
                "created"
            } else if res.get("revised").is_some_and(truthy) {
                "revised"
            } else {
                "unchanged"
            };
            let flags = res
                .get("flags")
                .filter(|v| truthy(v))
                .or_else(|| it.get("flags").filter(|v| truthy(v)))
                .cloned()
                .unwrap_or_else(|| json!([]));
            record(
                run,
                &source,
                &key,
                &[
                    ("doc_id", res.get("doc_id").cloned().unwrap_or(Value::Null)),
                    ("change", json!(change)),
                    ("revision", res.get("revision").cloned().unwrap_or(Value::Null)),
                    ("kind", res.get("kind").cloned().unwrap_or(Value::Null)),
                    ("flags", flags),
                ],
            )?;
            let did = res.get("doc_id").cloned().unwrap_or(Value::Null);
            if change != "unchanged"
                && !run.state["docs"].as_array().is_some_and(|d| d.contains(&did))
                && let Some(d) = run.state["docs"].as_array_mut()
            {
                d.push(did.clone());
            }
            added.push(json!({"doc_id": did, "change": change, "kind": res.get("kind").cloned().unwrap_or(Value::Null), "flags": res.get("flags").filter(|v| truthy(v)).cloned().unwrap_or_else(|| json!([]))}));
        }
        Ok(())
    })?;
    run.save()?;
    let changed = added.iter().filter(|x| x["change"] != "unchanged").count();
    run.log("add", &[("n", json!(added.len())), ("changed", json!(changed))]);
    Ok(json!({"added": added, "docs": run.state["docs"], "next": pending_summary(o, run)?}))
}

/// The `tks agent` arguments that add one item's document: an item of a source with an `add_kind` (a drop folder's is `design`,
/// BR-2) is added `--kind <add_kind>`, so a new design document gets a `dd-` id instead of the mail kind `add` guesses from its
/// `From` / `Subject` header lines; the other sources keep the guess (their header is the mail, ticket or chat header it was built
/// for).
fn add_argv(add_kind: Option<&str>, doc_file: String) -> Vec<String> {
    let mut v = vec![s("--json"), s("add"), doc_file];
    if let Some(k) = add_kind {
        v.extend([s("--kind"), s(k)]);
    }
    v
}

fn doc_status(o: &Opts, doc_ids: &[Value]) -> R<Map<String, Value>> {
    if doc_ids.is_empty() {
        return Ok(Map::new());
    }
    let st = last_json(&o.agent(&[s("--json"), s("status")], &[0], Some(900.0))?.stdout)
        .unwrap_or_else(|| json!({}));
    Ok(st["per_document"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|d| doc_ids.contains(&d["doc_id"]))
        .map(|d| (py_str(&d["doc_id"]), d))
        .collect())
}

fn pending_summary(o: &Opts, run: &Run) -> R<Value> {
    let docs = run.state["docs"].as_array().cloned().unwrap_or_default();
    let per = doc_status(o, &docs)?;
    // HR-0: no document is withheld for HR terms, so every document of the run is a row to answer
    let mut rows = Vec::new();
    for d in &docs {
        let p = per.get(&py_str(d)).cloned().unwrap_or_else(|| json!({}));
        let n = |k: &str| p.get(k).and_then(Value::as_i64).unwrap_or(0);
        let left = n("pending") + n("leased");
        let row = json!({"doc_id": d, "stage": p.get("stage").cloned().unwrap_or(Value::Null), "left": left, "needs_attention": n("needs_attention")});
        rows.push(row);
    }
    let serve: Vec<Value> = rows
        .iter()
        .filter(|r| r["left"].as_i64().unwrap_or(0) != 0)
        .map(|r| r["doc_id"].clone())
        .collect();
    Ok(
        json!({"documents": rows, "to_answer": serve, "extractor": run.state["answerers"]["extractor"], "reviewer": run.state["answerers"]["reviewer"]}),
    )
}

fn review_pack_size(o: &Opts, out_dir: &Path) -> R<Value> {
    let cp = o.agent(
        &[
            s("--json"),
            s("review-pack"),
            s("10"),
            s("--min-docs"),
            REVIEW_MIN_DOCS.to_string(),
            s("--out"),
            out_dir.to_string_lossy().to_string(),
        ],
        &[0, 1],
        Some(1200.0),
    )?;
    let res = last_json(&cp.stdout).unwrap_or_else(|| json!({}));
    let mut n: Option<Value> = None;
    for k in ["questions", "items", "groups", "n"] {
        match res.get(k) {
            Some(Value::Number(x)) if x.is_i64() => {
                n = Some(Value::Number(x.clone()));
                break;
            }
            Some(Value::Array(a)) => {
                n = Some(json!(a.len()));
                break;
            }
            _ => {}
        }
    }
    let idx = out_dir.join("pack.index.json");
    if n.is_none()
        && idx.exists()
        && let Some(j) = std::fs::read_to_string(&idx)
            .ok()
            .and_then(|t| tks_core::json::parse_str(&t).ok())
    {
        n = Some(json!(match &j {
            Value::Object(m) => ["items", "questions", "groups"]
                .iter()
                .find_map(|k| m
                    .get(*k)
                    .filter(|v| truthy(v))
                    .and_then(Value::as_array)
                    .map(Vec::len))
                .unwrap_or(0),
            Value::Array(a) => a.len(),
            _ => 0,
        }));
    }
    let total = ["open", "total_open", "waiting", "candidates_total", "total"]
        .iter()
        .find_map(|k| res.get(*k).filter(|v| v.is_i64()).cloned())
        .unwrap_or(Value::Null);
    let mut out =
        json!({"questions": n.unwrap_or(Value::Null), "open_total": total, "dir": out_dir.to_string_lossy()});
    if let Some(f) = res.get("focus").filter(|v| v.is_u64()) {
        out["focus"] = f.clone();
    }
    Ok(out)
}

/// SG-5: the daily review is focused on names in this many documents or more (or likely variants); `review --min-docs`.
const REVIEW_MIN_DOCS: u64 = 3;

fn advance_marks(o: &Opts, run: &Run) -> R<Value> {
    let mut moved = Map::new();
    let path = o.workspace.join("config").join("pull_state.json");
    let cur = pull_state::load(&path).map_err(|e| DailyError::Refused(e.to_string()))?;
    let items = run.items_ref();
    for (src, sv) in run
        .state
        .get("sources")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
    {
        if !tks_pull::sources::valid_name(&src)
            || sv.get("status").and_then(Value::as_str) != Some("ok")
            || !sv.get("listed").is_some_and(truthy)
        {
            continue;
        }
        let mine: Vec<(&String, &Value)> = items
            .iter()
            .filter(|(_, v)| v.get("source").and_then(Value::as_str) == Some(src.as_str()))
            .collect();
        if mine.iter().any(|(_, v)| {
            !FINAL.contains(&str_or_empty(v.get("outcome")).as_str())
                || v.get("add_error").is_some_and(truthy)
        }) {
            continue;
        }
        // PW-3: a listed candidate no item decided holds the mark too (not only a recorded one); a per-channel source holds the
        // channel of such a candidate instead (`channel_marks`)
        let undecided = !sv.get("per_channel").is_some_and(truthy)
            && sv
                .get("candidates")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|c| {
                    !items
                        .get(&str_or_empty(c.get("key")))
                        .is_some_and(|it| FINAL.contains(&str_or_empty(it.get("outcome")).as_str()))
                });
        if undecided {
            continue;
        }
        let mut when = str_or_empty(run.state.get("started"));
        if sv.get("truncated").is_some_and(truthy) {
            // PW-1: the newest listed `last` the cut allows (`listed_last`, decided-before items included); an older run state
            // without it: the newest kept candidate
            let lasts: Vec<String> = sv
                .get("candidates")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
                .iter()
                .filter_map(|c| to_utc_iso(&str_or_empty(c.get("last"))))
                .collect();
            let listed = sv.get("listed_last").and_then(Value::as_str).map(str::to_string);
            let Some(m) = listed.or_else(|| lasts.into_iter().max()) else {
                continue;
            };
            when = m;
        }
        if sv.get("per_channel").is_some_and(truthy) {
            let marks = channel_marks(&sv, &items);
            if !marks.is_empty() {
                pull_state::update_marks(&path, &src, &marks)
                    .map_err(|e| DailyError::Refused(e.to_string()))?;
                moved.insert(format!("{src}_channels"), json!(marks.len()));
            }
        }
        let old = cur["sources"]
            .get(&src)
            .and_then(|x| x.get("last_pull"))
            .filter(|v| truthy(v))
            .map(py_str);
        if old.as_ref().is_some_and(|o| when.as_str() <= o.as_str()) {
            continue;
        }
        let seen: Vec<Value> = mine
            .iter()
            .filter(|(_, v)| v.get("outcome").and_then(Value::as_str) == Some("written"))
            .map(|(k, v)| {
                v.get("doc_id")
                    .filter(|x| truthy(x))
                    .cloned()
                    .unwrap_or_else(|| json!(k))
            })
            .collect();
        pull_state::update(&path, &src, &when, &seen, false)
            .map_err(|e| DailyError::Refused(e.to_string()))?;
        moved.insert(src, json!(when));
    }
    Ok(Value::Object(moved))
}

/// SL-6: the per-channel marks a finished per-channel listing moves: each channel's newest listed `ts`, except a channel the listing held
/// (a search cut, the per-run limit) or one with a listed candidate no item decided.
fn channel_marks(sv: &Value, items: &Map<String, Value>) -> Map<String, Value> {
    let held: Vec<Value> = sv
        .get("held")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let open: std::collections::BTreeSet<String> = sv
        .get("candidates")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|c| {
            !items
                .get(&str_or_empty(c.get("key")))
                .is_some_and(|it| FINAL.contains(&str_or_empty(it.get("outcome")).as_str()))
        })
        .map(|c| str_or_empty(c.get("channel")))
        .collect();
    sv.get("channels")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(c, _)| !held.contains(&json!(c)) && !open.contains(*c))
        .map(|(c, v)| (c.clone(), v.clone()))
        .collect()
}

fn short(sv: &str, n: usize) -> String {
    let t = tks_pull::pystr::strip(&tks_pull::pystr::collapse(sv, " ")).to_string();
    if tks_pull::pystr::clen(&t) <= n {
        t
    } else {
        tks_pull::pystr::rstrip(&tks_pull::pystr::head(&t, n - 1)).to_string() + "\u{2026}"
    }
}

/// The rows of a Level-1 read (`commitments.asks` / `facts.history` slips, the reads `tks_ws.py api_cli asks / history slips --json`
/// printed) that come from a document of this run and not from a flagged one. A failed read is no rows (the reference's exit 1).
fn rows_of_run(
    o: &Opts,
    op: &str,
    args: &Value,
    key: &str,
    doc_ids: &[Value],
    hidden: &[Value],
    doc_of: fn(&Value) -> Value,
) -> Vec<Value> {
    if doc_ids.is_empty() {
        return Vec::new();
    }
    let Some(client) = crate::config::load_config(
        Some(&o.config.to_string_lossy()),
        crate::config::process_env(),
        None,
        &[],
    )
    .and_then(|cfg| cfg.make_client())
    .ok() else {
        return Vec::new();
    };
    all_pages(|a| client.call(op, a).ok(), args, key)
        .into_iter()
        .filter(|x| {
            let d = doc_of(x);
            doc_ids.contains(&d) && !hidden.contains(&d)
        })
        .collect()
}

/// AR-4: every page of a Level-1 read. A read answers at most one page (`commitments.asks` lowers `limit` to 200 and names the next
/// page in `next_cursor`; `facts.history` says `truncated` and takes an `offset`), so a digest that read one page counted only the
/// first page's rows of the run's documents. At most [`MAX_PAGES`] pages; a failed page ends the read with the rows so far.
pub(crate) fn all_pages(
    mut call: impl FnMut(&Value) -> Option<Value>,
    args: &Value,
    key: &str,
) -> Vec<Value> {
    let mut out = Vec::new();
    let mut a = args.clone();
    for _ in 0..MAX_PAGES {
        let Some(res) = call(&a) else { break };
        let rows = res[key].as_array().cloned().unwrap_or_default();
        let n = rows.len();
        out.extend(rows);
        if let Some(c) = res
            .get("next_cursor")
            .and_then(Value::as_str)
            .filter(|c| !c.is_empty())
        {
            a["cursor"] = json!(c);
        } else if res.get("truncated") == Some(&json!(true)) && n > 0 {
            let off = a.get("offset").and_then(Value::as_u64).unwrap_or(0);
            a["offset"] = json!(off + n as u64);
        } else {
            break;
        }
    }
    out
}

/// AR-4: the most pages [`all_pages`] reads.
const MAX_PAGES: usize = 50;

/// DG-4: the digest thread's title, `TKS <local day>: <N> to act on`, the day of the run's start (its id, `20261222T013817Z`; AR-4),
/// so a run started by hand after midnight UTC is named after the user's day; `None` when the id is no stamp.
fn digest_title(run_id: &str, act_on: usize) -> Option<String> {
    crate::digest::run_day(run_id).map(|d| format!("TKS {d}: {act_on} to act on"))
}

/// DG-1: the digest. Line 1 is the header with the counts; then the failures, a sources line when a source is neither ok nor
/// skipped, "Needs you"; "Act on" (at most 5), "What changed" (at most 5), "Still open" (one line) and the review line last. At most
/// [`DIGEST_MAX_LINES`] lines: "What changed" gives up lines first, then "Act on" (never below 3). `text` puts a blank line between
/// the blocks (header and "Act on" are one block), so it reads the same as plain text and as Markdown.
/// `attention_note` (D57) is appended to the "Needs you" line: what the finish's post-pass did beside the documents that line names.
#[allow(clippy::too_many_lines)]
pub(crate) fn build_digest(
    run: &Run,
    inp: &crate::digest::Inputs,
    slips: &[Value],
    pack: &Value,
    pend: &Value,
    failures: &[String],
    attention_note: Option<&str>,
) -> Value {
    use crate::digest::{ACT_MAX, CHANGED_MAX, section_head};
    let today = inp.today.as_str();
    let items = run.items_ref();
    let changed: Vec<&Value> = items
        .values()
        .filter(|v| {
            matches!(
                v.get("change").and_then(Value::as_str),
                Some("created" | "revised")
            )
        })
        .collect();
    let mut by_kind: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
    for v in &changed {
        let k = v
            .get("kind")
            .filter(|x| truthy(x))
            .map_or_else(|| str_or_empty(v.get("source")), py_str);
        *by_kind.entry(k).or_insert(0) += 1;
    }
    let revised = changed
        .iter()
        .filter(|v| v.get("change").and_then(Value::as_str) == Some("revised"))
        .count();
    let attention: Vec<Value> = pend["documents"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.get("needs_attention").is_some_and(truthy))
        .collect();
    let needs_user = !attention.is_empty();
    let srcs = run
        .state
        .get("sources")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let order = run_source_names(&run.state).unwrap_or_else(|| srcs.keys().cloned().collect());
    let sources_ok = order.iter().filter(|x| srcs.contains_key(*x)).all(|x| {
        matches!(
            srcs[x].get("status").and_then(Value::as_str),
            Some("ok" | "skipped")
        )
    });
    // SG-1: a pulled source with no candidate for 3+ weekdays while the others got documents is named, `Sources ok` or not
    let listed: Vec<(String, usize, Option<String>)> = srcs
        .iter()
        .filter(|(_, v)| {
            v.get("status").and_then(Value::as_str) == Some("ok") && v.get("listed").is_some_and(truthy)
        })
        .map(|(k, v)| {
            (
                k.clone(),
                v.get("candidates").and_then(Value::as_array).map_or(0, Vec::len),
                run.state["windows"].get(k).filter(|w| truthy(w)).map(py_str),
            )
        })
        .collect();
    let silent =
        crate::digest::silent_sources(today, &listed, &inp.newest, &crate::digest::pulled_of(&run.state));
    let mut extra: Vec<String> = Vec::new();
    if !failures.is_empty() {
        extra.push(format!(
            "Failures: {}",
            failures.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
                + &if failures.len() > 3 {
                    format!("; +{} more", failures.len() - 3)
                } else {
                    String::new()
                }
        ));
    }
    if !sources_ok || !silent.is_empty() {
        let statuses = if sources_ok {
            Vec::new()
        } else {
            vec![
                order
                    .iter()
                    .filter(|x| srcs.contains_key(*x))
                    .map(|x| {
                        let sv = &srcs[x];
                        format!("{x} {}", sv.get("status").map_or_else(|| "None".into(), py_str))
                            + &sv
                                .get("reason")
                                .filter(|r| truthy(r))
                                .map_or_else(String::new, |r| format!(" ({})", py_str(r)))
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
            ]
        };
        extra.push(format!(
            "Sources: {}",
            statuses
                .into_iter()
                .chain(silent.iter().cloned())
                .collect::<Vec<_>>()
                .join("; ")
        ));
    }
    if needs_user {
        let ids = attention
            .iter()
            .take(3)
            .map(|r| py_str(&r["doc_id"]))
            .collect::<Vec<_>>()
            .join(", ");
        extra.push(format!(
            "Needs you: {} doc(s) need attention ({ids}){}",
            attention.len(),
            attention_note.map_or_else(String::new, |n| format!("; {n}"))
        ));
    }
    // the room the sections get within DIGEST_MAX_LINES: header, extra, two section heads, still open, review
    let fixed = 1 + extra.len() + 2 + 2;
    let room = DIGEST_MAX_LINES.saturating_sub(fixed);
    let act_room = ACT_MAX.min(room.saturating_sub(1).max(3));
    let changed_room = CHANGED_MAX.min(room.saturating_sub(act_room).max(1));
    let sec = crate::digest::sections(inp, slips, act_room, changed_room);
    let docs_part = if changed.is_empty() {
        "0 docs in.".to_string()
    } else {
        format!(
            "{} docs in ({}; {revised} revised).",
            changed.len(),
            by_kind
                .iter()
                .map(|(k, n)| format!("{n} {k}"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    // DG-a: a second run the same day posts only when it shows something the day's earlier digest did not; D42: its header says so
    let no_change = sec.same_as_today && failures.is_empty() && !needs_user;
    let header = format!(
        "TKS {today}: {}{} to act on, {} changed{}. {docs_part}{}{}",
        if no_change {
            "nothing new since the earlier digest today ("
        } else {
            ""
        },
        sec.act_total,
        sec.changed_total,
        if no_change { ")" } else { "" },
        if sources_ok && silent.is_empty() {
            " Sources ok."
        } else {
            ""
        },
        if failures.is_empty() {
            " No failures.".to_string()
        } else {
            format!(" {} failure(s).", failures.len())
        }
    );
    let mut block1 = vec![header];
    block1.extend(extra);
    if sec.act_lines.is_empty() {
        block1.push("Act on: nothing new.".to_string());
    } else {
        block1.push(section_head("Act on", sec.act_total, sec.act_lines.len()));
        block1.extend(sec.act_lines.iter().cloned());
    }
    let mut blocks = vec![block1];
    if !sec.changed_lines.is_empty() {
        let shown = sec.changed_lines.len();
        let mut b = vec![section_head("What changed", sec.changed_total, shown)];
        b.extend(sec.changed_lines.iter().cloned());
        blocks.push(b);
    }
    blocks.push(vec![sec.still_open.clone()]);
    let open = pack
        .get("open_total")
        .filter(|v| truthy(v))
        .map_or_else(String::new, |t| format!(" of {} open", py_str(t)));
    let cfg = str_or_empty(run.state.get("config"));
    let qn = pack.get("questions").map_or_else(|| "None".into(), py_str);
    // SG-5: a focused pack counts the rows it offers and the rest in one clause; its command keeps the focus
    blocks.push(vec![match (pack.get("focus").and_then(Value::as_u64), pack.get("open_total").and_then(Value::as_u64)) {
        (Some(f), Some(t)) => format!(
            "Review (optional): {qn} of {f} question(s) named in {REVIEW_MIN_DOCS}+ documents or a likely variant ({} more in fewer \
             documents not offered): tks agent --config {cfg} review 20 --min-docs {REVIEW_MIN_DOCS}",
            t.saturating_sub(f)
        ),
        _ => format!("Review (optional): {qn} question(s){open}: tks agent --config {cfg} review 20"),
    }]);
    let lines: Vec<String> = blocks.iter().flatten().cloned().collect();
    let text = blocks
        .iter()
        .map(|b| b.join("\n"))
        .collect::<Vec<_>>()
        .join("\n\n");
    let post = (!changed.is_empty() || !failures.is_empty() || needs_user) && !no_change;
    let mut d = json!({"post": post, "title": digest_title(&run.id(), sec.act_total), "lines": lines, "text": text, "docs_in": changed.len(), "by_kind": by_kind, "failures": failures, "needs_user": needs_user,
           "asks": sec.new_asks, "act_on": sec.act_total, "changed": sec.changed_total, "slips": slips.len(), "review_pack": pack,
           "listed": crate::digest::listed_json(&sec)});
    if no_change {
        d["no_change"] = json!(true);
    }
    d
}

/// DG-1: what the digest reads: the two Level-1 reads of [`crate::digest::gather`] through the run's client, and the earlier posted
/// digests under the run root (DG-3). A failed read is no rows, as `rows_of_run`'s.
fn digest_inputs(
    o: &Opts,
    run: &Run,
    docs: &[Value],
    today: String,
    as_of: Option<&str>,
) -> crate::digest::Inputs {
    let ids: Vec<String> = docs.iter().map(py_str).collect();
    let client = crate::config::load_config(
        Some(&o.config.to_string_lossy()),
        crate::config::process_env(),
        None,
        &[],
    )
    .and_then(|cfg| cfg.make_client())
    .ok();
    let (asks, records, person) = client.as_ref().map_or_else(Default::default, |c| {
        crate::digest::gather(&mut |op, a| c.call(op, a).ok(), &ids, as_of)
    });
    let newest = client.as_ref().map_or_else(Default::default, |c| {
        crate::digest::newest_by_prefix(&mut |op, a| c.call(op, a).ok(), as_of)
    });
    let root = run.dir.parent().map(Path::to_path_buf).unwrap_or_default();
    crate::digest::Inputs {
        asks,
        records,
        person,
        docs: ids.into_iter().collect(),
        revised: run
            .items_ref()
            .values()
            .filter(|v| v.get("change").and_then(Value::as_str) == Some("revised"))
            .filter_map(|v| v.get("doc_id").and_then(Value::as_str).map(str::to_string))
            .collect(),
        priors: crate::digest::load_priors(&root, &run.id()),
        today,
        upto: as_of.map(str::to_string),
        newest,
        escalation_lead: escalation_lead(&o.workspace),
    }
}

/// D47: `poc.asks.escalation_lead_days` of the workspace's policies (the default when the manifest cannot be read or refuses).
fn escalation_lead(ws: &Path) -> i64 {
    std::fs::read_to_string(ws.join("workspace.json"))
        .ok()
        .and_then(|t| tks_core::json::parse_str(&t).ok())
        .and_then(|m: Value| tks_workspace::WorkspacePolicies::from_value(m.get("policies")).ok())
        .map_or(tks_workspace::policies::ESCALATION_LEAD_DAYS, |p| {
            p.escalation_lead_days()
        })
}

#[allow(clippy::too_many_lines)]
/// SG-3, `finish`'s auto-close step: [`crate::postpass::autoclose`] under the pull lock; an error becomes the digest's
/// `autoclose: ...` failure line. Returns the report, or `{"error"}`.
pub(crate) fn finish_autoclose(o: &Opts, failures: &mut Vec<String>) -> Value {
    let closed = with_pull_lock(&o.workspace, o.pull_lock_wait, || {
        Ok(crate::postpass::autoclose(&o.workspace))
    })
    .unwrap_or_else(|e| match e {
        DailyError::Refused(m) | DailyError::Locked(m) => json!({"error": m}),
    });
    if let Some(e) = closed.get("error") {
        failures.push(format!("autoclose: {}", short(&py_str(e), 80)));
    }
    closed
}

fn cmd_finish(o: &Opts, run: &mut Run, no_recall: bool) -> R<Value> {
    if run.state.get("status").and_then(Value::as_str) == Some("finished") {
        return Ok(run.state["finish"].clone());
    }
    let mut failures: Vec<String> = Vec::new();
    for (k, v) in run.items_ref() {
        let tail: String = k
            .chars()
            .rev()
            .take(12)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        if v.get("outcome").and_then(Value::as_str) == Some("error") {
            failures.push(format!(
                "{} item {tail}: {}",
                str_or_empty(v.get("source")),
                short(&str_or_empty(v.get("error")), 80)
            ));
        }
        if v.get("add_error").is_some_and(truthy) {
            failures.push(format!(
                "add {tail}: {}",
                short(&str_or_empty(v.get("add_error")), 80)
            ));
        }
    }
    for (sname, sv) in run
        .state
        .get("sources")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
    {
        match sv.get("status").and_then(Value::as_str) {
            Some("error") => failures.push(format!(
                "source {sname}: {}",
                short(&str_or_empty(sv.get("reason")), 80)
            )),
            Some("open") => {
                failures.push(format!("source {sname}: not marked done"));
            }
            _ => {}
        }
    }
    let pend = pending_summary(o, run)?;
    let rows = pend["documents"].as_array().cloned().unwrap_or_default();
    let complete: Vec<String> = rows
        .iter()
        .filter(|r| r["left"].as_i64().unwrap_or(0) == 0)
        .map(|r| py_str(&r["doc_id"]))
        .collect();
    let incomplete: Vec<String> = rows
        .iter()
        .filter(|r| r["left"].as_i64().unwrap_or(0) != 0)
        .map(|r| py_str(&r["doc_id"]))
        .collect();
    if !incomplete.is_empty() {
        failures.push(format!(
            "{} doc(s) still have model steps ({}); the next run continues them",
            incomplete.len(),
            incomplete.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    let mut ran = Value::Null;
    let mut post = Value::Null;
    let mut attention_note: Option<String> = None;
    if !complete.is_empty() {
        // the post-passes run here, around the agent's reconcile (rows-a4: `--no-postpass`, so `run` does not run them again)
        // D11: `--daily-run` keeps this run's lock fresh through the reconcile run's drain rounds
        let mut args = vec![
            s("--json"),
            s("run"),
            s("--no-postpass"),
            s("--daily-run"),
            run.id(),
            s("--docs"),
        ];
        args.extend(complete.iter().cloned());
        // RX-6: the post-pass sidecars before the reconcile `run --docs` does, the commitment fix rules after its apply
        let (cp, side, fx, rule) = with_pull_lock(&o.workspace, o.pull_lock_wait, || {
            let side = crate::postpass::sidecars(&o.workspace, &complete, &run.dir);
            let cp = o.agent(&args, &[0, 2, 3], Some(7200.0))?;
            // D55: the post-pass runs for every document the reconcile completed; an exit 3 caused only by model steps the drain
            // cannot do (no transport) leaves out just their documents, a real reconcile failure skips it
            let rows = if cp.code == 3 {
                let ids: Vec<Value> = complete.iter().map(|d| json!(d)).collect();
                doc_status(o, &ids).ok().map(|per| {
                    ids.iter()
                        .map(|d| {
                            per.get(&py_str(d))
                                .cloned()
                                .unwrap_or_else(|| json!({"doc_id": d}))
                        })
                        .collect::<Vec<Value>>()
                })
            } else {
                None
            };
            let rule = postpass_rule(
                cp.code,
                last_json(&cp.stdout).as_ref(),
                rows.as_deref(),
                &complete,
            );
            let done = &rule.docs;
            // RP-2: the superseded rows of a redone document go before the fix rules compare rows
            let pr = if done.is_empty() {
                Value::Null
            } else {
                crate::postpass::prune_pending(&o.workspace, done, &run.dir)
            };
            let fx = if done.is_empty() {
                Value::Null
            } else {
                crate::postpass::fixes(&o.workspace, done, &run.dir)
            };
            // EA-5: provisional entities from the identity anchors of the new documents (one event; nothing new: none)
            let an = if done.is_empty() {
                Value::Null
            } else {
                crate::postpass::anchors(&o.workspace)
            };
            Ok((cp, side, json!({"fixes": fx, "anchors": an, "prune": pr}), rule))
        })?;
        let (fx, an, pr) = (fx["fixes"].clone(), fx["anchors"].clone(), fx["prune"].clone());
        for (step, v) in side.as_object().into_iter().flatten() {
            for f in v["failed"].as_array().into_iter().flatten() {
                failures.push(format!(
                    "postpass {step} {}: exit {}",
                    str_or_empty(f.get("doc")),
                    f["exit"]
                ));
            }
        }
        if let Some(e) = side.get("error").or_else(|| fx.get("error")) {
            failures.push(format!("postpass: {}", short(&py_str(e), 80)));
        }
        if let Some(e) = pr.get("error") {
            failures.push(format!("prune: {}", short(&py_str(e), 80)));
        }
        if let Some(e) = an.get("error") {
            failures.push(format!("anchors: {}", short(&py_str(e), 80)));
        }
        post = json!({"sidecars": side});
        if !pr.is_null() {
            post["prune"] = pr;
        }
        post["fixes"] = fx;
        if !an.is_null() {
            post["anchors"] = an;
        }
        if !rule.left_out.is_empty() {
            // D55: only when the rule left documents out, so a finish whose reconcile exited 0 answers as before
            post["left_out"] = json!(rule.left_out);
        }
        run.log(
            "postpass",
            &[("docs", json!(rule.docs.len())), ("result", post.clone())],
        );
        ran = json!({"exit": cp.code});
        // D57: documents left out that the digest's "Needs you" line already names are not a failure; the line carries the note
        let (failure, note) = fold_into_attention(&rule, &pend);
        attention_note = note;
        if let Some(f) = failure {
            failures.push(f);
        } else if cp.code != 0 && cp.code != 3 {
            let src = if cp.stderr.trim().is_empty() {
                &cp.stdout
            } else {
                &cp.stderr
            };
            failures.push(format!(
                "run --docs exit {}: {}",
                cp.code,
                short(src.trim().lines().last().unwrap_or(""), 80)
            ));
        }
        run.log("run_docs", &[("docs", json!(complete)), ("exit", json!(cp.code))]);
    }
    // SG-3: before the pack is written and counted
    let closed = finish_autoclose(o, &mut failures);
    run.log(
        "autoclose",
        &[
            ("closed", closed["closed"].clone()),
            (
                "reopened",
                json!(closed["reopened"].as_array().map_or(0, Vec::len)),
            ),
        ],
    );
    let stamp = compact_stamp(now_secs());
    let pack = review_pack_size(o, &expand_user(&o.review_dir).join(&stamp))?;
    let bk_code: u8 = match backup_now(o) {
        Ok(r) if r.get("verify").is_some_and(|v| v["ok"] != true) => 1,
        Ok(_) => 0,
        Err(_) => 2,
    };
    if bk_code != 0 {
        failures.push(format!("closing backup exit {bk_code}"));
    }
    // RS-4: the retention of work_item_responses, after the closing backup (which still holds the rows it deletes)
    let pruned = with_pull_lock(&o.workspace, o.pull_lock_wait, || {
        Ok(crate::postpass::prune_responses(&o.workspace))
    })
    .unwrap_or_else(|e| match e {
        DailyError::Refused(m) | DailyError::Locked(m) => json!({"error": m}),
    });
    if let Some(e) = pruned.get("error") {
        failures.push(format!("prune responses: {}", short(&py_str(e), 80)));
    }
    run.log("prune_responses", &[("result", pruned.clone())]);
    let moved = advance_marks(o, run)?;
    let docs = run.state["docs"].as_array().cloned().unwrap_or_default();
    // HR-0: no row is hidden from the digest for HR terms
    let hidden: Vec<Value> = Vec::new();
    let slips = rows_of_run(
        o,
        "facts.history",
        &json!({"view": "slips", "limit": 500}),
        "changes",
        &docs,
        &hidden,
        |x| x.get("doc_id").cloned().unwrap_or(Value::Null),
    );
    if !complete.is_empty() {
        // ST-1: the clarification queue `tks agent status` reads is analyzed once here, after the run's writes, so the owner's first
        // status after a daily run reads it from the cache instead of scoring every surface pair (8-16 s on live)
        let _ = crate::config::load_config(
            Some(&o.config.to_string_lossy()),
            crate::config::process_env(),
            None,
            &[],
        )
        .and_then(|cfg| cfg.make_client())
        .map(|c| c.call("clarifications.queue", &json!({"limit": 1})));
    }
    let today = local_today();
    let inp = digest_inputs(o, run, &docs, today, None);
    let digest = build_digest(
        run,
        &inp,
        &slips,
        &pack,
        &pend,
        &failures,
        attention_note.as_deref(),
    );
    if digest.get("no_change") == Some(&json!(true)) {
        run.log("digest_no_change", &[("act_on", digest["act_on"].clone())]);
    }
    let mut recall = Value::Null;
    if !no_recall && !complete.is_empty() {
        let r = recall_check(o, &complete)?;
        run.log_map(
            "recall_check",
            r.as_object()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|(k, _)| k != "per_doc")
                .collect(),
        );
        recall = r;
    }
    let mut out = json!({"digest": digest, "ran": ran, "postpass": post, "autoclose": {"closed": closed["closed"], "reopened": closed["reopened"]}, "complete": complete, "incomplete": incomplete, "marks_moved": moved, "recall": recall, "backup_after": bk_code == 0});
    if pruned["deleted"].as_i64().unwrap_or(0) > 0 {
        // only when it deleted something, so a finish that pruned nothing answers as before
        out["responses_pruned"] = pruned["deleted"].clone();
    }
    let _ = std::fs::remove_dir_all(run.tmp());
    run.state["status"] = json!("finished");
    run.state["finished"] = json!(utc_now_iso());
    run.state["finish"] = out.clone();
    run.save()?;
    run.log(
        "finish",
        &[
            ("docs_in", digest["docs_in"].clone()),
            ("failures", json!(failures.len())),
            ("post", digest["post"].clone()),
            ("marks_moved", moved),
        ],
    );
    release_lock(&o.workspace, &run.id());
    Ok(out)
}

/// The drain stops of `tks agent run` that make its outcome `partial` by themselves (`Pipeline::outcome`): a budget, a stop request,
/// a crashed worker or a failing client. None of them is a step the drain cannot do.
const PARTIAL_STOPS: [&str; 7] = [
    "max_steps",
    "max_chars",
    "max_tokens",
    "max_wall",
    "stop_requested",
    "worker_error",
    "client_error",
];

/// D55: what `finish`'s post-pass runs for after the reconcile `run --docs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PostpassRule {
    /// the documents the post-pass (prune, commitment fix rules, anchors) runs for: every document the reconcile completed
    pub docs: Vec<String>,
    /// the documents of `complete` left out because the drain could not do their open model steps
    pub left_out: Vec<String>,
    /// the digest's failure line, if any
    pub failure: Option<String>,
}

/// Did the reconcile `run` end `partial` ONLY because of model steps its drain cannot do (exit 3; no transport: every step it leased
/// was released `cannot_do`, or was already waiting for a person)? Its reconcile must have completed, nothing withheld, no budget, stop
/// request, worker crash or client error, and no release for another reason.
pub(crate) fn only_unanswerable(report: &Value) -> bool {
    let dr = &report["drain"];
    let stopped = dr["stopped_because"].as_str().unwrap_or("");
    let released_ok = dr["counts"]["released"]
        .as_object()
        .is_none_or(|m| m.iter().all(|(k, n)| k == "cannot_do" || n.as_i64() == Some(0)));
    let clean = |k: &str| {
        dr["counts"][k]
            .as_object()
            .is_none_or(|m| m.values().all(|n| n.as_i64() == Some(0)))
    };
    report["outcome"] == "partial"
        && !PARTIAL_STOPS.contains(&stopped)
        && report["reconcile"].is_object()
        && report["reconcile"]["complete"] != false
        && report["docs"]["withheld_hr"].as_i64().unwrap_or(0) == 0
        && released_ok
        && clean("client_errors")
        && clean("worker_crashes")
}

/// D55: the post-pass rule of `finish`. `code` and `report` are the reconcile `run --docs`'s exit and `--json` report; `rows` the
/// per-document status of `complete` read after it (`pending`, `leased`, `needs_attention`; only read on exit 3). Exit 0: every
/// complete document. Exit 3 that [`only_unanswerable`] explains: every complete document except those that still have open or
/// waiting model steps (the reconcile skipped them too), and a failure line naming them. Anything else is a real reconcile failure:
/// no post-pass; exit 3 gets its failure line here, the other exits keep `finish`'s own (`None`).
pub(crate) fn postpass_rule(
    code: i32,
    report: Option<&Value>,
    rows: Option<&[Value]>,
    complete: &[String],
) -> PostpassRule {
    let skip = |failure: Option<String>| PostpassRule {
        docs: Vec::new(),
        left_out: Vec::new(),
        failure,
    };
    if code == 0 {
        return PostpassRule {
            docs: complete.to_vec(),
            left_out: Vec::new(),
            failure: None,
        };
    }
    if code != 3 {
        return skip(None);
    }
    let Some(rep) = report else {
        return skip(Some(
            "run --docs exit 3: no report; the post-pass did not run".into(),
        ));
    };
    let stopped = rep["drain"]["stopped_because"]
        .as_str()
        .unwrap_or("?")
        .to_string();
    let real = || {
        skip(Some(format!(
            "run --docs exit 3: partial (stopped: {stopped}); the post-pass did not run"
        )))
    };
    let Some(rows) = rows.filter(|_| only_unanswerable(rep)) else {
        return real();
    };
    let (docs, left_out) = without_open_steps(complete, rows);
    if left_out.is_empty() {
        return real();
    }
    let failure = format!(
        "run --docs exit 3: {} doc(s) with model steps the drain cannot do ({}); the post-pass ran for the other {}, the next run \
         continues them",
        left_out.len(),
        left_out.iter().take(3).cloned().collect::<Vec<_>>().join(", "),
        docs.len()
    );
    PostpassRule {
        docs,
        left_out,
        failure: Some(failure),
    }
}

/// The documents the digest's "Needs you" line counts: the rows of `pend` (`pending_summary`) with `needs_attention`.
pub(crate) fn attention_ids(pend: &Value) -> std::collections::BTreeSet<String> {
    pend["documents"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r.get("needs_attention").is_some_and(truthy))
        .map(|r| py_str(&r["doc_id"]))
        .collect()
}

/// D57: the failure line `finish` adds for `rule`, and the note for the digest's "Needs you" line. When every document the D55 rule
/// left out is one that line counts (`attention_ids` of `pend`: each waits for a person, who is told there already), the D55 line
/// is not a failure: it is neither printed nor counted, and the "Needs you" line says instead that the post-pass ran for the other
/// documents and the next run continues them. A left-out document the line does not count keeps the D55 failure line as it was.
pub(crate) fn fold_into_attention(rule: &PostpassRule, pend: &Value) -> (Option<String>, Option<String>) {
    let attention = attention_ids(pend);
    if rule.failure.is_none()
        || rule.left_out.is_empty()
        || !rule.left_out.iter().all(|d| attention.contains(d))
    {
        return (rule.failure.clone(), None);
    }
    (
        None,
        Some(format!(
            "the post-pass ran for the other {}, the next run continues them",
            rule.docs.len()
        )),
    )
}

/// `complete` split into the documents with no open or waiting model step in `rows` (`pending`, `leased`, `needs_attention`; a
/// document without a row counts as open) and the others.
pub(crate) fn without_open_steps(complete: &[String], rows: &[Value]) -> (Vec<String>, Vec<String>) {
    let open = |d: &str| {
        rows.iter()
            .find(|r| r.get("doc_id").and_then(Value::as_str) == Some(d))
            .is_none_or(|r| {
                ["pending", "leased", "needs_attention"]
                    .iter()
                    .any(|k| r.get(*k).and_then(Value::as_i64).unwrap_or(0) > 0)
            })
    };
    let (left_out, docs): (Vec<String>, Vec<String>) = complete.iter().cloned().partition(|d| open(d));
    (docs, left_out)
}

/// D55 catch-up, `tks daily postpass [--run RUN]`: the commitment fix rules and the anchors of a FINISHED run whose `finish` skipped
/// or narrowed its post-pass (a reconcile exit before D55), exactly as `finish` runs them ([`crate::postpass::fixes`] until it
/// plans 0, [`crate::postpass::anchors`]), under the pull lock, only while no daily run holds the run lock and no writable server
/// holds the workspace lock. The documents are the
/// run's `complete` ones without an open or waiting model step now, and not pending a redo prune (those are pruned and fixed by the
/// run that reconciles their new answers). Answers `{run_id, docs, left_out, fixes, anchors}` and records it in the run's state
/// (`finish.postpass_catchup`) and log. A second call plans 0 corrections and writes no anchor event. Schema:
/// `spec/schemas/cli/daily_postpass.schema.json`.
fn cmd_postpass(o: &Opts, run: &mut Run) -> R<Value> {
    if lock_path(&o.workspace).exists() {
        return refused(format!(
            "{} exists: a daily run is active; run postpass when none is",
            lock_path(&o.workspace).display()
        ));
    }
    // lock-fix: the fix rules and the anchors write the workspace in process, so a writable server refuses it at once (as `begin`)
    refuse_beside_a_server(&o.workspace)?;
    let complete: Vec<String> = run.state["finish"]["complete"]
        .as_array()
        .into_iter()
        .flatten()
        .map(py_str)
        .collect();
    let redo = crate::redo::pending_docs(&o.workspace);
    let ids: Vec<Value> = complete.iter().map(|d| json!(d)).collect();
    let per = doc_status(o, &ids)?;
    let rows: Vec<Value> = ids
        .iter()
        .filter(|d| !redo.contains(&py_str(d)))
        .map(|d| {
            per.get(&py_str(d))
                .cloned()
                .unwrap_or_else(|| json!({"doc_id": d}))
        })
        .collect();
    let (docs, left_out) = without_open_steps(&complete, &rows);
    let (fx, an) = with_pull_lock(&o.workspace, o.pull_lock_wait, || {
        if docs.is_empty() {
            return Ok((Value::Null, Value::Null));
        }
        Ok((
            crate::postpass::fixes(&o.workspace, &docs, &run.dir),
            crate::postpass::anchors(&o.workspace),
        ))
    })?;
    let out =
        json!({"run_id": run.id(), "docs": docs.len(), "left_out": left_out, "fixes": fx, "anchors": an});
    run.state["finish"]["postpass_catchup"] = out.clone();
    run.save()?;
    run.log(
        "postpass_catchup",
        &[("docs", json!(docs.len())), ("result", out.clone())],
    );
    Ok(out)
}

/// The user's local day (DY-2, `tks_dates::tz::local_day`: `TZ`, else `America/Los_Angeles`).
fn local_today() -> String {
    tks_pull::tz::local_day(now_secs())
}

/// The recall check through MCP, as an agent reads: each new document is listed by `tks_document`, and one of its records is found
/// again by a `tks_search` of its own words.
fn recall_check(o: &Opts, doc_ids: &[String]) -> R<Value> {
    let cmd = o.mcp_cmd.clone().unwrap_or_else(|| {
        let exe = std::env::current_exe().map_or_else(|_| "tks".into(), |p| p.to_string_lossy().to_string());
        vec![exe, s("mcp"), s("--workspace"), o.ws(), s("--read-only")]
    });
    let words_rx = tks_pull::pyrx::Regex::constant(r"[A-Za-z][A-Za-z0-9-]{3,}", 0);
    let mut sess = tks_pull::mcp::Session::start(&cmd).map_err(|e| DailyError::Refused(e.to_string()))?;
    let mut per = Map::new();
    let mut slow = 0f64;
    let res = (|| -> Result<(), tks_pull::mcp::McpError> {
        sess.initialize("tks-daily")?;
        let mut call = |name: &str, args: Value| -> Result<Value, tks_pull::mcp::McpError> {
            let t0 = Instant::now();
            let r = sess.request("tools/call", &json!({"name": name, "arguments": args}))?;
            slow = slow.max(t0.elapsed().as_secs_f64() * 1000.0);
            if let Some(sc) = r.get("structuredContent").filter(|v| truthy(v)) {
                return Ok(sc.clone());
            }
            Ok(last_json(&tks_pull::mcp::text_of(&r)).unwrap_or_else(|| json!({})))
        };
        for d in doc_ids {
            per.insert(d.clone(), probe_doc(&mut call, d, &words_rx)?);
        }
        Ok(())
    })();
    sess.close();
    res.map_err(|e| DailyError::Refused(e.to_string()))?;
    let probed: Vec<&Value> = per
        .values()
        .filter(|v| v.get("probe").is_some_and(truthy))
        .collect();
    let count = |k: &str| probed.iter().filter(|v| v[k] == true).count();
    #[allow(clippy::cast_possible_truncation)]
    Ok(
        json!({"docs": doc_ids.len(), "listed": per.values().filter(|v| v["listed"] == true).count(), "probed": probed.len(),
              "found": count("found"), "outranked": count("outranked"), "missing": count("missing"),
              "slowest_ms": slow.round() as i64, "per_doc": per}),
    )
}

/// How many of a document's record texts the probe tries before it calls the document not found (DY-3).
const PROBE_TEXTS: usize = 3;

/// One document of the recall check (DY-3): listed by `tks_document`; then up to [`PROBE_TEXTS`] of its distinct record texts,
/// each searched by its first six words, until a search lists the document (`found`). A document no search found is searched once
/// more inside itself (`tks_search` with `doc`): its rows are indexed but other documents with the same words rank above it
/// (`outranked`: boilerplate shared by sibling tickets, not a recall failure), or they are not (`missing`: the index lacks them).
fn probe_doc<E>(
    call: &mut impl FnMut(&str, Value) -> Result<Value, E>,
    d: &str,
    words_rx: &tks_pull::pyrx::Regex,
) -> Result<Value, E> {
    let mut got = json!({"listed": false, "probe": null, "found": null});
    let doc = call("tks_document", json!({"doc_id": d}))?;
    got["listed"] = json!(
        doc.get("document")
            .and_then(|x| x.get("doc_id"))
            .and_then(Value::as_str)
            == Some(d)
    );
    let com = call("tks_commitments", json!({"doc": d, "limit": 5}))?;
    let mut texts: Vec<String> = Vec::new();
    for r in com
        .get("commitments")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(t) = r.get("text").filter(|v| truthy(v)).map(py_str)
            && !texts.contains(&t)
        {
            texts.push(t);
        }
    }
    let probes: Vec<String> = texts
        .iter()
        .take(PROBE_TEXTS)
        .map(|t| {
            let tc: Vec<char> = t.chars().collect();
            words_rx
                .find_iter(&tc)
                .iter()
                .take(6)
                .filter_map(|m| m.text(&tc, 0))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|q| !q.is_empty())
        .collect();
    let Some(first) = probes.first() else {
        return Ok(got);
    };
    got["probe"] = json!(first.split(' ').count());
    got["found"] = json!(false);
    for (i, q) in probes.iter().enumerate() {
        let hits = call("tks_search", json!({"text": q, "limit": 20}))?;
        if tks_core::pyjson::dumps(&hits).contains(d) {
            got["found"] = json!(true);
            got["tries"] = json!(i + 1);
            return Ok(got);
        }
    }
    let inside = call("tks_search", json!({"text": first, "limit": 20, "doc": d}))?;
    let indexed = tks_core::pyjson::dumps(&inside).contains(d);
    got["outranked"] = json!(indexed);
    got["missing"] = json!(!indexed);
    got["tries"] = json!(probes.len());
    Ok(got)
}

/// The parsed `tks daily` command line.
#[derive(Debug, Default)]
struct DArgs {
    cmd: String,
    kv: Map<String, Value>,
    keys: Vec<String>,
}

fn parse(argv: &[String]) -> Result<DArgs, String> {
    let mut a = DArgs::default();
    let mut it = argv.iter();
    let flags_only = ["--no-recall-check"];
    let mut seen: Vec<&str> = Vec::new();
    while let Some(x) = it.next() {
        if let Some(name) = x.strip_prefix("--") {
            seen.push(name);
            if !GLOBAL_FLAGS.contains(&name) && !CMDS.iter().any(|c| cmd_flags(c).contains(&name)) {
                // UF-1: no subcommand takes it (refused before it can swallow the next argument as its value)
                return Err(format!("unrecognized arguments: {x}"));
            }
            if flags_only.contains(&x.as_str()) {
                a.kv.insert(name.into(), json!(true));
                continue;
            }
            let v = it
                .next()
                .ok_or_else(|| format!("argument {x}: expected one argument"))?;
            if name == "key" {
                a.keys.push(v.clone());
            } else if a.kv.contains_key(&name.replace('-', "_")) {
                // RX-7's class: a repeated flag was silently its last value; only `--key` takes several (DECISIONS CT-9)
                return Err(format!(
                    "argument {x}: given more than once (only --key may repeat)"
                ));
            }
            a.kv.insert(name.replace('-', "_"), json!(v));
        } else if a.cmd.is_empty() {
            a.cmd.clone_from(x);
        } else {
            return Err(format!("unrecognized arguments: {x}"));
        }
    }
    if !CMDS.contains(&a.cmd.as_str()) {
        return Err(if a.cmd.is_empty() {
            "the following arguments are required: cmd".into()
        } else {
            format!("argument cmd: invalid choice: {:?}", a.cmd)
        });
    }
    // UF-1: a flag the subcommand does not take is refused (a typo such as `--max-item 40` used to fall back to the default)
    let allowed = cmd_flags(&a.cmd);
    let unknown: Vec<String> = seen
        .into_iter()
        .filter(|n| !GLOBAL_FLAGS.contains(n) && !allowed.contains(n))
        .map(|n| format!("--{n}"))
        .collect();
    if !unknown.is_empty() {
        return Err(format!(
            "unrecognized arguments for {}: {} (allowed: {})",
            a.cmd,
            unknown.join(" "),
            GLOBAL_FLAGS
                .iter()
                .chain(allowed)
                .map(|n| format!("--{n}"))
                .collect::<Vec<_>>()
                .join(" ")
        ));
    }
    Ok(a)
}

/// The subcommands of `tks daily`.
const CMDS: [&str; 12] = [
    "begin",
    "candidates",
    "take",
    "drop",
    "make",
    "source",
    "add",
    "pending",
    "finish",
    "digest",
    "abort",
    "postpass",
];

/// The flags every `tks daily` subcommand takes (before or after the subcommand).
const GLOBAL_FLAGS: [&str; 9] = [
    "workspace",
    "config",
    "run-root",
    "run",
    "backup-dest",
    "keep",
    "review-dir",
    "pull-lock-wait",
    "mcp-cmd",
];

/// The flags of one `tks daily` subcommand (the reference's argparse subparsers, plus the Rust-only `--until`).
fn cmd_flags(cmd: &str) -> &'static [&'static str] {
    match cmd {
        "begin" => &["max-items", "lock-max-age-hours"],
        "candidates" => &["source", "since", "until", "max-items"],
        "take" => &["source", "key"],
        "drop" => &["source", "key", "reason"],
        "make" => &["source", "meta", "body-html", "body-text"],
        "source" => &["source", "status", "reason"],
        "finish" => &["no-recall-check"],
        "abort" => &["reason"],
        _ => &[],
    }
}

/// The keys of the `[daily]` table of tks-agent.toml: the defaults of the flags of the same names.
pub const DAILY_KEYS: [&str; 4] = ["run_root", "backup_dest", "review_dir", "keep"];

/// B1: the `[daily]` table of the workspace's tks-agent.toml (`run_root`, `backup_dest`, `review_dir`: strings; `keep`: a
/// non-negative integer), or nothing when the file or the table is absent. Another key or type refuses the run.
pub fn daily_section(config: &Path) -> Result<serde_json::Map<String, Value>, String> {
    let Ok(text) = std::fs::read_to_string(config) else {
        return Ok(serde_json::Map::new());
    };
    let v = tks_pull::toml::loads(&text).map_err(|e| format!("{}: {e}", config.display()))?;
    let Some(d) = v.get("daily") else {
        return Ok(serde_json::Map::new());
    };
    let d = d
        .as_object()
        .ok_or_else(|| format!("{}: [daily] must be a table", config.display()))?;
    for (k, x) in d {
        let ok = match k.as_str() {
            "keep" => x.as_u64().is_some(),
            k if DAILY_KEYS.contains(&k) => x.as_str().is_some_and(|s| !s.trim().is_empty()),
            _ => {
                return Err(format!(
                    "{}: [daily] unknown key {k} (allowed: {})",
                    config.display(),
                    DAILY_KEYS.join(", ")
                ));
            }
        };
        if !ok {
            return Err(format!("{}: [daily] {k} has the wrong type", config.display()));
        }
    }
    Ok(d.clone())
}

/// B2: `begin` refuses a workspace whose sources include an adapter while no site profile is configured (neither `TKS_SITE` nor
/// `config/site.json`): the readings of an organisation's sources would silently use the generic rules. A profile of only
/// `{"version": 1}` says "no organisation words" on purpose and is accepted.
fn check_site_for_adapters(ws: &Path) -> R<()> {
    let (_, specs) = load_specs(ws)?;
    let adapters: Vec<&str> = specs
        .iter()
        .filter(|s| matches!(s.adapter, tks_pull::sources::AdapterKind::Command(_)))
        .map(|s| s.name.as_str())
        .collect();
    if adapters.is_empty() {
        return Ok(());
    }
    match tks_site::load(Some(ws)) {
        Err(e) => Err(DailyError::Refused(format!("site profile: {e}"))),
        Ok((_, tks_site::Origin::None)) => Err(DailyError::Refused(format!(
            "the sources {} use adapters but no site profile is configured: set TKS_SITE or write {} (`{{\"version\": 1}}` for none)",
            adapters.join(", "),
            ws.join("config").join("site.json").display()
        ))),
        Ok(_) => Ok(()),
    }
}

/// `tks daily ...`: prints one JSON object; exit 0 ok, 2 refused, 3 locked.
pub fn main(argv: &[String]) -> u8 {
    let a = match parse(argv) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("tks daily: error: {e}");
            return EXIT_REFUSED;
        }
    };
    let get = |k: &str| a.kv.get(k).map(py_str);
    let ws_raw = get("workspace")
        .or_else(|| std::env::var("TKS_WORKSPACE").ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| "~/tks-ws".into());
    let ws = expand_user(&ws_raw);
    let ws = std::fs::canonicalize(&ws).unwrap_or(ws);
    let config = get("config").map_or_else(|| ws.join("tks-agent.toml"), |c| expand_user(&c));
    // B1: a flag wins, then the `[daily]` table of the workspace's tks-agent.toml, then the built-in default
    let dcfg = match daily_section(&config) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("tks daily: error: {e}");
            return EXIT_REFUSED;
        }
    };
    let pick = |k: &str| get(k).or_else(|| dcfg.get(k).map(py_str));
    let keep = match pick("keep").map(|k| {
        k.parse::<i64>()
            .map_err(|_| ())
            .and_then(|k| if k >= 0 { Ok(k) } else { Err(()) })
    }) {
        None => 14,
        Some(Ok(k)) => k,
        Some(Err(())) => {
            eprintln!("tks daily: error: keep must be a non-negative integer");
            return EXIT_REFUSED;
        }
    };
    let o = Opts {
        config,
        run_root: pick("run_root").map_or_else(|| ws.join("out").join("daily-runs"), |r| expand_user(&r)),
        run: get("run"),
        backup_dest: pick("backup_dest").unwrap_or_else(|| "~/tks-backups".into()),
        keep,
        review_dir: pick("review_dir").unwrap_or_else(|| "~/tks-review".into()),
        pull_lock_wait: get("pull_lock_wait")
            .and_then(|k| k.parse().ok())
            .unwrap_or(900.0),
        mcp_cmd: get("mcp_cmd").map(|c| c.split_whitespace().map(str::to_string).collect()),
        workspace: ws,
    };
    let res = dispatch(&a, &o, &get);
    match res {
        Ok(out) => {
            println!(
                "{}",
                tks_core::pyjson::Dumps::default()
                    .indent(1)
                    .ascii(false)
                    .dumps(&out)
            );
            EXIT_OK
        }
        Err(DailyError::Locked(m)) => {
            println!(
                "{}",
                tks_core::pyjson::dumps(&json!({"locked": true, "message": m}))
            );
            EXIT_LOCKED
        }
        Err(DailyError::Refused(m)) => {
            println!("{}", tks_core::pyjson::dumps(&json!({"error": m})));
            EXIT_REFUSED
        }
    }
}

fn dispatch(a: &DArgs, o: &Opts, get: &dyn Fn(&str) -> Option<String>) -> R<Value> {
    let req = |k: &str| {
        get(k).ok_or_else(|| {
            DailyError::Refused(format!(
                "the following arguments are required: --{}",
                k.replace('_', "-")
            ))
        })
    };
    if a.cmd == "begin" {
        return cmd_begin(
            o,
            get("max_items").and_then(|x| x.parse().ok()).unwrap_or(15),
            get("lock_max_age_hours")
                .and_then(|x| x.parse().ok())
                .unwrap_or(3.0),
        );
    }
    let mut run = pick_run(&o.run_root, o.run.as_deref())?;
    if a.cmd != "digest" && a.cmd != "abort" {
        let finished = run.state.get("status").and_then(Value::as_str) == Some("finished");
        if finished && a.cmd != "finish" && a.cmd != "postpass" {
            return refused(format!(
                "run {} is finished; `begin` starts the next one",
                run.id()
            ));
        }
        if !finished && a.cmd == "postpass" {
            return refused(format!(
                "run {} is not finished; its `finish` runs the post-pass",
                run.id()
            ));
        }
        if !finished {
            check_lock(&o.workspace, &run)?;
        }
    }
    match a.cmd.as_str() {
        "candidates" => cmd_candidates(
            o,
            &mut run,
            &req("source")?,
            get("since").as_deref(),
            get("until").as_deref(),
            get("max_items").and_then(|x| x.parse().ok()),
        ),
        "take" => {
            if a.keys.is_empty() {
                return refused("the following arguments are required: --key");
            }
            cmd_take(o, &mut run, &req("source")?, &a.keys)
        }
        "drop" => {
            // RX-7: every `--key` of the call, as `take` (one key: the single-object answer as before)
            let reason = req("reason")?;
            if a.keys.is_empty() {
                return refused("the following arguments are required: --key");
            }
            let source = req("source")?;
            let mut out = Vec::new();
            // D47: an automation drop is the automation rule's decision: the item is fetched and judged as `take` judges it (an
            // automated item addressed to the owner that carries an instruction is taken; a notification is dropped under the rule)
            let judge = tks_pull::automation::is_automation_reason(&reason)
                && unlisted_keys(&run, &source, &a.keys).is_empty();
            let specs = if judge {
                load_specs(&o.workspace).ok()
            } else {
                None
            };
            for key in &a.keys {
                if let Some((pull_src, specs)) = &specs
                    && let Ok(spec) = tks_pull::sources::find(specs, &source)
                    && !run
                        .items_ref()
                        .get(key)
                        .is_some_and(|p| FINAL.contains(&str_or_empty(p.get("outcome")).as_str()))
                {
                    let it = take_one(o, &mut run, &source, pull_src, spec, key)?;
                    if it.get("outcome").and_then(Value::as_str) != Some("error") {
                        let it = record(
                            &mut run,
                            &source,
                            key,
                            &[("asked_drop", json!(tks_pull::pystr::head(&reason, 120)))],
                        )?;
                        out.push(json!({"key": key, "outcome": it["outcome"], "reason": it.get("reason").cloned().unwrap_or(Value::Null)}));
                        continue;
                    }
                }
                let it = record(
                    &mut run,
                    &source,
                    key,
                    &[
                        ("outcome", json!("dropped")),
                        ("reason", json!(tks_pull::pystr::head(&reason, 120))),
                    ],
                )?;
                out.push(json!({"key": key, "outcome": it["outcome"]}));
            }
            Ok(if out.len() == 1 {
                out.remove(0)
            } else {
                json!({"dropped": out})
            })
        }
        "make" => cmd_make(
            o,
            &mut run,
            &req("source")?,
            &req("meta")?,
            get("body_html").as_deref(),
            get("body_text").as_deref(),
        ),
        "source" => {
            let (src, status) = (req("source")?, req("status")?);
            if !matches!(status.as_str(), "ok" | "skipped" | "error") {
                return refused(format!(
                    "argument --status: invalid choice: {status:?} (choose from 'ok', 'skipped', 'error')"
                ));
            }
            let reason = get("reason");
            {
                let sm = run.source(&src)?;
                sm.insert("status".into(), json!(status));
                if let Some(r) = reason.as_ref().filter(|r| !r.is_empty()) {
                    sm.insert("reason".into(), json!(tks_pull::pystr::head(r, 120)));
                }
            }
            run.save()?;
            run.log(
                "source",
                &[
                    ("source", json!(src)),
                    ("status", json!(status)),
                    ("reason", reason.map_or(Value::Null, Value::from)),
                ],
            );
            Ok(json!({"source": src, "status": status}))
        }
        "add" => cmd_add(o, &mut run),
        "pending" => pending_summary(o, &run),
        "finish" => cmd_finish(o, &mut run, a.kv.contains_key("no-recall-check")),
        "postpass" => cmd_postpass(o, &mut run),
        "digest" => {
            if run.state.get("status").and_then(Value::as_str) != Some("finished") {
                return refused("the run is not finished; `finish` builds the digest");
            }
            Ok(run.state["finish"]["digest"].clone())
        }
        "abort" => {
            let reason = req("reason")?;
            run.log("abort", &[("reason", json!(reason))]);
            Ok(
                json!({"released": release_lock(&o.workspace, &run.id()), "run_id": run.id(), "status": run.state.get("status").cloned().unwrap_or(Value::Null)}),
            )
        }
        _ => refused("unknown command"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sources of the tests' runs: four pulled ones and the drop folder.
    const TEST_SOURCES: [&str; 5] = ["meetings", "email", "tickets", "design", "slack"];
    const TEST_PULLED: [(&str, &str, &str); 4] = [
        ("meetings", "ms", "summary mail"),
        ("email", "em", "mail"),
        ("tickets", "tk", "ticket"),
        ("slack", "sl", "chat thread"),
    ];

    fn test_source_meta() -> Value {
        let mut v: Vec<Value> = TEST_PULLED
            .iter()
            .map(|(n, p, l)| json!({"name": n, "prefix": p, "label": l, "pulled": true}))
            .collect();
        v.insert(
            3,
            json!({"name": "design", "prefix": "dd", "label": "design document", "pulled": false}),
        );
        json!(v)
    }

    /// D44, class `class_iso_times_out_of_range_are_refused_never_panic` (every caller): each reader that turns a date or
    /// time string into seconds in the daily run and the pull side (`chatkey::secs_of_iso` = the adapter `last` and the
    /// drop-folder `since`, `fetched::check_since`, `to_utc_iso`, `parse_iso_z`, `digest::run_secs`, `chatkey::pt_day_bounds`,
    /// `make_doc::local_date`) refuses an out-of-range month, day (common-year 02-29, 02-30, 04-31) or time with its own
    /// refusal, never a panic; the near-misses (2030-12-31T23:59:59Z, 2028-02-29) are accepted by all of them.
    #[test]
    fn class_iso_times_out_of_range_are_refused_never_panic() {
        type Probe = (&'static str, fn(&str) -> bool);
        let caught = |f: &dyn Fn() -> bool| std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).ok();
        // each probe: does the reader ACCEPT the value? (`None` from `caught` = it panicked)
        let iso: [Probe; 5] = [
            ("secs_of_iso", |t| tks_pull::chatkey::secs_of_iso(t).is_some()),
            ("check_since", |t| tks_pull::fetched::check_since(t).is_ok()),
            ("to_utc_iso", |t| to_utc_iso(t).is_some()),
            ("parse_iso_z", |t| parse_iso_z(t).is_some()),
            ("local_date", |t| {
                tks_pull::make_doc::local_date(t, "America/Los_Angeles").is_ok()
            }),
        ];
        let stamp: [Probe; 1] = [("run_secs", |t| crate::digest::run_secs(t).is_some())];
        let day: [Probe; 1] = [("pt_day_bounds", |t| tks_pull::chatkey::pt_day_bounds(t).is_some())];
        let bad_days = [
            "2030-00-10",
            "2030-13-10",
            "2030-99-10",
            "2026-13-45",
            "2030-05-00",
            "2030-05-32",
            "2029-02-29",
            "2031-02-29",
            "2030-02-30",
            "2030-04-31",
        ];
        let bad_times = ["24:00:00", "23:60:00", "23:59:60", "99:99:99"];
        let good = [
            ("2030-12-31", "23:59:59"),
            ("2028-02-29", "12:00:00"),
            ("2029-02-28", "00:00:00"),
            ("2031-04-30", "08:30:15"),
        ];
        let mut bad: Vec<String> = Vec::new();
        let mut check = |probes: &[Probe], t: &str, want: bool| {
            for (name, f) in probes {
                match caught(&|| f(t)) {
                    None => bad.push(format!("{name}({t:?}): PANIC")),
                    Some(got) if got != want => {
                        bad.push(format!("{name}({t:?}): accepted {got}, want {want}"));
                    }
                    Some(_) => {}
                }
            }
        };
        let compact = |d: &str, t: &str| format!("{}T{}Z", d.replace('-', ""), t.replace(':', ""));
        for d in bad_days {
            check(&iso, &format!("{d}T12:00:00Z"), false);
            check(&stamp, &compact(d, "12:00:00"), false);
            check(&day, &d.replace('-', ""), false);
        }
        check(&[iso[1]], "2026-13-45", false);
        for t in bad_times {
            check(&iso, &format!("2030-06-15T{t}Z"), false);
            check(&stamp, &compact("2030-06-15", t), false);
        }
        for (d, t) in good {
            check(&iso, &format!("{d}T{t}Z"), true);
            check(&stamp, &compact(d, t), true);
            check(&day, &d.replace('-', ""), true);
            check(&[iso[1]], d, true);
        }
        assert!(bad.is_empty(), "{} readers wrong:\n{}", bad.len(), bad.join("\n"));
    }

    #[test]
    fn decided_candidates_are_not_offered_again_and_do_not_count_toward_the_limit() {
        let mut out = json!({"source": "email", "dropped": {"automated_sender": 2}, "truncated": false, "candidates": [
            {"key": "a", "last": "2026-12-07T00:00:00+00:00"},
            {"key": "b", "last": "2026-12-07T01:00:00+00:00"},
            {"key": "c", "last": "2026-12-08T00:00:00Z"},
            {"key": "d", "last": "2026-12-09T00:00:00Z"}]});
        // a and b were dropped by an earlier run with these `last`s; c was too, but it has a new message since
        let decided: BTreeMap<String, String> = [
            ("a", "2026-12-07T00:00:00Z"),
            ("b", "2026-12-07T01:00:00Z"),
            ("c", "2026-12-07T05:00:00Z"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        drop_decided(&mut out, &decided, 1);
        assert_eq!(
            out["candidates"],
            json!([{"key": "c", "last": "2026-12-08T00:00:00Z"}])
        );
        assert_eq!(
            out["dropped"],
            json!({"automated_sender": 2, "decided_before": 2, "over_limit": 1})
        );
        assert_eq!(out["truncated"], json!(true));
        let mut none = json!({"candidates": [{"key": "x", "last": "2026-12-07T00:00:00Z"}], "dropped": {}});
        drop_decided(&mut none, &BTreeMap::new(), 15);
        assert_eq!(none["dropped"], json!({}));
        assert_eq!(none["truncated"], json!(false));
    }

    /// D15, class `class_one_parser_reads_candidate_last`: a candidate's `last` is read by one parser. The adapter client accepts a
    /// listing exactly when every `last` is null or read by `to_utc_iso` (the reader the run compares decisions with), so an
    /// accepted item is always recognised as decided by its UTC `last` (never offered again) and moves a cut listing's
    /// `listed_last`; a `last` the run could not read is a protocol error at once. Variants: separators, a space before the time or
    /// the offset, `Z` / `+HH:MM` / `+HHMM` offsets, fractions, date only, trailing text, leading space, partial offsets, the
    /// probed candidate first, in the middle or last among good ones; near misses are the forms the run reads.
    #[test]
    #[allow(clippy::too_many_lines)] // one table
    fn class_one_parser_reads_candidate_last() {
        use std::os::unix::fs::PermissionsExt as _;
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        // (last, the UTC the run reads it as; None = refused)
        let table: [(&str, Option<&str>); 20] = [
            ("2030-03-04T09:15:00Z", Some("2030-03-04T09:15:00Z")),
            ("2031-07-19T22:05:11-08:00", Some("2031-07-20T06:05:11Z")),
            ("2029-11-02T08:00:00+0530", Some("2029-11-02T02:30:00Z")),
            ("2030-03-04", Some("2030-03-04T00:00:00Z")),
            ("2030-03-04 09:15", Some("2030-03-04T09:15:00Z")),
            ("2030-12-31T23:59:59.250Z", Some("2030-12-31T23:59:59Z")),
            ("2029-06-30T12:00:00+00:00", Some("2029-06-30T12:00:00Z")),
            ("2030/03/04 09:00", None),
            ("2030-03-04x09:00", None),
            ("2030-03-04T09-15-00Z", None),
            ("2030-03-04T09:15:00 +08:00", None),
            ("2030-03-04T09:15:00+08", None),
            ("2030-03-04T09:15:00Zmore", None),
            ("2031-01-09T10:00:00+05:30 (IST)", None),
            (" 2030-03-04T09:15:00Z", None),
            ("2030-03-04T09:15:00.Z", None),
            ("2030-03-04T09:15:00+24:00", None),
            ("2029-02-29T10:00:00Z", None),
            ("2030-03-04T24:00:00Z", None),
            ("+2030-03-04", None),
        ];
        let hello =
            r#"{"type":"hello","protocol":"tks-source/1","sources":[{"name":"notes","kinds":["email"]}]}"#;
        let mut bad: Vec<String> = Vec::new();
        for (i, (last, want)) in table.iter().enumerate() {
            let got = to_utc_iso(last);
            if got.as_deref() != *want {
                bad.push(format!("to_utc_iso({last:?}) = {got:?}, want {want:?}"));
            }
            // the probed candidate among two good ones (older than every probe), at position i % 3
            let mut lines = vec![
                json!({"type": "candidate", "key": format!("orrin-{i}-a"), "last": "2029-01-02T03:04:05Z"}),
                json!({"type": "candidate", "key": format!("orrin-{i}-b"), "last": "2029-01-03T03:04:05Z"}),
            ];
            let probe = format!("tamsin-{i}");
            lines.insert(
                i % 3,
                json!({"type": "candidate", "key": probe, "last": last, "title": "Quarrel ledger"}),
            );
            lines.push(json!({"type": "summary", "dropped": {}, "truncated": true}));
            let body: Vec<String> = lines.iter().map(tks_core::pyjson::dumps).collect();
            let p = d.join(format!("adapter-{i}.sh"));
            std::fs::write(
                &p,
                format!("case \"$1\" in\nhello) cat <<'EOF'\n{hello}\nEOF\n;;\nlist) cat <<'EOF'\n{}\nEOF\n;;\nesac\n", body.join("\n")),
            )
            .unwrap();
            // run by the shell, the script only read (mode 0644: never executed itself, so no ETXTBSY while another test forks; D53)
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
            let a = tks_pull::adapter::Adapter::from_config(
                &json!({"type": "command", "argv": ["/bin/sh", p], "timeout_seconds": 20}),
            )
            .unwrap();
            let r = a.list("notes", "2029-01-01", None, d, &d.join("known.json"), None, None);
            match (r, want) {
                (Err(e), None)
                    if e.to_string().contains(&format!(
                        "candidate {probe}: \"last\" must be an ISO time or null"
                    )) => {}
                (Ok(mut out), Some(utc)) => {
                    // decided earlier under its UTC `last`: not offered again, and the cut listing's mark may move to it
                    let decided: BTreeMap<String, String> =
                        [(probe.clone(), (*utc).to_string())].into_iter().collect();
                    drop_decided(&mut out, &decided, 0);
                    let keys: Vec<String> = out["candidates"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|c| str_or_empty(c.get("key")))
                        .collect();
                    if keys.contains(&probe) || out["dropped"]["decided_before"] != json!(1) {
                        bad.push(format!(
                            "{last:?}: decided but offered again: {keys:?} {}",
                            out["dropped"]
                        ));
                    }
                    if out["listed_last"] != json!(utc) || out["truncated"] != json!(true) {
                        bad.push(format!(
                            "{last:?}: listed_last {} truncated {}, want {utc}",
                            out["listed_last"], out["truncated"]
                        ));
                    }
                }
                (r, w) => bad.push(format!(
                    "{last:?} (position {}): listing {r:?}, want the run's reading {w:?}",
                    i % 3
                )),
            }
        }
        assert!(
            bad.is_empty(),
            "{} `last` values read two ways:\n{}",
            bad.len(),
            bad.join("\n")
        );
    }

    #[test]
    fn iso_forms() {
        assert_eq!(
            to_utc_iso("2026-12-08T18:27:50+00:00").as_deref(),
            Some("2026-12-08T18:27:50Z")
        );
        assert_eq!(
            to_utc_iso("2026-12-08T18:27:50.123Z").as_deref(),
            Some("2026-12-08T18:27:50Z")
        );
        assert_eq!(
            to_utc_iso("2026-12-08T10:27:50-08:00").as_deref(),
            Some("2026-12-08T18:27:50Z")
        );
        assert_eq!(to_utc_iso("x"), None);
        assert_eq!(compact_stamp(0), "19700101T000000Z");
    }

    fn opts(ws: &Path) -> Opts {
        Opts {
            workspace: ws.to_path_buf(),
            config: ws.join("tks-agent.toml"),
            run_root: ws.join("runs"),
            run: None,
            backup_dest: String::new(),
            keep: 14,
            review_dir: String::new(),
            pull_lock_wait: 1.0,
            mcp_cmd: None,
        }
    }

    #[allow(clippy::needless_pass_by_value)]
    fn run_of(dir: &Path, sources: Value, items: Value) -> Run {
        let d = dir.join("runs").join("R");
        let _ = std::fs::create_dir_all(&d);
        let mut r = Run::open(&d);
        r.state = json!({"run_id": "R", "status": "open", "started": "2026-12-13T15:00:00Z", "config": "cfg.toml", "items": items, "docs": [],
                         "sources": sources, "windows": {}, "answerers": {"extractor": "R-x", "reviewer": "R-r"},
                         "source_names": TEST_SOURCES, "source_meta": test_source_meta()});
        let _ = r.save();
        r
    }

    fn marks_ws() -> Option<tempfile::TempDir> {
        let t = tempfile::tempdir().ok()?;
        let mut st = json!({"version": 1, "sources": {}});
        for s in TEST_SOURCES {
            st["sources"][s] = json!({"last_pull": "2026-12-10T00:00:00Z", "seen": []});
        }
        pull_state::save(&t.path().join("config").join("pull_state.json"), &st).ok()?;
        Some(t)
    }

    /// PW-1 (pull watermarks, TLA+ `PullWatermarks` `asis_adaptertrunc`), class `class_pw_listing_cut_keeps_truncated_and_bounds_the_mark`:
    /// a listing the adapter cut stays truncated whatever the per-run limit does, and the newest `last` the mark may take is the
    /// newest listed one (decided-before items included) older than every candidate the limit cut. Variants: adapter cut / limit cut /
    /// both / neither, decided-before items older and newer than the cut, several orders; near misses: no cut at all keeps
    /// `truncated` false.
    #[test]
    fn class_pw_listing_cut_keeps_truncated_and_bounds_the_mark() {
        type World<'a> = (bool, usize, &'a [&'a str], bool, Option<&'a str>);
        let c = |k: &str, l: &str| json!({"key": k, "last": l});
        // (adapter truncated, limit, decided keys, want truncated, want listed_last)
        let lst = || {
            vec![
                c("a", "2030-01-01T10:00:00Z"),
                c("b", "2030-01-02T10:00:00Z"),
                c("c", "2030-01-03T10:00:00Z"),
                c("d", "2030-01-04T10:00:00Z"),
            ]
        };
        let worlds: [World; 8] = [
            (true, 0, &[], true, Some("2030-01-04T10:00:00Z")),
            (true, 0, &["a", "b", "c", "d"], true, Some("2030-01-04T10:00:00Z")),
            (false, 2, &[], true, Some("2030-01-02T10:00:00Z")),
            (false, 2, &["a"], true, Some("2030-01-03T10:00:00Z")),
            (true, 2, &["d"], true, Some("2030-01-02T10:00:00Z")),
            (true, 1, &["b"], true, Some("2030-01-02T10:00:00Z")),
            (false, 0, &["a"], false, Some("2030-01-04T10:00:00Z")),
            (false, 9, &[], false, Some("2030-01-04T10:00:00Z")),
        ];
        for (i, (adapter_cut, limit, dec, want_t, want_l)) in worlds.iter().enumerate() {
            let mut out = json!({"candidates": lst(), "truncated": adapter_cut, "dropped": {}});
            let decided: BTreeMap<String, String> = lst()
                .iter()
                .filter(|x| dec.contains(&x["key"].as_str().unwrap_or("")))
                .map(|x| (py_str(&x["key"]), py_str(&x["last"])))
                .collect();
            drop_decided(&mut out, &decided, *limit);
            assert_eq!(out["truncated"], json!(want_t), "world {i}: {out}");
            assert_eq!(out["listed_last"].as_str(), *want_l, "world {i}: {out}");
        }
    }

    /// PW-3 (TLA+ `PullWatermarks` `asis_alllisted`), class `class_pw_mark_never_passes_a_listed_undecided_candidate`: a source whose
    /// listing kept a candidate no item of the run decided keeps its mark, whatever the other items did; PW-1 (`asis_adapterskip`): a
    /// truncated listing whose kept candidates are all decided moves the mark to `listed_last`, even when the run took none (every
    /// listed item was decided before). Near misses: every kept candidate decided moves the mark to the run's start; a per-channel
    /// source is held per channel instead.
    #[test]
    fn class_pw_mark_never_passes_a_listed_undecided_candidate() {
        let Some(t) = marks_ws() else { return };
        let cand = |k: &str| json!({"key": k, "last": "2026-12-12T09:30:00Z"});
        let run = run_of(
            t.path(),
            json!({
                "meetings": {"status": "ok", "listed": true, "truncated": false, "candidates": [cand("m1"), cand("m2")]},
                "email": {"status": "ok", "listed": true, "truncated": false, "candidates": [cand("e1")]},
                "tickets": {"status": "ok", "listed": true, "truncated": true, "candidates": [], "listed_last": "2026-12-11T08:00:00Z"},
                "design": {"status": "ok", "listed": true, "truncated": false, "candidates": [cand("d1")]},
                "slack": {"status": "ok", "listed": true, "truncated": false, "per_channel": true, "candidates": [], "channels": {}}}),
            json!({"m1": {"source": "meetings", "outcome": "written", "doc_id": "ms-1"},
                   "e1": {"source": "email", "outcome": "dropped"},
                   "d1": {"source": "design", "outcome": "excluded"}}),
        );
        let moved = advance_marks(&opts(t.path()), &run).unwrap_or_default();
        assert!(
            moved.get("meetings").is_none(),
            "m2 was listed and never decided: {moved}"
        );
        assert_eq!(moved["email"], "2026-12-13T15:00:00Z", "{moved}");
        assert_eq!(moved["design"], "2026-12-13T15:00:00Z", "{moved}");
        assert_eq!(
            moved["tickets"], "2026-12-11T08:00:00Z",
            "adapter cut, all decided before: {moved}"
        );
        assert_eq!(moved["slack"], "2026-12-13T15:00:00Z", "{moved}");
    }

    #[test]
    fn complete_source_moves_to_run_start_truncated_to_newest_taken() {
        let Some(t) = marks_ws() else { return };
        let run = run_of(
            t.path(),
            json!({
            "meetings": {"status": "ok", "listed": true, "truncated": false, "candidates": []},
            "tickets": {"status": "ok", "listed": true, "truncated": true,
                        "candidates": [{"key": "a", "last": "2026-12-11T10:00:00.5Z"}, {"key": "b", "last": "2026-12-12T09:30:00+00:00"}]},
            "email": {"status": "ok", "listed": false, "candidates": []},
            "design": {"status": "skipped", "reason": "no reader"}}),
            json!({"a": {"source": "tickets", "outcome": "written", "doc_id": "tk-1"}, "b": {"source": "tickets", "outcome": "dropped"}}),
        );
        let moved = advance_marks(&opts(t.path()), &run).unwrap_or_default();
        assert_eq!(
            moved,
            json!({"meetings": "2026-12-13T15:00:00Z", "tickets": "2026-12-12T09:30:00Z"})
        );
        let st = pull_state::load(&t.path().join("config").join("pull_state.json")).unwrap_or_default();
        assert_eq!(st["sources"]["email"]["last_pull"], "2026-12-10T00:00:00Z");
        assert_eq!(st["sources"]["design"]["last_pull"], "2026-12-10T00:00:00Z");
        assert_eq!(st["sources"]["tickets"]["seen"], json!(["tk-1"]));
    }

    /// DY-3, class `class_recall_probe_tells_outranked_from_missing`: the recall check of a revised document whose first records are
    /// boilerplate its sibling tickets share is not a miss. Variants: the second text is distinctive (found on the second try), every
    /// text is shared (outranked: indexed, ranked under siblings), a distinctive first text (found at once), a mail, a meeting and a
    /// chat document, the boilerplate in mid-sentence. Near-misses: a document whose rows the index lacks is `missing` even when its
    /// words match siblings; a document without records is not probed; an unknown id is not listed. Corpus growth: with 5, 25 or 200
    /// siblings an indexed document is never `missing` (with 5 it still fits the first page).
    #[test]
    fn class_recall_probe_tells_outranked_from_missing() {
        let rx = tks_pull::pyrx::Regex::constant(r"[A-Za-z][A-Za-z0-9-]{3,}", 0);
        let shared = "As of 2030-05-02: This ticket was last updated and is associated with open findings.";
        let shared2 = "Team queue quillwork-ops failed the First Reply SLA on this ticket.";
        // (doc, its texts, indexed, expected verdict)
        let cases: Vec<(&str, Vec<String>, bool, &str)> = vec![
            (
                "z-tk-1",
                vec![
                    shared.into(),
                    "Rotate the orrery signing keys in vellum-prod.".into(),
                ],
                true,
                "found",
            ),
            ("z-tk-2", vec![shared.into(), shared2.into()], true, "outranked"),
            (
                "z-tk-3",
                vec![
                    "Draft the Halvard cutover runbook for Bram.".into(),
                    shared.into(),
                ],
                true,
                "found",
            ),
            (
                "z-em-4",
                vec![
                    format!("{} again, per the digest.", shared2.trim_end_matches('.')),
                    shared.into(),
                ],
                true,
                "outranked",
            ),
            (
                "z-mt-5",
                vec![
                    shared.into(),
                    "Nell confirms the storage budget for Corvid.".into(),
                ],
                true,
                "found",
            ),
            (
                "z-sl-6",
                vec![
                    shared2.into(),
                    "Quella ships the importer patch on Thursday.".into(),
                ],
                true,
                "found",
            ),
            ("z-tk-7", vec![shared.into(), shared2.into()], false, "missing"),
            (
                "z-tk-8",
                vec!["Close the ferrule migration ticket.".into()],
                false,
                "missing",
            ),
            ("z-tk-9", vec![], true, "none"),
        ];
        for siblings in [5usize, 25, 200] {
            let mut rows: Vec<(String, String)> = Vec::new();
            for k in 0..siblings {
                rows.push((format!("a-tk-{k:03}"), shared.into()));
                rows.push((format!("a-tk-{k:03}"), shared2.into()));
            }
            for (d, texts, indexed, _) in &cases {
                if *indexed {
                    rows.extend(texts.iter().map(|t| ((*d).to_string(), t.clone())));
                }
            }
            let words = |t: &str| -> std::collections::BTreeSet<String> {
                t.split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                    .filter(|w| w.len() > 3)
                    .map(str::to_lowercase)
                    .collect()
            };
            let mut call = |name: &str, a: Value| -> Result<Value, ()> {
                let d = a
                    .get("doc")
                    .or_else(|| a.get("doc_id"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                Ok(match name {
                    "tks_document" => {
                        let known = cases.iter().any(|c| Some(c.0) == d.as_deref());
                        if known {
                            json!({"document": {"doc_id": d}})
                        } else {
                            json!({"error": "NOT_FOUND"})
                        }
                    }
                    "tks_commitments" => {
                        let texts = cases
                            .iter()
                            .find(|c| Some(c.0) == d.as_deref())
                            .map(|c| c.1.clone())
                            .unwrap_or_default();
                        json!({"commitments": texts.iter().map(|t| json!({"text": t})).collect::<Vec<_>>()})
                    }
                    _ => {
                        let q = words(a["text"].as_str().unwrap_or(""));
                        let mut scored: Vec<(usize, &String)> = rows
                            .iter()
                            .filter(|(doc, _)| d.as_ref().is_none_or(|x| x == doc))
                            .map(|(doc, t)| (words(t).intersection(&q).count(), doc))
                            .filter(|(n, _)| *n > 0)
                            .collect();
                        scored.sort_by_dyn(|x, y| y.0.cmp(&x.0).then(x.1.cmp(y.1)));
                        json!({"rows": scored.iter().take(20).map(|(_, doc)| json!({"doc_id": doc})).collect::<Vec<_>>()})
                    }
                })
            };
            for (d, _, _, want) in &cases {
                let got = probe_doc(&mut call, d, &rx).unwrap_or_default();
                let verdict = if got["found"] == true {
                    "found"
                } else if got["outranked"] == true {
                    "outranked"
                } else if got["missing"] == true {
                    "missing"
                } else {
                    "none"
                };
                // a few siblings leave room in the first page: an outranked document is then simply found
                let ok = verdict == *want || (*want == "outranked" && siblings < 10 && verdict == "found");
                assert!(ok, "{d} with {siblings} siblings: {verdict}, want {want}: {got}");
                assert_eq!(got["listed"], true, "{d}");
            }
            let unknown = probe_doc(&mut call, "z-zz-0", &rx).unwrap_or_default();
            assert_eq!(unknown["listed"], false);
            assert!(unknown["probe"].is_null());
        }
    }

    /// DY-1, class `class_parallel_state_writers_keep_every_item`: N `take`-like writers on one run, each with its own `Run` (as
    /// separate processes), record their items, a source status and their documents at once; every item, status and document
    /// survives. Variants differ in source, key shape, outcome, an error later cleared, and how many records a writer makes.
    /// Near-misses: one writer alone writes exactly its own state (no merge artefact), a key a writer removed stays removed, and
    /// a writer that changed nothing does not undo another's change.
    #[test]
    fn class_parallel_state_writers_keep_every_item() {
        let Ok(t) = tempfile::tempdir() else { return };
        let run = run_of(t.path(), json!({}), json!({}));
        let dir = run.dir.clone();
        let variants: [(&str, &str, &str, usize); 8] = [
            ("tickets", "V2031", "written", 6),
            ("slack", "C0QZXW|1900000000.00", "dropped", 4),
            ("email", "AAMkAD<zq>", "excluded", 7),
            ("tickets", "P2030-", "error-then-written", 5),
            ("meetings", "mtg:2029-03-0", "not_addressed", 3),
            ("slack", "D0VVV|1999999999.1", "written", 8),
            ("email", "msg-quill-", "skipped", 2),
            ("tickets", "T-orrin-", "dropped", 6),
        ];
        std::thread::scope(|sc| {
            for (w, (src, stem, outcome, n)) in variants.iter().enumerate() {
                let dir = dir.clone();
                sc.spawn(move || {
                    let mut r = Run::open(&dir);
                    for j in 0..*n {
                        let key = format!("{stem}{w}{j}");
                        if *outcome == "error-then-written" {
                            let _ = record(
                                &mut r,
                                src,
                                &key,
                                &[("outcome", json!("error")), ("error", json!("refused: x"))],
                            );
                            let _ = record(
                                &mut r,
                                src,
                                &key,
                                &[
                                    ("outcome", json!("written")),
                                    ("doc_file", json!(format!("/tmp/{key}.md"))),
                                ],
                            );
                        } else {
                            let _ = record(&mut r, src, &key, &[("outcome", json!(outcome))]);
                        }
                        if let Some(d) = r.state["docs"].as_array_mut() {
                            d.push(json!(format!("doc-{w}-{j}")));
                        }
                        let _ = r.save();
                    }
                    if let Ok(sm) = r.source(src) {
                        sm.insert(format!("status_w{w}"), json!("ok"));
                    }
                    let _ = r.save();
                });
            }
        });
        let fin = Run::open(&dir).state;
        let items = fin["items"].as_object().cloned().unwrap_or_default();
        let want: usize = variants.iter().map(|v| v.3).sum();
        assert_eq!(items.len(), want, "every recorded item is kept");
        for (w, (src, stem, outcome, n)) in variants.iter().enumerate() {
            for j in 0..*n {
                let it = &items[&format!("{stem}{w}{j}")];
                assert_eq!(it["source"], json!(src));
                let o = if *outcome == "error-then-written" {
                    "written"
                } else {
                    outcome
                };
                assert_eq!(it["outcome"], json!(o));
                assert!(it.get("error").is_none(), "a cleared error stays cleared");
                assert!(
                    fin["docs"]
                        .as_array()
                        .is_some_and(|d| d.contains(&json!(format!("doc-{w}-{j}"))))
                );
            }
            assert_eq!(fin["sources"][src][format!("status_w{w}")], "ok");
        }
        assert_eq!(fin["docs"].as_array().map_or(0, Vec::len), want);
        // near-miss: one writer alone -> byte-identical to its own state
        let mut solo = Run::open(&dir);
        let _ = record(&mut solo, "tickets", "solo-1", &[("outcome", json!("dropped"))]);
        let expect = dumps_sorted_indent(&solo.state) + "\n";
        assert_eq!(
            std::fs::read_to_string(dir.join("state.json")).unwrap_or_default(),
            expect
        );
        // near-miss: a stale writer that changed nothing keeps the newer file
        let stale = Run::open(&dir);
        let mut other = Run::open(&dir);
        let _ = record(&mut other, "tickets", "solo-2", &[("outcome", json!("written"))]);
        let mut stale = stale;
        let _ = stale.save();
        assert_eq!(Run::open(&dir).state["items"]["solo-2"]["outcome"], "written");
        // corpus growth: the claimed fetch stems stay distinct with many writers
        let items_dir = dir.join("tmp").join("items");
        let stems: Vec<String> = std::thread::scope(|sc| {
            let hs: Vec<_> = (0..12)
                .map(|_| sc.spawn(|| claim_stem(&items_dir, "tickets", 1)))
                .collect();
            hs.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        let mut uniq = stems.clone();
        uniq.sort_dyn();
        uniq.dedup();
        assert_eq!(
            uniq.len(),
            12,
            "parallel takes never share a tmp/items stem: {stems:?}"
        );
    }

    /// BR-2, class `class_br_daily_design_doc_is_added_as_design`: every item of the `design` source (the design-document drop
    /// folder) is added with `--kind design`, whatever its file name or date; the other sources' items never are (near misses).
    #[test]
    fn class_br_daily_design_doc_is_added_as_design() {
        let files = [
            "bu-20300214-1a2b3c4d.md",
            "bu-20291130-00000000.md",
            "bu-20310109-ffffffff.md",
            "/tmp/run/tmp/docs/bu-20300704-0badcafe.md",
            "docs/bu-20300303-12345678.md",
            "bu-20300505-abcdef01.md",
        ];
        for f in files {
            assert_eq!(
                add_argv(Some("design"), f.to_string()),
                vec!["--json", "add", f, "--kind", "design"],
                "{f}"
            );
            assert_eq!(
                add_argv(None, f.to_string()),
                vec!["--json", "add", f],
                "no add_kind {f}"
            );
        }
    }

    /// BR-T (debt-pass5): BR-2's class end to end. A drop-folder design document often carries mail header lines (`From:` /
    /// `Subject:`, a pasted review thread), so `add` alone guesses it a mail and gives it an `em-` id. Each variant is written to a
    /// file, its daily `add` arguments ([`add_argv`]) are parsed by the `tks agent` parser and run through `add` against an in-process
    /// workspace: a `design` item gets a `dd-` id and kind `design`, whatever its header lines, wording, author and date. Near misses:
    /// the same files from a mail, ticket or Slack source keep `add`'s guess (`em-` for the ones with a mail header), and a design
    /// document without header lines is `dd-` from the drop folder too.
    #[test]
    #[allow(clippy::unwrap_used)]
    fn class_br_daily_design_doc_with_mail_headers_gets_a_design_id() {
        let tmp = tempfile::tempdir().unwrap();
        let tks = tks_sdk::Tks::create(
            tmp.path().join("ws"),
            &tks_sdk::CreateOptions::default(),
            &tks_sdk::OpenOptions::default(),
        )
        .unwrap();
        let l1 = crate::client::L1::new(Box::new(tks), "inprocess");
        let docs = [
            (
                "From: Ilka Dravenmoor <ilka@example.invalid>\nSubject: Sluice gate redesign\nDate: 2030-02-14\n\n# Sluice gate redesign\n\nThe gate moves to a two-stage seal.\n",
                true,
            ),
            (
                "Subject: RE: Quarn ledger v2 design\nFrom: Pascoe Venn\n\nQuarn ledger v2 keeps one shard per tenant.\n",
                true,
            ),
            (
                "# Halden cache\n\nFrom: Riya Halloway\nSubject: review notes\nDate: 2029-11-30\n\nThe cache is write-through.\n",
                true,
            ),
            (
                "From: ewart.junot@example.invalid\nTo: design-review@example.invalid\nSubject: Tessaly offsite planner\n\nThe planner reads the calendar once a day.\n",
                true,
            ),
            (
                "Subject: Vault rotation\nFrom: Mireille Asante <m@example.invalid>\nCc: Tobiah Kerrow\nDate: 2031-01-09\n\n## Rotation\n\nKeys rotate every 30 days.\n",
                true,
            ),
            (
                "From: Tobiah Kerrow\nSubject: [design] Oriel intake form\n\n| field | owner |\n|---|---|\n| name | intake |\n",
                true,
            ),
            (
                "# Brennick search index\n\nThe index is rebuilt nightly from the ledger.\n",
                false,
            ),
        ];
        let id = |source: &str, v: usize, text: &str| -> (String, String) {
            let f = tmp.path().join(format!("bu-203003{:02}-{source}.md", v + 1));
            std::fs::write(&f, text).unwrap();
            let a = crate::cli::parse(&add_argv(
                (source == "design").then_some("design"),
                f.display().to_string(),
            ))
            .unwrap();
            let r = crate::add::add(
                &l1,
                &crate::add::AddArgs {
                    source: a.positional[0].clone(),
                    kind: a.kind.clone(),
                    date: Some(format!("{}-03-{:02}", 2029 + v % 3, v + 1)),
                    external_key: Some(format!("brt-{source}-{v}")),
                    ..Default::default()
                },
            )
            .unwrap();
            (s(r["doc_id"].as_str().unwrap()), s(r["kind"].as_str().unwrap()))
        };
        for (v, (text, mail_header)) in docs.iter().enumerate() {
            let (did, kind) = id("design", v, text);
            assert!(
                did.starts_with("dd-") && kind == "design",
                "design {v}: {did} {kind}"
            );
            for other in ["email", "tickets", "slack"] {
                let (did, kind) = id(other, v, text);
                if *mail_header {
                    assert!(
                        did.starts_with("em-") && kind == "mail",
                        "{other} {v}: {did} {kind}"
                    );
                } else {
                    assert!(!did.starts_with("em-"), "{other} {v}: {did} {kind}");
                }
            }
        }
    }

    /// SL-6, class `class_slack_channel_marks_move_only_when_handled`: a channel's mark moves to its newest listed ts when every listed
    /// candidate of it was decided; a channel the listing held, or with a candidate nobody decided, keeps its mark; marks never go back;
    /// a candidate decided with the same `last` is not offered again (LV-3), a new reply (new `last`) is.
    #[test]
    fn class_slack_channel_marks_move_only_when_handled() {
        let Some(t) = marks_ws() else { return };
        let path = t.path().join("config").join("pull_state.json");
        let _ = pull_state::update_marks(&path, "slack", &serde_json::from_value(json!({"C0AAAAAA01": "1900000000.000001", "C0BBBBBB01": "1900000000.000001", "C0GGGGGG01": "1999999999.000000"})).unwrap_or_default());
        let sv = json!({"per_channel": true, "status": "ok", "listed": true, "truncated": false,
            "channels": {"C0AAAAAA01": "1900000500.000100", "C0BBBBBB01": "1900000600.000100", "C0CCCCCC01": "1900000700.000100",
                         "C0DDDDDD01": "1900000800.000100", "C0EEEEEE01": "1900000900.000100", "D0FFFFFF01": "1900001000.000100",
                         "C0GGGGGG01": "1900001100.000100"},
            "held": ["C0BBBBBB01"],
            "candidates": [
                {"key": "sl-C0AAAAAA01-1900000500.000100", "last": "2030-03-17T17:21:40Z", "channel": "C0AAAAAA01"},
                {"key": "sl-C0BBBBBB01-20300317", "last": "2030-03-17T17:23:20Z", "channel": "C0BBBBBB01"},
                {"key": "sl-C0CCCCCC01-20300317", "last": "2030-03-17T17:25:00Z", "channel": "C0CCCCCC01"},
                {"key": "sl-C0DDDDDD01-20300317", "last": "2030-03-17T17:26:40Z", "channel": "C0DDDDDD01"},
                {"key": "sl-D0FFFFFF01-1900001000.000100", "last": "2030-03-17T17:30:00Z", "channel": "D0FFFFFF01"}]});
        let items: Map<String, Value> = serde_json::from_value(json!({
            "sl-C0AAAAAA01-1900000500.000100": {"source": "slack", "outcome": "written", "doc_id": "sl-20300317-01"},
            "sl-C0BBBBBB01-20300317": {"source": "slack", "outcome": "dropped"},
            "sl-C0CCCCCC01-20300317": {"source": "slack", "outcome": "excluded"},
            "sl-D0FFFFFF01-1900001000.000100": {"source": "slack", "outcome": "not_addressed"}})).unwrap_or_default();
        let marks = channel_marks(&sv, &items);
        let mut got: Vec<&str> = marks.keys().map(String::as_str).collect();
        got.sort_unstable();
        // A (written), C (excluded), E (no candidate, only noise), F (a DM), G (older than its mark: offered, never moved back below)
        assert_eq!(
            got,
            vec![
                "C0AAAAAA01",
                "C0CCCCCC01",
                "C0EEEEEE01",
                "C0GGGGGG01",
                "D0FFFFFF01"
            ]
        );
        let run = run_of(t.path(), json!({"slack": sv}), Value::Object(items));
        let moved = advance_marks(&opts(t.path()), &run).unwrap_or_default();
        assert_eq!(moved["slack_channels"], 5);
        let st = pull_state::load(&path).unwrap_or_default();
        let ch = &st["sources"]["slack"]["channels"];
        assert_eq!(ch["C0AAAAAA01"], "1900000500.000100");
        assert_eq!(ch["C0BBBBBB01"], "1900000000.000001", "held: unchanged");
        assert!(ch.get("C0DDDDDD01").is_none(), "undecided: no mark");
        assert_eq!(ch["C0GGGGGG01"], "1999999999.000000", "never back");
        assert_eq!(st["sources"]["slack"]["last_pull"], "2026-12-13T15:00:00Z");
        assert_eq!(st["sources"]["slack"]["seen"], json!(["sl-20300317-01"]));
        // a later source update keeps the channel marks
        let _ = pull_state::update(&path, "slack", "2026-12-14T15:00:00Z", &[], false);
        let st = pull_state::load(&path).unwrap_or_default();
        assert_eq!(
            st["sources"]["slack"]["channels"]["C0AAAAAA01"],
            "1900000500.000100"
        );
        // LV-3 on Slack keys: the same `last` is not offered again, a new reply is; the limit counts only what is left
        let mut out = json!({"candidates": [
            {"key": "sl-C0AAAAAA01-1900000500.000100", "last": "2030-03-17T17:21:40Z"},
            {"key": "sl-C0AAAAAA01-1900000400.000100", "last": "2030-03-18T09:00:00Z"},
            {"key": "sl-C0CCCCCC01-20300317", "last": "2030-03-17T17:25:00Z"},
            {"key": "sl-D0FFFFFF01-20300318", "last": "2030-03-18T10:00:00Z"}], "dropped": {}});
        let decided: BTreeMap<String, String> = [
            ("sl-C0AAAAAA01-1900000500.000100", "2030-03-17T17:21:40Z"),
            ("sl-C0AAAAAA01-1900000400.000100", "2030-03-16T09:00:00Z"),
            ("sl-C0CCCCCC01-20300317", "2030-03-17T17:25:00Z"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        drop_decided(&mut out, &decided, 40);
        let keys: Vec<String> = out["candidates"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| str_or_empty(c.get("key")))
            .collect();
        assert_eq!(
            keys,
            vec!["sl-C0AAAAAA01-1900000400.000100", "sl-D0FFFFFF01-20300318"]
        );
        assert_eq!(out["dropped"]["decided_before"], 2);
    }

    #[test]
    fn a_failed_item_keeps_the_window_and_marks_never_go_back() {
        let Some(t) = marks_ws() else { return };
        let run = run_of(
            t.path(),
            json!({"email": {"status": "ok", "listed": true, "candidates": []}}),
            json!({"k": {"source": "email", "outcome": "error", "error": "x"}}),
        );
        assert_eq!(
            advance_marks(&opts(t.path()), &run).unwrap_or_default(),
            json!({})
        );
        let run = run_of(
            t.path(),
            json!({"tickets": {"status": "ok", "listed": true, "truncated": true, "candidates": [{"key": "a", "last": "2026-12-01T00:00:00Z"}]}}),
            json!({"a": {"source": "tickets", "outcome": "skipped"}}),
        );
        assert_eq!(
            advance_marks(&opts(t.path()), &run).unwrap_or_default(),
            json!({})
        );
    }

    /// AR-4, class `class_digest_reads_every_page`: a digest read gets every page of a paged answer, by `next_cursor` (asks) or by
    /// `truncated` + `offset` (history), for page sizes 1 to 7 and 0 to 40 rows; a failed page ends the read with the rows so far; an
    /// answer with no next page is read once. The title is the run's local day and start time (winter and summer, a run past UTC
    /// midnight).
    #[test]
    fn class_digest_reads_every_page() {
        for total in [0usize, 1, 5, 29, 31, 40] {
            for size in 1usize..=7 {
                let rows: Vec<Value> = (0..total).map(|i| json!({"i": i})).collect();
                // cursor pages
                let mut calls = 0;
                let got = all_pages(
                    |a| {
                        calls += 1;
                        let off: usize = a["cursor"].as_str().map_or(0, |c| c[1..].parse().unwrap());
                        let end = (off + size).min(total);
                        let next = (end < total).then(|| format!("o{end}"));
                        Some(json!({"asks": rows[off..end], "next_cursor": next}))
                    },
                    &json!({"limit": 500}),
                    "asks",
                );
                assert_eq!(got, rows, "cursor {total}/{size}");
                assert_eq!(calls, total.div_ceil(size).max(1), "cursor calls {total}/{size}");
                // offset pages
                let got = all_pages(
                    |a| {
                        let off = usize::try_from(a["offset"].as_u64().unwrap_or(0)).unwrap();
                        let end = (off + size).min(total);
                        Some(json!({"changes": rows[off..end], "truncated": end < total}))
                    },
                    &json!({"view": "slips", "limit": 1000}),
                    "changes",
                );
                assert_eq!(got, rows, "offset {total}/{size}");
            }
        }
        // near-misses: a failed second page keeps the first; a page with no next is read once; an empty cursor ends the read
        let mut n = 0;
        let got = all_pages(
            |_| {
                n += 1;
                (n == 1).then(|| json!({"asks": [{"i": 0}], "next_cursor": "o1"}))
            },
            &json!({}),
            "asks",
        );
        assert_eq!(got, vec![json!({"i": 0})]);
        let mut n = 0;
        let got = all_pages(
            |_| {
                n += 1;
                Some(json!({"asks": [{"i": n}], "next_cursor": ""}))
            },
            &json!({}),
            "asks",
        );
        assert_eq!((got.len(), n), (1, 1));
        if tks_pull::tz::user_zone_key() == tks_pull::tz::USER_ZONE {
            for (id, want) in [
                ("20291222T013817Z", "TKS 2029-12-21: 3 to act on"),
                ("20300701T150000Z", "TKS 2030-07-01: 3 to act on"),
                ("20311231T235900Z", "TKS 2031-12-31: 3 to act on"),
                ("20300315T140500Z", "TKS 2030-03-15: 3 to act on"),
            ] {
                assert_eq!(digest_title(id, 3).as_deref(), Some(want), "{id}");
            }
        }
        assert_eq!(digest_title("not-a-stamp", 0), None);
    }

    fn inputs(asks: Vec<Value>, docs: &[&str]) -> crate::digest::Inputs {
        crate::digest::Inputs {
            asks,
            person: "reader".into(),
            docs: docs.iter().map(|d| (*d).to_string()).collect(),
            today: "2026-12-13".into(),
            ..Default::default()
        }
    }

    /// D42 (digest-review), class `class_second_run_of_a_second_gets_its_own_id_and_says_nothing_new`: a `begin` in the same second
    /// as an earlier run (a pinned clock, or two runs in one second) gets `<stamp>-2`, `-3`, ... instead of colliding with the
    /// earlier run's directory (which made `begin` fail and the next `finish` answer the earlier, finished run's digest again); runs
    /// order by stamp then sequence (`-10` after `-9`, after the bare stamp), so `pick_run` takes the newest; the second run reads the
    /// first one's posted digest as a prior of the same day, and with nothing new its digest's first line says "nothing new since
    /// the earlier digest today" and it does not post. Variants: stamps in 2029-2031, 1 to 11 earlier runs in the second, a finished
    /// or never-finished earlier run. Near misses: a stamp a second later (its own bare id; the earlier second's runs are priors but
    /// not the same id); an id that is no stamp (`R`, `x-2`) keeps its order and reads no priors; a run of the same second with a new
    /// ask posts as usual and says nothing of the earlier digest.
    #[test]
    fn class_second_run_of_a_second_gets_its_own_id_and_says_nothing_new() {
        let stamps = ["20290412T233000Z", "20300322T233000Z", "20311107T081502Z"];
        for (v, stamp) in stamps.iter().enumerate() {
            for earlier in [1usize, 2, 11] {
                let Ok(t) = tempfile::tempdir() else { return };
                let root = t.path().join("runs");
                std::fs::create_dir_all(&root).unwrap();
                let mut ids = Vec::new();
                for _ in 0..earlier {
                    let id = new_run_id(&root, stamp);
                    assert!(!ids.contains(&id), "{v}/{earlier}: {id} reused");
                    std::fs::create_dir_all(root.join(&id)).unwrap();
                    let st = json!({"run_id": id, "status": "finished", "finish": {"digest": {"post": true, "lines": [],
                        "listed": {"act": [{"key": "em-1|Send the Halvard tally", "rec_id": "r1", "asked": true, "since": "2029-01-01"}], "changed": []}}}});
                    std::fs::write(root.join(&id).join("state.json"), st.to_string()).unwrap();
                    ids.push(id);
                }
                assert_eq!(ids[0], *stamp, "{v}");
                for (i, id) in ids.iter().enumerate().skip(1) {
                    assert_eq!(*id, format!("{stamp}-{}", i + 1), "{v}");
                }
                // order: the bare stamp, then -2 .. -N numerically; pick_run takes the newest
                let got: Vec<String> = runs(&root)
                    .iter()
                    .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                    .collect();
                assert_eq!(got, ids, "{v}/{earlier}");
                assert_eq!(
                    pick_run(&root, None).unwrap().id(),
                    *ids.last().unwrap(),
                    "{v}/{earlier}"
                );
                // the next run of the second reads every earlier one as a prior of the same day
                let next = new_run_id(&root, stamp);
                assert_eq!(next, format!("{stamp}-{}", earlier + 1));
                let pri = crate::digest::load_priors(&root, &next);
                assert_eq!(pri.len(), earlier, "{v}/{earlier}");
                let day = crate::digest::run_day(stamp).unwrap();
                assert!(pri.iter().all(|p| p.day == day));
                // a run is never its own prior; the first of the second sees none of its own second's later runs
                assert!(
                    crate::digest::load_priors(&root, stamp).is_empty(),
                    "{v}/{earlier}"
                );
                // near miss: a second later is a bare id, and the earlier second's runs are its priors
                let secs = crate::digest::run_secs(stamp).unwrap() + 1;
                let later = compact_stamp(secs);
                assert_eq!(new_run_id(&root, &later), later);
                assert_eq!(crate::digest::load_priors(&root, &later).len(), earlier);
                // near miss: ids that are no stamp
                assert_eq!(crate::digest::run_order("R"), ("R".to_string(), 1));
                assert_eq!(crate::digest::run_order("x-2"), ("x-2".to_string(), 1));
                assert!(crate::digest::load_priors(&root, "R").is_empty());

                // the digest of the next run: nothing new -> says so and does not post; a new ask -> posts as usual
                let mut run = Run::open(&root.join(&next));
                run.state = json!({"run_id": next, "status": "open", "items": {}, "docs": [], "sources": {"email": {"status": "ok"}},
                                   "source_names": ["email"], "source_meta": [], "windows": {}});
                let ask = json!({"rec_id": "r1-b", "text": "Send the Halvard tally", "role": "addressee", "asked_by": "Varga, Ines",
                                 "band": "undated", "source": {"doc_id": "em-1", "date": day}});
                let mut inp = crate::digest::Inputs {
                    asks: vec![ask.clone()],
                    person: "reader".into(),
                    priors: pri.clone(),
                    today: day.clone(),
                    ..Default::default()
                };
                let d = build_digest(
                    &run,
                    &inp,
                    &[],
                    &json!({"questions": 0}),
                    &json!({"documents": []}),
                    &[],
                    None,
                );
                let first = d["lines"][0].as_str().unwrap_or("").to_string();
                assert!(
                    first.starts_with(&format!(
                        "TKS {day}: nothing new since the earlier digest today (1 to act on, 0 changed)."
                    )),
                    "{v}/{earlier}: {first}"
                );
                assert_eq!(
                    (d["post"].clone(), d["no_change"].clone()),
                    (json!(false), json!(true)),
                    "{v}/{earlier}"
                );
                inp.asks.push(json!({"rec_id": "r9", "text": "Book the Ostra review", "role": "addressee", "asked_by": "Varga, Ines",
                                     "band": "undated", "source": {"doc_id": "em-2", "date": day}}));
                inp.docs = ["em-2".to_string()].into_iter().collect();
                let mut items = Map::new();
                items.insert("k".into(), json!({"source": "email", "outcome": "written", "change": "created", "kind": "mail", "doc_id": "em-2"}));
                run.state["items"] = Value::Object(items);
                let d2 = build_digest(
                    &run,
                    &inp,
                    &[],
                    &json!({"questions": 0}),
                    &json!({"documents": []}),
                    &[],
                    None,
                );
                let first2 = d2["lines"][0].as_str().unwrap_or("");
                assert!(!first2.contains("nothing new"), "{v}/{earlier}: {first2}");
                assert_eq!(d2["post"], json!(true), "{v}/{earlier}");
                assert!(d2.get("no_change").is_none());
            }
        }
    }

    #[test]
    fn digest_posts_only_when_it_matters_and_is_bounded() {
        let Ok(t) = tempfile::tempdir() else { return };
        let run = run_of(
            t.path(),
            json!({"meetings": {"status": "ok"}}),
            json!({"k": {"source": "meetings", "outcome": "written", "change": "unchanged"}}),
        );
        let d = build_digest(
            &run,
            &inputs(Vec::new(), &[]),
            &[],
            &json!({"questions": 10}),
            &json!({"documents": []}),
            &[],
            None,
        );
        assert_eq!(
            (d["post"].clone(), d["docs_in"].clone()),
            (json!(false), json!(0))
        );
        let mut items = Map::new();
        for i in 0..4 {
            items.insert(
                format!("k{i}"),
                json!({"source": "email", "outcome": "written", "change": "created", "kind": "mail"}),
            );
        }
        let run = run_of(
            &t.path().join("b"),
            json!({"email": {"status": "ok"}, "tickets": {"status": "error", "reason": "down"}}),
            Value::Object(items),
        );
        let asks: Vec<Value> = (0..9)
            .map(|i| json!({"rec_id": format!("r{i}"), "text": format!("{i} ") + &"x ".repeat(80), "due": "2026-12-20", "band": "upcoming", "role": "addressee",
                            "asked_by": "A", "source": {"doc_id": "em-1", "date": "2026-12-13"}}))
            .chain((0..9).map(|i| json!({"rec_id": format!("c{i}"), "text": format!("closed {i}"), "band": "done", "role": "own",
                                          "source": {"doc_id": "em-0", "date": "2026-12-01"}, "closure": {"state": "done", "doc_id": "em-1", "date": "2026-12-13"}})))
            .collect();
        let slips = vec![
            json!({"subject_name": "P", "old": "2026-12-01", "new": "2026-12-15", "delta_days": 14, "doc_id": "em-1"});
            5
        ];
        let pend = json!({"documents": [{"doc_id": "em-2", "needs_attention": 1, "left": 1}]});
        let fails: Vec<String> = ["f1", "f2", "f3", "f4"]
            .iter()
            .map(|x| (*x).to_string())
            .collect();
        let d = build_digest(
            &run,
            &inputs(asks, &["em-1"]),
            &slips,
            &json!({"questions": 10, "open_total": 50}),
            &pend,
            &fails,
            None,
        );
        let lines: Vec<String> = d["lines"]
            .as_array()
            .map(|a| a.iter().map(py_str).collect())
            .unwrap_or_default();
        assert_eq!(d["post"], json!(true));
        assert!(lines.len() <= DIGEST_MAX_LINES, "{lines:#?}");
        assert!(lines.iter().filter(|l| l.contains("[asked]")).count() >= 3);
        assert!(lines.iter().all(|l| l.chars().count() < 300));
        assert!(
            lines[0].starts_with("TKS 2026-12-13: 9 to act on, 14 changed. 4 docs in (4 mail; 0 revised)."),
            "{}",
            lines[0]
        );
        assert!(lines[1].starts_with("Failures: f1; f2; f3; +1 more"));
        assert!(lines[2].starts_with("Sources: email ok, tickets error (down)"));
        assert!(lines[3].starts_with("Needs you: 1 doc(s)"));
        assert!(
            lines
                .last()
                .is_some_and(|l| l.starts_with("Review (optional): 10 question(s) of 50 open"))
        );
        assert!(lines.iter().any(|l| l.starts_with("Still open: ")));
        let run = run_of(&t.path().join("c"), json!({}), json!({}));
        let d = build_digest(
            &run,
            &inputs(Vec::new(), &[]),
            &[],
            &json!({"questions": 0}),
            &json!({"documents": []}),
            &["source email: down".to_string()],
            None,
        );
        assert_eq!(d["post"], json!(true));
    }

    /// digest-v2 measurement (not in the gate): rebuild the digests of earlier runs from a copy of the store. `DG_RUNS` is a copy of
    /// the run root (each run's `state.json`), `DG_CONFIG` the copy's `tks-agent.toml`, `DG_IDS` the runs to rebuild, oldest first;
    /// each rebuilt digest replaces the copy's `finish.digest`, so the next run reads it as its prior. Writes `DG_OUT` (JSON).
    #[test]
    #[ignore = "measurement on a store copy; DG_RUNS / DG_CONFIG / DG_IDS / DG_OUT"]
    fn measure_digest_rebuild() {
        let (Ok(root), Ok(cfg), Ok(ids), Ok(out)) = (
            std::env::var("DG_RUNS"),
            std::env::var("DG_CONFIG"),
            std::env::var("DG_IDS"),
            std::env::var("DG_OUT"),
        ) else {
            return;
        };
        let root = PathBuf::from(root);
        let cfg = PathBuf::from(cfg);
        let mut o = opts(cfg.parent().unwrap_or(Path::new(".")));
        o.config = cfg;
        o.run_root = root.clone();
        let mut res = Map::new();
        for id in ids.split(',') {
            let mut run = Run::open(&root.join(id));
            let day = crate::digest::run_day(id).unwrap_or_default();
            let docs = run.state["docs"].as_array().cloned().unwrap_or_default();
            let old = Some(run.state["finish"]["digest_v1"].clone())
                .filter(|v| !v.is_null())
                .unwrap_or_else(|| run.state["finish"]["digest"].clone());
            let failures: Vec<String> = old["failures"]
                .as_array()
                .into_iter()
                .flatten()
                .map(py_str)
                .collect();
            let slips = rows_of_run(
                &o,
                "facts.history",
                &json!({"view": "slips", "limit": 500}),
                "changes",
                &docs,
                &[],
                |x| x.get("doc_id").cloned().unwrap_or(Value::Null),
            );
            let t0 = Instant::now();
            let inp = digest_inputs(&o, &run, &docs, day.clone(), Some(&day));
            let d = build_digest(
                &run,
                &inp,
                &slips,
                &old["review_pack"],
                &json!({"documents": []}),
                &failures,
                None,
            );
            if std::env::var("DG_DUMP").is_ok() {
                let _ = std::fs::write(
                    format!("{out}.{id}.asks.json"),
                    dumps_sorted_indent(&json!({"asks": inp.asks, "records": inp.records,
                    "person": inp.person, "docs": inp.docs.iter().collect::<Vec<_>>()})),
                );
            }
            res.insert(id.to_string(), json!({"day": day, "old": old, "new": d, "read_ms": t0.elapsed().as_millis(), "asks_rows": inp.asks.len(),
                                              "records": inp.records.len(), "priors": inp.priors.len()}));
            run.state["finish"]["digest"] = d;
            run.state["finish"]["digest_v1"] = old;
            assert!(run.save().is_ok());
        }
        assert!(std::fs::write(&out, dumps_sorted_indent(&Value::Object(res))).is_ok());
    }

    #[test]
    fn lock_takeover() {
        let Ok(d) = tempfile::tempdir() else { return };
        assert!(take_lock(d.path(), "r1", 3.0).is_ok());
        assert!(matches!(
            take_lock(d.path(), "r1", 3.0),
            Err(DailyError::Locked(_))
        ));
        let stale = take_lock(d.path(), "r2", 0.0);
        assert!(stale.is_ok_and(|s| s.is_some_and(|v| v["run_id"] == "r1")));
        assert!(!release_lock(d.path(), "r1"));
        assert!(release_lock(d.path(), "r2"));
    }

    /// SG-1: the digest's `Sources` line names a pulled source this run listed with no candidate when its newest document (by doc-id
    /// prefix; the window when there is none) is 3+ weekdays old and another pulled source has a newer one; `Sources ok.` then leaves
    /// the header. 8 worlds (each pulled source, 2029-2031, weekends and month ends in the gap, other statuses beside it). Near-misses:
    /// 2 weekdays, a gap that is mostly a weekend, the source had a candidate, every pulled source equally old (a holiday), only
    /// non-pulled prefixes newer, a source marked skipped or in error, design silent, no document and no window.
    #[test]
    fn class_digest_names_a_silent_source() {
        type World<'a> = (
            &'a str,
            Option<&'a str>,
            &'a str,
            &'a str,
            &'a str,
            Option<&'a str>,
        );
        let Ok(t) = tempfile::tempdir() else { return };
        // (silent source, its newest doc (None: none, use the window), window, today, newest of the others, want)
        let worlds: [World; 14] = [
            (
                "meetings",
                Some("2029-03-02"),
                "2029-03-08",
                "2029-03-12",
                "2029-03-09",
                Some("meetings: no summary mail since 03-02"),
            ),
            (
                "email",
                Some("2030-01-29"),
                "2030-02-03",
                "2030-02-04",
                "2030-02-03",
                Some("email: no mail since 01-29"),
            ),
            (
                "tickets",
                Some("2031-06-27"),
                "2031-07-01T07:32:29Z",
                "2031-07-02",
                "2031-07-01",
                Some("tickets: no ticket since 06-27"),
            ),
            (
                "slack",
                Some("2029-12-24"),
                "2029-12-27T16:31:18Z",
                "2029-12-28",
                "2029-12-27",
                Some("slack: no chat thread since 12-24"),
            ),
            (
                "meetings",
                None,
                "2030-05-01",
                "2030-05-06",
                "2030-05-03",
                Some("meetings: no summary mail since 05-01"),
            ),
            (
                "email",
                Some("2031-02-25"),
                "2031-03-01",
                "2031-03-03",
                "2031-02-28",
                Some("email: no mail since 02-25"),
            ),
            // near-misses
            (
                "meetings",
                Some("2029-03-06"),
                "2029-03-08",
                "2029-03-08",
                "2029-03-08",
                None,
            ), // 2 weekdays
            (
                "tickets",
                Some("2030-08-09"),
                "2030-08-12",
                "2030-08-12",
                "2030-08-12",
                None,
            ), // Fri -> Mon: 1 weekday
            (
                "slack",
                Some("2031-04-01"),
                "2031-04-10",
                "2031-04-10",
                "2031-04-01",
                None,
            ), // the others are as old
            ("email", Some("2029-10-01"), "2029-10-10", "2029-10-10", "", None), // no other pulled source has a document
            ("meetings", None, "", "2030-11-20", "2030-11-19", None),            // no document, no window
            (
                "meetings",
                Some("2029-03-02"),
                "2029-03-08",
                "2029-03-12",
                "2029-03-09",
                None,
            ), // skipped (set below)
            (
                "email",
                Some("2030-01-29"),
                "2030-02-03",
                "2030-02-04",
                "2030-02-03",
                None,
            ), // had a candidate (set below)
            (
                "tickets",
                Some("2031-06-27"),
                "2031-07-01",
                "2031-07-02",
                "2031-07-01",
                None,
            ), // in error (set below)
        ];
        for (i, (src, mine, win, today, others, want)) in worlds.iter().enumerate() {
            let mut sources = json!({});
            let mut windows = json!({});
            let mut newest = BTreeMap::new();
            for (s, p, _) in TEST_PULLED {
                sources[s] =
                    json!({"status": "ok", "listed": true, "candidates": [{"key": format!("{s}-k{i}")}]});
                windows[s] = json!(win);
                if s != *src && !others.is_empty() {
                    newest.insert(p.to_string(), (*others).to_string());
                }
            }
            sources[*src] = json!({"status": "ok", "listed": true, "candidates": []});
            if win.is_empty() {
                windows[*src] = Value::Null;
            }
            match i {
                11 => sources[*src]["status"] = json!("skipped"),
                12 => sources[*src]["candidates"] = json!([{"key": "late-one"}]),
                13 => sources[*src]["status"] = json!("error"),
                _ => {}
            }
            // design silent and the non-pulled prefixes newer: never named, never "another source"
            sources["design"] = json!({"status": "ok", "listed": true, "candidates": []});
            if let Some(m) = mine {
                newest.insert(
                    TEST_PULLED
                        .iter()
                        .find(|x| x.0 == *src)
                        .map_or("", |x| x.1)
                        .to_string(),
                    (*m).to_string(),
                );
            }
            newest.insert("dd".into(), "2028-01-05".into());
            if i == 9 {
                newest.insert("dd".into(), (*today).to_string());
            }
            let mut run = run_of(&t.path().join(format!("w{i}")), sources, json!({}));
            run.state["windows"] = windows;
            let mut inp = inputs(Vec::new(), &[]);
            inp.today = (*today).to_string();
            inp.newest = newest;
            let d = build_digest(
                &run,
                &inp,
                &[],
                &json!({"questions": 0}),
                &json!({"documents": []}),
                &[],
                None,
            );
            let lines: Vec<String> = d["lines"].as_array().unwrap().iter().map(py_str).collect();
            let src_line = lines.iter().find(|l| l.starts_with("Sources:"));
            match want {
                Some(w) => {
                    assert_eq!(
                        src_line.map(String::as_str),
                        Some(format!("Sources: {w}").as_str()),
                        "world {i}: {lines:?}"
                    );
                    assert!(!lines[0].contains("Sources ok."), "world {i}: {}", lines[0]);
                }
                None if i == 13 => {
                    let l = src_line.unwrap_or_else(|| panic!("world {i}: {lines:?}"));
                    assert!(!l.contains("no ticket since"), "world {i}: {l}");
                }
                None => {
                    assert!(src_line.is_none(), "world {i}: {lines:?}");
                    assert!(lines[0].contains("Sources ok."), "world {i}: {}", lines[0]);
                }
            }
            assert!(!lines.iter().any(|l| l.contains("design: no")), "world {i}");
        }
        // a failed source and a silent one: both on the one line, the statuses first
        let mut sources = json!({});
        for (s, _, _) in TEST_PULLED {
            sources[s] = json!({"status": "ok", "listed": true, "candidates": [{"key": "k"}]});
        }
        sources["meetings"]["candidates"] = json!([]);
        sources["tickets"] = json!({"status": "error", "reason": "ticket server unavailable"});
        let run = run_of(&t.path().join("both"), sources, json!({}));
        let mut inp = inputs(Vec::new(), &[]);
        inp.today = "2030-09-16".into();
        inp.newest = [("ms", "2030-09-06"), ("em", "2030-09-13")]
            .iter()
            .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
            .collect();
        let d = build_digest(
            &run,
            &inp,
            &[],
            &json!({"questions": 0}),
            &json!({"documents": []}),
            &[],
            None,
        );
        assert!(d["text"].as_str().unwrap().contains(
            "Sources: meetings ok, email ok, tickets error (ticket server unavailable), slack ok; meetings: no summary mail since 09-06"
        ), "{}", d["text"]);
    }

    /// SG-5: the review line of a focused pack says how many questions it offers of how many focused rows and counts the rest in one
    /// clause, and its command keeps the focus; a pack without `focus` (an earlier run's) keeps the old line. 6 packs.
    #[test]
    fn class_digest_review_line_counts_the_focus() {
        let Ok(t) = tempfile::tempdir() else { return };
        let run = run_of(t.path(), json!({"meetings": {"status": "ok"}}), json!({}));
        for (q, open, focus, want) in [
            (
                10,
                6016,
                Some(517),
                Some(
                    "10 of 517 question(s) named in 3+ documents or a likely variant (5499 more in fewer documents not offered)",
                ),
            ),
            (
                0,
                40,
                Some(0),
                Some(
                    "0 of 0 question(s) named in 3+ documents or a likely variant (40 more in fewer documents not offered)",
                ),
            ),
            (
                3,
                3,
                Some(3),
                Some(
                    "3 of 3 question(s) named in 3+ documents or a likely variant (0 more in fewer documents not offered)",
                ),
            ),
            (
                7,
                2031,
                Some(12),
                Some(
                    "7 of 12 question(s) named in 3+ documents or a likely variant (2019 more in fewer documents not offered)",
                ),
            ),
            (10, 6016, None, None),
            (4, 0, None, None),
        ] {
            let mut pack =
                json!({"questions": q, "open_total": if open > 0 { json!(open) } else { Value::Null }});
            if let Some(f) = focus {
                pack["focus"] = json!(f);
            }
            let d = build_digest(
                &run,
                &inputs(Vec::new(), &[]),
                &[],
                &pack,
                &json!({"documents": []}),
                &[],
                None,
            );
            let last: String = d["lines"]
                .as_array()
                .unwrap()
                .last()
                .map(py_str)
                .unwrap_or_default();
            if let Some(w) = want {
                assert_eq!(
                    last,
                    format!("Review (optional): {w}: tks agent --config cfg.toml review 20 --min-docs 3"),
                    "{pack}"
                );
            } else {
                let of = if open > 0 {
                    format!(" of {open} open")
                } else {
                    String::new()
                };
                assert_eq!(
                    last,
                    format!("Review (optional): {q} question(s){of}: tks agent --config cfg.toml review 20"),
                    "{pack}"
                );
            }
        }
    }

    /// SG-7: `take` refuses a key the run's `candidates` did not list for that source, before any fetch, and records nothing (a
    /// stray key once fetched, failed, and held the source's mark). Every source and key form; a key listed for ANOTHER source, a
    /// listed key with a stray one beside it and a source never listed are refused too; listed keys pass the check.
    #[test]
    fn class_take_refuses_a_key_its_candidates_did_not_list() {
        let Ok(t) = tempfile::tempdir() else { return };
        let o = opts(t.path());
        // (source, listed keys, stray key)
        let variants: [(&str, &[&str], &str); 8] = [
            ("meetings", &["AAMkAGQ-zorvell-1", "AAMkAGQ-zorvell-2"], "x"),
            ("email", &["mail:quintrel-2030-04-02"], "mail:quintrel-2030-04-03"),
            ("tickets", &["T2031000417", "Q2029000808"], "T2031000418"),
            (
                "slack",
                &["sl-C0BRAMWYN-1900000000.000100", "sl-C0BRAMWYN-20300611"],
                "sl-C0BRAMWYN-20300612",
            ),
            ("design", &["orrin-design-2029-11.md"], "orrin-design-2029-12.md"),
            ("meetings", &[], "AAMkAGQ-pellow-9"),
            ("email", &["mail:fennick"], "MAIL:FENNICK"),
            ("tickets", &["T-velmora-31"], " T-velmora-31"),
        ];
        for (i, (src, listed, stray)) in variants.iter().enumerate() {
            let cands: Vec<Value> = listed
                .iter()
                .map(|k| json!({"key": k, "last": format!("2030-0{}-1{}T08:00:00Z", 1 + i % 8, i % 9)}))
                .collect();
            let other = if *src == "email" { "tickets" } else { "email" };
            let mut r = run_of(
                &t.path().join(format!("v{i}")),
                json!({*src: {"status": "open", "listed": true, "candidates": cands},
                       other: {"status": "open", "listed": true, "candidates": [{"key": stray, "last": "2031-01-02T00:00:00Z"}]}}),
                json!({}),
            );
            let keys = |v: &[&str]| v.iter().map(|k| (*k).to_string()).collect::<Vec<_>>();
            // listed keys pass the check (what follows is the fetch, not run here)
            assert!(
                unlisted_keys(&r, src, &keys(listed)).is_empty(),
                "{src} {listed:?}"
            );
            for call in [vec![*stray], listed.iter().copied().chain([*stray]).collect()] {
                let res = cmd_take(&o, &mut r, src, &keys(&call));
                let Err(DailyError::Refused(m)) = res else {
                    panic!("variant {i}: {src} {call:?} was not refused: {res:?}")
                };
                assert!(
                    m.contains(&format!("{stray:?}")) && m.contains("not a candidate"),
                    "{m}"
                );
                assert_eq!(
                    Run::open(&r.dir).state["items"],
                    json!({}),
                    "variant {i}: something was recorded"
                );
            }
        }
        // a source this run never listed: every key is refused, naming `candidates`
        let mut r = run_of(&t.path().join("never"), json!({}), json!({}));
        let res = cmd_take(&o, &mut r, "meetings", &["AAMkAGQ-halvard".to_string()]);
        let Err(DailyError::Refused(m)) = res else {
            panic!("{res:?}")
        };
        assert!(
            m.contains("has not listed meetings") && m.contains("candidates --source meetings"),
            "{m}"
        );
    }
}

/// Class-level regression tests (rust-port-common "CLASS-LEVEL REGRESSION TESTS"): a decided candidate is not offered again (LV-3),
/// a repeated flag is never silently reduced to one value (RX-7).
#[cfg(test)]
mod class_tests {
    use super::*;

    fn cand(key: &str, last: &str) -> Value {
        json!({"key": key, "last": last, "title": format!("thread {key}")})
    }

    /// LV-3: a candidate an earlier run decided with the same `last` (whatever the timestamp's written form) is taken out before the
    /// limit and counted; the same key with a newer message, or a new key, is offered; the limit then applies to what is left.
    #[test]
    fn class_decided_candidates_are_not_offered_again() {
        let decided: BTreeMap<String, String> = [
            ("mail:a", "2030-03-02T10:00:00Z"),
            ("mail:b", "2030-03-02T11:30:00Z"),
            ("ticket:7", "2030-03-01T08:00:00Z"),
            ("mail:c", "2030-02-27T23:59:00Z"),
        ]
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
        let same = [
            cand("mail:a", "2030-03-02T10:00:00Z"),
            cand("mail:b", "2030-03-02T03:30:00-08:00"),
            cand("ticket:7", "2030-03-01T08:00:00+00:00"),
            cand("mail:c", "2030-02-28T00:59:00+01:00"),
        ];
        let fresh = [
            cand("mail:a", "2030-03-03T09:00:00Z"),
            cand("mail:z", "2030-03-02T10:00:00Z"),
            cand("ticket:8", "2030-03-01T08:00:00Z"),
            cand("mail:b", "2030-03-02T11:31:00Z"),
        ];
        for order in 0..4 {
            for limit in [0usize, 2, 3, 15] {
                let mut all: Vec<Value> = same.iter().chain(fresh.iter()).cloned().collect();
                all.rotate_left(order);
                let mut out = json!({"candidates": all});
                drop_decided(&mut out, &decided, limit);
                let left: Vec<String> = out["candidates"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|c| format!("{}@{}", c["key"], c["last"]))
                    .collect();
                assert_eq!(
                    out["dropped"]["decided_before"],
                    json!(4),
                    "order {order} limit {limit}: {left:?}"
                );
                let want = if limit == 0 { 4 } else { limit.min(4) };
                assert_eq!(left.len(), want, "order {order} limit {limit}: {left:?}");
                for c in out["candidates"].as_array().unwrap() {
                    assert!(fresh.contains(c), "a decided candidate came back: {c}");
                }
                assert_eq!(out["truncated"], json!(limit > 0 && limit < 4));
            }
        }
        // nothing decided: nothing taken out
        let mut out = json!({"candidates": fresh.to_vec()});
        drop_decided(&mut out, &BTreeMap::new(), 15);
        assert_eq!(out["candidates"].as_array().unwrap().len(), 4);
        assert!(out["dropped"].get("decided_before").is_none());
    }

    /// RX-7: for every `tks daily` subcommand, `--key` given several times keeps every value; any other flag given twice is refused
    /// with a message naming it, never silently its last value.
    #[test]
    fn class_a_repeated_flag_is_never_reduced_to_one_value() {
        let a = |v: &[&str]| v.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        for cmd in ["take", "drop"] {
            for n in 1..=5 {
                let mut argv = a(&[cmd, "--source", "email"]);
                for i in 0..n {
                    argv.extend(a(&["--key", &format!("mail:k{i}")]));
                }
                let got = parse(&argv).unwrap();
                assert_eq!(got.keys.len(), n, "{cmd} with {n} keys");
            }
        }
        for (cmd, flag, v1, v2) in [
            ("drop", "--reason", "automated", "duplicate"),
            ("candidates", "--source", "email", "tickets"),
            ("candidates", "--max-items", "15", "40"),
            ("candidates", "--since", "2030-03-01", "2030-03-02"),
            ("take", "--source", "email", "tickets"),
            ("begin", "--run-root", "/tmp/a", "/tmp/b"),
        ] {
            let argv = a(&[cmd, flag, v1, flag, v2]);
            let err = parse(&argv).err().unwrap_or_else(|| panic!("{argv:?} accepted"));
            assert!(err.contains(flag), "{err}");
        }
    }

    /// UF-1, class `class_an_unknown_flag_is_refused_not_ignored`: every subcommand refuses a flag it does not take (typos, a flag of
    /// another subcommand, an underscore spelling), naming it; every flag it takes, the global flags before or after the subcommand,
    /// the daily SOP's literal command lines, and a value that itself starts with `--` are accepted.
    #[test]
    fn class_an_unknown_flag_is_refused_not_ignored() {
        let a = |v: &[&str]| v.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        let g = ["--workspace", "/tmp/ws-2030", "--run-root", "/tmp/runs-2030"];
        // refused: (subcommand line, the flag the message must name)
        for (line, bad) in [
            (&["begin", "--max-item", "40"][..], "--max-item"),
            (&["begin", "--max_items", "40"][..], "--max_items"),
            (
                &["candidates", "--source", "email", "--sinc", "2030-04-01"][..],
                "--sinc",
            ),
            (&["candidates", "--sources", "tickets"][..], "--sources"),
            (&["take", "--source", "slack", "--keys", "sl-1"][..], "--keys"),
            (
                &["take", "--source", "email", "--key", "mail:q", "--max-items", "3"][..],
                "--max-items",
            ),
            (
                &[
                    "drop",
                    "--source",
                    "email",
                    "--key",
                    "mail:q",
                    "--reasons",
                    "automated",
                ][..],
                "--reasons",
            ),
            (
                &[
                    "make",
                    "--source",
                    "design",
                    "--meta",
                    "m.json",
                    "--body_html",
                    "b.html",
                ][..],
                "--body_html",
            ),
            (
                &["source", "--source", "tickets", "--status", "ok", "--note", "x"][..],
                "--note",
            ),
            (&["add", "--docs", "d-1"][..], "--docs"),
            (&["pending", "--bogus", "1"][..], "--bogus"),
            (&["finish", "--no-recall"][..], "--no-recall"),
            (&["finish", "--allow-hr", "1"][..], "--allow-hr"),
            (&["digest", "--since", "2031-01-01"][..], "--since"),
            (&["abort", "--why", "test"][..], "--why"),
        ] {
            for before in [true, false] {
                let mut argv = if before { a(&g) } else { Vec::new() };
                argv.extend(a(line));
                if !before {
                    argv.extend(a(&g));
                }
                let err = parse(&argv).err().unwrap_or_else(|| panic!("{argv:?} accepted"));
                assert!(
                    err.contains(bad) && err.contains("unrecognized"),
                    "{argv:?}: {err}"
                );
            }
        }
        // accepted (near misses): every flag of each subcommand, globals on either side, a value starting with --
        for line in [
            &["begin", "--max-items", "15", "--lock-max-age-hours", "3"][..],
            &[
                "candidates",
                "--source",
                "slack",
                "--since",
                "2030-04-01",
                "--until",
                "2030-04-02",
                "--max-items",
                "40",
            ][..],
            &["take", "--source", "email", "--key", "mail:a", "--key", "mail:b"][..],
            &[
                "drop",
                "--source",
                "email",
                "--key",
                "mail:a",
                "--reason",
                "--automated notice--",
            ][..],
            &[
                "make",
                "--source",
                "design",
                "--meta",
                "m.json",
                "--body-html",
                "b.html",
            ][..],
            &[
                "make",
                "--source",
                "design",
                "--meta",
                "m.json",
                "--body-text",
                "b.txt",
            ][..],
            &[
                "source",
                "--source",
                "design",
                "--status",
                "skipped",
                "--reason",
                "no Design reader",
            ][..],
            &["add"][..],
            &["pending"][..],
            &["finish", "--no-recall-check"][..],
            &["digest"][..],
            &["abort", "--reason", "test run 2031"][..],
            &[
                "begin",
                "--config",
                "c.toml",
                "--run",
                "20300401T000000Z",
                "--backup-dest",
                "/tmp/b",
                "--keep",
                "3",
            ][..],
            &[
                "pending",
                "--review-dir",
                "/tmp/r",
                "--pull-lock-wait",
                "5",
                "--mcp-cmd",
                "tks mcp",
            ][..],
        ] {
            for before in [true, false] {
                let mut argv = if before { a(&g) } else { Vec::new() };
                argv.extend(a(line));
                if !before {
                    argv.extend(a(&g));
                }
                assert!(parse(&argv).is_ok(), "{argv:?} refused: {:?}", parse(&argv).err());
            }
        }
    }
}
