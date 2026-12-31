//! Drain the work-item pool: lease, ask the model, validate, submit, repeat (docs/sop/drain.md is the same procedure for an
//! agent).
//!
//! Per item, one worker thread each, Level 1 reached only through [`L1::call`]: `tasks.next` under the worker's own id (extraction
//! kinds as `<prefix>-x<i>`, reviews as `<prefix>-r<i>`, so Level 1's independent-review rule holds), the blocked-flag gate for a
//! non-local transport, heartbeats while the model works, the JSON object extracted from the answer (an empty or unusable answer is
//! asked again with a hint), `tasks.submit` with a content-derived idempotency key, repairs with the validator's issues, and releases
//! with the matching reason. Budgets are checked before an item is leased. A run that holds the drain lock (`lock_path`, an exclusive
//! non-blocking `flock`, the same lock the reference takes) is the only live process with its worker ids, so it asks `tasks.next` to
//! hand back the leases those ids still hold (`reclaim_own`): the crash resume.

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};
use tks_core::CollectBTree;
use tks_pull::pyjson::{py_str, str_or_empty, truthy};
use tks_sdk::TksError;

use crate::answers::extract_json;
use crate::client::L1;
use crate::runlog::{ProgressLog, Stats};
use crate::transports::{ModelRequest, ModelTransport};

pub const EXTRACTION_KINDS: [&str; 3] = ["categorize_document", "extract_chunk", "extract_relations"];
pub const REVIEW_KIND: &str = "review_chunk";
const LOST_LEASE: [&str; 2] = ["LEASE_EXPIRED", "LEASE_MISMATCH"];
const CHARS_PER_TOKEN: i64 = 4;

/// `DrainOptions`.
#[derive(Debug, Clone)]
pub struct DrainOptions {
    pub workers: usize,
    pub worker_prefix: String,
    pub lease_seconds: i64,
    pub max_item_tries: i64,
    pub backoff_base: f64,
    pub backoff_max: f64,
    pub poll_seconds: f64,
    pub heartbeat: bool,
    pub heartbeat_interval: Option<f64>,
    pub max_steps: Option<i64>,
    pub max_chars: Option<i64>,
    pub max_tokens: Option<i64>,
    pub max_wall_seconds: Option<f64>,
    pub kinds: Option<Vec<String>>,
    pub doc_ids: Option<Vec<String>>,
    pub blocked_flags: Vec<String>,
    pub wait_for_leases: bool,
    pub debug_dir: Option<PathBuf>,
    pub lock_path: Option<PathBuf>,
    pub run_id: String,
    /// D11: (workspace, daily run id) of `--daily-run`: each worker round refreshes that run's lock (`daily::touch_run_lock`).
    pub daily_run: Option<(PathBuf, String)>,
}

/// `uuid.uuid4().hex[:10]`.
#[must_use]
pub fn new_run_id() -> String {
    use std::io::Read as _;
    let mut b = [0u8; 5];
    if std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .is_err()
    {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        b.copy_from_slice(&n.to_le_bytes()[..5]);
    }
    tks_pull::make_doc::hex_encode(&b)
}

impl Default for DrainOptions {
    fn default() -> Self {
        Self {
            workers: 1,
            worker_prefix: "tks-agent".into(),
            lease_seconds: 900,
            max_item_tries: 3,
            backoff_base: 2.0,
            backoff_max: 60.0,
            poll_seconds: 1.0,
            heartbeat: true,
            heartbeat_interval: None,
            max_steps: None,
            max_chars: None,
            max_tokens: None,
            max_wall_seconds: None,
            kinds: None,
            doc_ids: None,
            blocked_flags: Vec::new(),
            wait_for_leases: false,
            debug_dir: None,
            lock_path: None,
            run_id: new_run_id(),
            daily_run: None,
        }
    }
}

fn f64_of(m: &Map<String, Value>, k: &str, d: f64) -> f64 {
    m.get(k).and_then(Value::as_f64).unwrap_or(d)
}

#[allow(clippy::cast_possible_truncation)]
fn i64_of(m: &Map<String, Value>, k: &str, d: i64) -> i64 {
    m.get(k)
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
        .unwrap_or(d)
}

impl DrainOptions {
    /// `DrainOptions.from_config(drain, budget, safety)`.
    #[must_use]
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn from_config(
        drain: &Map<String, Value>,
        budget: &Map<String, Value>,
        safety: &Map<String, Value>,
    ) -> Self {
        let opt_i = |k: &str| {
            budget
                .get(k)
                .filter(|v| !v.is_null())
                .map(|v| v.as_i64().unwrap_or_else(|| v.as_f64().unwrap_or(0.0) as i64))
        };
        Self {
            workers: i64_of(drain, "workers", 1).max(1) as usize,
            lease_seconds: i64_of(drain, "lease_seconds", 900),
            max_item_tries: i64_of(drain, "max_item_tries", 3),
            backoff_base: f64_of(drain, "backoff_base_seconds", 2.0),
            backoff_max: f64_of(drain, "backoff_max_seconds", 60.0),
            poll_seconds: f64_of(drain, "poll_seconds", 1.0),
            heartbeat: drain.get("heartbeat").is_none_or(truthy),
            max_steps: opt_i("max_steps"),
            max_chars: opt_i("max_chars"),
            max_tokens: opt_i("max_tokens"),
            max_wall_seconds: budget.get("max_wall_seconds").and_then(Value::as_f64),
            // HR-0: `safety.allow_hr` is accepted and ignored (it only ever opened the possible_hr gate, which is gone)
            blocked_flags: safety
                .get("blocked_flags")
                .filter(|v| truthy(v))
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |a| {
                    a.iter().map(py_str).filter(|f| f != "possible_hr").collect()
                }),
            debug_dir: safety
                .get("debug_dir")
                .filter(|v| truthy(v))
                .map(|v| crate::config::expand_user(&py_str(v))),
            ..Self::default()
        }
    }
}

/// `DrainResult`.
#[derive(Debug, Clone)]
pub struct DrainResult {
    pub stopped_because: String,
    pub counts: Value,
    pub wall_seconds: f64,
    pub restricted_docs: Vec<String>,
    pub flagged_outside: usize,
    /// agent-ux AU-2: the documents with at least one step accepted by this drain, sorted. The drain does not reconcile (the
    /// reference's `drain` is the model loop alone; `run` is plan -> drain -> reconcile -> apply), so these are not in recall until
    /// `tks agent run --docs <ids>` reconciles them. Not part of [`DrainResult::to_dict`] (the run report keeps its shape).
    pub accepted_docs: Vec<String>,
}

impl DrainResult {
    #[must_use]
    pub fn to_dict(&self) -> Value {
        json!({"stopped_because": self.stopped_because, "wall_seconds": (self.wall_seconds * 1000.0).round() / 1000.0, "counts": self.counts,
               "restricted_docs": self.restricted_docs, "flagged_outside_selection": self.flagged_outside})
    }
}

/// `json.dumps(x, sort_keys=True, separators=(",", ":"), ensure_ascii=True, default=str)`.
#[must_use]
pub fn canon(x: &Value) -> String {
    tks_core::pyjson::Dumps::compact().sorted(true).dumps(x)
}

/// The prompt plus what Level 1 said was wrong with the previous answer.
#[must_use]
pub fn repair_prompt(prompt: &str, previous: &Value, issues: &[Value]) -> String {
    let mut lines = Vec::new();
    for i in issues.iter().take(40) {
        let fix = i
            .get("fix")
            .and_then(Value::as_object)
            .and_then(|f| f.get("instruction"))
            .filter(|v| truthy(v))
            .map(py_str);
        let wherep = i
            .get("path")
            .filter(|v| truthy(v))
            .map_or_else(String::new, |p| format!(" at {}", py_str(p)));
        let code = i
            .get("code")
            .filter(|v| truthy(v))
            .map_or_else(|| "ISSUE".to_string(), py_str);
        let msg =
            i.get("message").map_or_else(
                String::new,
                |m| if m.is_null() { "None".into() } else { py_str(m) },
            );
        let tail = match &fix {
            Some(f) if Some(f.as_str()) != i.get("message").and_then(Value::as_str) => format!(" Fix: {f}"),
            _ => String::new(),
        };
        lines.push(format!("- {code}{wherep}: {msg}{tail}"));
    }
    let mut prev = canon(previous);
    if tks_pull::pystr::clen(&prev) > 20_000 {
        prev = tks_pull::pystr::head(&prev, 20_000) + " ...(truncated)";
    }
    format!(
        "{prompt}\n\n# YOUR PREVIOUS ANSWER WAS REJECTED\nYour previous answer:\n{prev}\n\nThe validator reported:\n{}\n\nReply with the corrected, COMPLETE answer: one strict JSON object and nothing else.",
        lines.join("\n")
    )
}

#[must_use]
pub fn retry_hint(prompt: &str, why: &str) -> String {
    format!(
        "{prompt}\n\n# YOUR PREVIOUS REPLY COULD NOT BE USED\n{why}. Reply with ONE strict JSON object (the answer format above) and nothing else; do not reply with an empty object."
    )
}

/// `doc_id` -> flags, from `documents.list` (only flagged documents are listed) and `documents.get` for a document not seen yet.
#[derive(Debug)]
pub struct FlagCache<'a> {
    client: &'a L1,
    inner: Mutex<FlagState>,
}

#[derive(Debug, Default)]
struct FlagState {
    flags: BTreeMap<String, BTreeSet<String>>,
    loaded: bool,
    checked: BTreeSet<String>,
    all: Option<Vec<String>>,
}

pub const DOC_FLAGS: [&str; 4] = ["possible_hr", "sensitive", "draft", "generated"];

fn flag_set(v: Option<&Value>) -> BTreeSet<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().map(py_str).collect())
        .unwrap_or_default()
}

impl<'a> FlagCache<'a> {
    #[must_use]
    pub fn new(client: &'a L1) -> Self {
        Self {
            client,
            inner: Mutex::new(FlagState::default()),
        }
    }

    fn list(&self, extra: &Map<String, Value>) -> Result<Vec<Value>, TksError> {
        let mut out = Vec::new();
        let mut cursor: Option<Value> = None;
        loop {
            let mut args = Map::new();
            args.insert("limit".into(), json!(200));
            args.extend(extra.clone());
            if let Some(c) = &cursor {
                args.insert("cursor".into(), c.clone());
            }
            let r = self.client.call("documents.list", &Value::Object(args))?;
            out.extend(
                r.get("items")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
            );
            cursor = r.get("next_cursor").filter(|v| truthy(v)).cloned();
            if cursor.is_none() {
                return Ok(out);
            }
        }
    }

    pub fn load(&self) -> Result<(), TksError> {
        let mut extra = Map::new();
        extra.insert("flags_any".into(), json!(DOC_FLAGS));
        let items = self.list(&extra)?;
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        g.flags = items
            .iter()
            .map(|it| (str_or_empty(it.get("doc_id")), flag_set(it.get("flags"))))
            .collect_btree();
        g.loaded = true;
        g.checked.clear();
        Ok(())
    }

    fn loaded(&self) -> bool {
        self.inner.lock().is_ok_and(|g| g.loaded)
    }

    /// The flags of one document (the first question about it asks Level 1 for that document).
    pub fn of(&self, doc_id: &str) -> Result<BTreeSet<String>, TksError> {
        if !self.loaded() {
            self.load()?;
        }
        let checked = self.inner.lock().is_ok_and(|g| g.checked.contains(doc_id));
        if !checked {
            let fl = if let Ok(r) = self.client.call("documents.get", &json!({"doc_id": doc_id})) {
                flag_set(r.get("document").and_then(|d| d.get("flags")))
            } else {
                self.load()?;
                self.inner
                    .lock()
                    .map(|g| g.flags.get(doc_id).cloned().unwrap_or_default())
                    .unwrap_or_default()
            };
            let mut g = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            g.checked.insert(doc_id.to_string());
            if fl.is_empty() {
                g.flags.remove(doc_id);
            } else {
                g.flags.insert(doc_id.to_string(), fl);
            }
        }
        Ok(self
            .inner
            .lock()
            .map(|g| g.flags.get(doc_id).cloned().unwrap_or_default())
            .unwrap_or_default())
    }

    /// The documents that carry one of `flags`.
    pub fn with_any(&self, flags: &[String]) -> Result<BTreeSet<String>, TksError> {
        if !self.loaded() {
            self.load()?;
        }
        let g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(g.flags
            .iter()
            .filter(|(_, f)| flags.iter().any(|x| f.contains(x)))
            .map(|(d, _)| d.clone())
            .collect())
    }

    pub fn all_ids(&self) -> Result<Vec<String>, TksError> {
        if let Some(a) = self.inner.lock().ok().and_then(|g| g.all.clone()) {
            return Ok(a);
        }
        let items = self.list(&Map::new())?;
        let set: BTreeSet<String> = items.iter().map(|it| str_or_empty(it.get("doc_id"))).collect();
        let v: Vec<String> = set.into_iter().collect();
        if let Ok(mut g) = self.inner.lock() {
            g.all = Some(v.clone());
        }
        Ok(v)
    }
}

/// A stop request shared by the workers.
#[derive(Debug, Default)]
struct StopState {
    reason: Option<String>,
}

#[derive(Debug, Default)]
struct Counters {
    steps_reserved: i64,
    in_flight: i64,
    processing: i64,
    seq: BTreeMap<String, i64>,
}

/// The drain.
pub struct Drain<'a> {
    client: &'a L1,
    transport: &'a dyn ModelTransport,
    pub o: DrainOptions,
    log: &'a ProgressLog,
    pub stats: Stats,
    flags: FlagCache<'a>,
    stop_flag: AtomicBool,
    stop: Mutex<StopState>,
    c: Mutex<Counters>,
    deadline: Mutex<Option<Instant>>,
    restricted: Mutex<BTreeSet<String>>,
    flagged_outside: Mutex<usize>,
    eligible: Mutex<Option<Vec<String>>>,
    reclaim_own: AtomicBool,
    accepted_docs: Mutex<BTreeSet<String>>,
}

impl std::fmt::Debug for Drain<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Drain")
            .field("o", &self.o)
            .finish_non_exhaustive()
    }
}

enum Submitted {
    Accepted,
    Rejected(Vec<Value>, i64, Option<Value>),
    NotIndependent(String),
    Done,
}

impl<'a> Drain<'a> {
    #[must_use]
    pub fn new(
        client: &'a L1,
        transport: &'a dyn ModelTransport,
        opts: DrainOptions,
        log: &'a ProgressLog,
    ) -> Self {
        Self {
            client,
            transport,
            o: opts,
            log,
            stats: Stats::default(),
            flags: FlagCache::new(client),
            stop_flag: AtomicBool::new(false),
            stop: Mutex::new(StopState::default()),
            c: Mutex::new(Counters::default()),
            deadline: Mutex::new(None),
            restricted: Mutex::new(BTreeSet::new()),
            flagged_outside: Mutex::new(0),
            eligible: Mutex::new(None),
            reclaim_own: AtomicBool::new(false),
            accepted_docs: Mutex::new(BTreeSet::new()),
        }
    }

    /// Ask for a graceful stop (in-flight items finish).
    pub fn stop(&self, reason: &str) {
        self.set_stop(reason);
    }

    #[must_use]
    pub fn stopping(&self) -> bool {
        self.stop_flag.load(Ordering::SeqCst)
    }

    fn set_stop(&self, reason: &str) {
        if let Ok(mut s) = self.stop.lock()
            && s.reason.is_none()
        {
            s.reason = Some(reason.to_string());
        }
        self.stop_flag.store(true, Ordering::SeqCst);
    }

    fn sleep(secs: f64) {
        if secs > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(secs));
        }
    }

    pub fn run(&self) -> DrainResult {
        let t0 = Instant::now();
        if let Ok(mut d) = self.deadline.lock() {
            *d = self
                .o
                .max_wall_seconds
                .map(|s| t0 + Duration::from_secs_f64(s.max(0.0)));
        }
        if let Err(e) = self.prepare_scope() {
            self.stats.inc_key("client_errors", &e.code);
        }
        let lock = self.take_lock();
        let res = self.run_workers(t0);
        drop(lock);
        res
    }

    fn take_lock(&self) -> Option<std::fs::File> {
        self.reclaim_own.store(false, Ordering::SeqCst);
        let p = self.o.lock_path.as_ref()?;
        if let Some(parent) = p.parent() {
            use std::os::unix::fs::DirBuilderExt;
            let _ = std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent);
        }
        let fh = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(p)
            .ok()?;
        if fh.try_lock().is_err() {
            self.log.event(
                "warning",
                &[(
                    "what",
                    json!("another run holds the drain lock; leases of its workers are waited for"),
                )],
            );
            return None;
        }
        self.reclaim_own.store(true, Ordering::SeqCst);
        Some(fh)
    }

    fn run_workers(&self, t0: Instant) -> DrainResult {
        let n = self.o.workers.max(1);
        let done = AtomicBool::new(false);
        std::thread::scope(|s| {
            let hs: Vec<_> = (0..n).map(|i| s.spawn(move || self.worker(i))).collect();
            let watcher = s.spawn(|| {
                while !done.load(Ordering::SeqCst) {
                    self.check_wall();
                    std::thread::sleep(Duration::from_millis(50));
                }
            });
            for h in hs {
                let _ = h.join();
            }
            done.store(true, Ordering::SeqCst);
            let _ = watcher.join();
        });
        let reason = self
            .stop
            .lock()
            .ok()
            .and_then(|s| s.reason.clone())
            .unwrap_or_else(|| "drained".into());
        let res = DrainResult {
            stopped_because: reason,
            counts: self.stats.snapshot(),
            wall_seconds: t0.elapsed().as_secs_f64(),
            restricted_docs: self
                .restricted
                .lock()
                .map(|r| r.iter().cloned().collect())
                .unwrap_or_default(),
            flagged_outside: self.flagged_outside.lock().map_or(0, |g| *g),
            accepted_docs: self
                .accepted_docs
                .lock()
                .map(|d| d.iter().cloned().collect())
                .unwrap_or_default(),
        };
        self.log.event(
            "stop",
            &[
                ("reason", json!(res.stopped_because)),
                ("steps", json!(self.stats.get("steps_leased"))),
            ],
        );
        res
    }

    fn blocked(&self) -> bool {
        !self.transport.local()
    }

    fn prepare_scope(&self) -> Result<(), TksError> {
        let mut restricted = BTreeSet::new();
        let mut outside = 0;
        if self.blocked() {
            let flagged = self.flags.with_any(&self.o.blocked_flags)?;
            restricted = match &self.o.doc_ids {
                Some(d) if !d.is_empty() => flagged.iter().filter(|x| d.contains(x)).cloned().collect(),
                _ => flagged.clone(),
            };
            outside = flagged.difference(&restricted).count();
            if !restricted.is_empty() {
                self.log.event(
                    "warning",
                    &[
                        ("what", json!("documents withheld from a non-local transport")),
                        ("docs", json!(restricted.len())),
                    ],
                );
            }
        }
        let eligible = match &self.o.doc_ids {
            Some(d) if !d.is_empty() => {
                Some(d.iter().filter(|x| !restricted.contains(*x)).cloned().collect())
            }
            _ => None,
        };
        *self
            .restricted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = restricted;
        *self
            .flagged_outside
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = outside;
        *self
            .eligible
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = eligible;
        Ok(())
    }

    fn check_wall(&self) {
        if self
            .deadline
            .lock()
            .ok()
            .and_then(|d| *d)
            .is_some_and(|d| Instant::now() >= d)
        {
            self.set_stop("max_wall");
        }
    }

    fn budget_exhausted(&self) -> bool {
        self.check_wall();
        let chars = self.stats.get("chars_sent") + self.stats.get("chars_received");
        if self.o.max_chars.is_some_and(|m| chars >= m) {
            self.set_stop("max_chars");
        }
        if self
            .o
            .max_tokens
            .is_some_and(|m| chars.div_euclid(CHARS_PER_TOKEN) >= m)
        {
            self.set_stop("max_tokens");
        }
        self.stopping()
    }

    fn next_key(&self, worker_id: &str) -> String {
        let n = {
            let mut c = self.c.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let e = c.seq.entry(worker_id.to_string()).or_insert(0);
            *e += 1;
            *e
        };
        let tail: String = worker_id
            .chars()
            .rev()
            .take(30)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        format!("{}-{tail}-{n}", self.o.run_id)
    }

    fn call(&self, operation: &str, args: &Value) -> Result<Value, TksError> {
        let tries = 5;
        let mut i = 0;
        loop {
            match self.client.call(operation, args) {
                Ok(v) => return Ok(v),
                Err(e) => {
                    if !e.retryable || i == tries - 1 || (self.stopping() && operation == "tasks.next") {
                        return Err(e);
                    }
                    self.stats.inc("client_retries");
                    if self.o.backoff_base != 0.0 {
                        #[allow(clippy::cast_precision_loss)]
                        let base = e.retry_after_seconds.map_or(self.o.backoff_base, |s| s as f64);
                        let base = if base == 0.0 { self.o.backoff_base } else { base };
                        Self::sleep(self.o.backoff_max.min(base * 1.5f64.powi(i)));
                    }
                    i += 1;
                }
            }
        }
    }

    fn lease_from(
        &self,
        worker_id: &str,
        kinds: &[&str],
    ) -> Result<(Option<Value>, Option<String>), TksError> {
        let mut args = Map::new();
        args.insert("worker".into(), json!({"id": worker_id, "kind": "agent"}));
        args.insert("kinds".into(), json!(kinds));
        args.insert("max_items".into(), json!(1));
        args.insert("lease_seconds".into(), json!(self.o.lease_seconds));
        args.insert("idempotency_key".into(), json!(self.next_key(worker_id)));
        let eligible = self.eligible.lock().ok().and_then(|e| e.clone());
        if let Some(docs) = eligible {
            if docs.is_empty() {
                return Ok((None, Some("nothing_pending".into())));
            }
            let start = rotation(worker_id, docs.len());
            let rot: Vec<String> = docs[start..]
                .iter()
                .chain(docs[..start].iter())
                .cloned()
                .collect();
            args.insert("doc_ids".into(), json!(rot));
        } else {
            let r = self
                .restricted
                .lock()
                .map(|r| r.iter().cloned().collect::<Vec<_>>())
                .unwrap_or_default();
            if !r.is_empty() {
                args.insert("exclude_doc_ids".into(), json!(r));
            }
        }
        if self.reclaim_own.load(Ordering::SeqCst) {
            args.insert("reclaim_own".into(), json!(true));
        }
        let r = self.call("tasks.next", &Value::Object(args))?;
        let items = r
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(match items.into_iter().next() {
            Some(it) => (Some(it), None),
            None => (None, r.get("empty_reason").filter(|v| !v.is_null()).map(py_str)),
        })
    }

    fn worker(&self, idx: usize) {
        let o = &self.o;
        let (xid, rid) = (
            format!("{}-x{idx}", o.worker_prefix),
            format!("{}-r{idx}", o.worker_prefix),
        );
        let want = o.kinds.clone();
        let ext: Vec<&str> = EXTRACTION_KINDS
            .iter()
            .copied()
            .filter(|k| want.as_ref().is_none_or(|w| w.iter().any(|x| x == k)))
            .collect();
        let rev: Vec<&str> = if want.as_ref().is_none_or(|w| w.iter().any(|x| x == REVIEW_KIND)) {
            vec![REVIEW_KIND]
        } else {
            vec![]
        };
        let mut idle = 0i32;
        while !self.stopping() {
            // D11: one touch of the daily run's lock per round, so a long extraction never looks like a dead run
            if let Some((ws, run)) = &o.daily_run {
                let _ = crate::daily::touch_run_lock(ws, run);
            }
            if self.budget_exhausted() {
                break;
            }
            let reserved = {
                let mut c = self.c.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if o.max_steps.is_some_and(|m| c.steps_reserved >= m) {
                    false
                } else {
                    c.steps_reserved += 1;
                    c.in_flight += 1;
                    true
                }
            };
            if !reserved {
                self.set_stop("max_steps");
                break;
            }
            let mut item = None;
            let mut wid = String::new();
            let mut why: Option<String> = None;
            let leased = (|| -> Result<(), TksError> {
                if !ext.is_empty() {
                    let (it, w) = self.lease_from(&xid, &ext)?;
                    item = it;
                    why = w;
                    wid.clone_from(&xid);
                }
                if item.is_none() && !rev.is_empty() {
                    let (it, w2) = self.lease_from(&rid, &rev)?;
                    item = it;
                    wid.clone_from(&rid);
                    if why.is_none() || why.as_deref() == Some("nothing_pending") {
                        why = w2;
                    }
                }
                Ok(())
            })();
            if let Err(e) = leased {
                self.stats.inc_key("client_errors", &e.code);
                self.log.event(
                    "warning",
                    &[("what", json!("tasks.next failed")), ("code", json!(e.code))],
                );
                item = None;
                why = Some("client_error".into());
            }
            let Some(item) = item else {
                let busy = {
                    let mut c = self.c.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    c.steps_reserved -= 1;
                    c.in_flight -= 1;
                    c.processing
                };
                if self.should_exit(why.as_deref(), busy) {
                    break;
                }
                Self::sleep(5.0f64.min(o.poll_seconds * 1.5f64.powi(idle.min(6))));
                idle += 1;
                continue;
            };
            idle = 0;
            if let Ok(mut c) = self.c.lock() {
                c.processing += 1;
            }
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.process(&item, &wid)));
            if let Ok(mut c) = self.c.lock() {
                c.in_flight -= 1;
                c.processing -= 1;
            }
            if r.is_err() {
                self.stats.inc_key("worker_crashes", "panic");
                self.log.event(
                    "warning",
                    &[("what", json!("worker crashed")), ("error", json!("panic"))],
                );
                self.set_stop("worker_error");
                break;
            }
        }
    }

    fn should_exit(&self, why: Option<&str>, busy: i64) -> bool {
        if busy > 0 {
            return false;
        }
        match why {
            Some("client_error") => {
                self.set_stop("client_error");
                true
            }
            Some("all_leased") if self.o.wait_for_leases => false,
            Some("all_leased") => {
                self.set_stop("leased_elsewhere");
                true
            }
            Some("blocked_by_dependencies") => {
                self.set_stop("blocked_by_dependencies");
                true
            }
            _ => true,
        }
    }

    fn release(&self, item: &Value, reason: &str, note: &str) {
        let wid = str_or_empty(item.get("work_item_id"));
        let lease = item
            .get("lease")
            .and_then(|l| l.get("lease_id"))
            .cloned()
            .unwrap_or(Value::Null);
        let tail: String = wid
            .chars()
            .rev()
            .take(12)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let args = json!({"work_item_id": wid, "lease_id": lease, "reason": reason, "note": tks_pull::pystr::head(note, 200),
                          "idempotency_key": format!("{}-rel-{tail}-{reason}", self.o.run_id)});
        match self.call("tasks.release", &args) {
            Ok(_) => self.stats.inc_key("released", reason),
            Err(e) => self.stats.inc_key("client_errors", &e.code),
        }
        self.log
            .event("release", &[("item", json!(wid)), ("reason", json!(reason))]);
    }

    fn debug(&self, name: &str, text: &str) {
        let Some(d) = &self.o.debug_dir else { return };
        let _ = std::fs::create_dir_all(d);
        let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700));
        let _ = tks_pull::make_doc::write_private(&d.join(name), text);
    }

    fn prompt_of(&self, item: &Value) -> Result<Option<String>, TksError> {
        if let Some(t) = item
            .get("prompt")
            .and_then(|p| p.get("text"))
            .filter(|v| truthy(v))
        {
            return Ok(Some(py_str(t)));
        }
        let got = self.call("tasks.get", &json!({"work_item_id": item.get("work_item_id").cloned().unwrap_or(Value::Null), "include_prompt": true}))?;
        Ok(got
            .get("work_item")
            .and_then(|w| w.get("prompt"))
            .and_then(|p| p.get("text"))
            .filter(|v| !v.is_null())
            .map(py_str))
    }

    #[allow(clippy::too_many_lines)]
    fn process(&self, item: &Value, worker_id: &str) {
        let (o, st) = (&self.o, &self.stats);
        let wid = str_or_empty(item.get("work_item_id"));
        let kind = str_or_empty(item.get("kind"));
        let doc = str_or_empty(item.get("doc_id"));
        let step = item
            .get("inputs")
            .and_then(|i| i.get("step"))
            .filter(|v| truthy(v))
            .map_or_else(|| kind.clone(), py_str);
        st.inc("steps_leased");
        st.inc_key("steps_by_kind", &kind);
        self.log.event(
            "lease",
            &[
                ("worker", json!(worker_id)),
                ("item", json!(wid)),
                ("kind", json!(kind)),
                ("doc", json!(doc)),
                ("step", json!(step)),
            ],
        );
        if self.blocked() {
            match self.flags.of(&doc) {
                Ok(f) if o.blocked_flags.iter().any(|b| f.contains(b)) => {
                    st.inc("hr_blocked_items");
                    self.release(
                        item,
                        "privacy_block",
                        "document carries a blocked flag; not sent to a non-local transport",
                    );
                    return;
                }
                Ok(_) => {}
                Err(e) => {
                    st.inc_key("client_errors", &e.code);
                    self.release(item, "error", "the flags of the document could not be read");
                    return;
                }
            }
        }
        let prompt = match self.prompt_of(item) {
            Ok(Some(p)) if !p.is_empty() => p,
            Ok(_) => {
                st.inc("no_prompt");
                self.release(item, "error", "the work item carried no prompt");
                return;
            }
            Err(e) => {
                st.inc_key("client_errors", &e.code);
                self.release(item, "error", &format!("tasks.get failed: {}", e.code));
                return;
            }
        };
        let mut attempt = item.get("attempts").and_then(Value::as_i64).unwrap_or(0);
        let (mut tries, mut submits) = (0i64, 0i64);
        let mut current = prompt.clone();
        let mut step_token = item.get("step_token").filter(|v| !v.is_null()).cloned();
        let mut refused: BTreeSet<String> = BTreeSet::new();
        let hb = Heartbeat::new(self, item);
        std::thread::scope(|s| {
            if o.heartbeat {
                s.spawn(|| hb.run());
            }
            loop {
                if hb.lost.load(Ordering::SeqCst) {
                    st.inc("lost_leases");
                    break;
                }
                if self.stopping() && tries > 0 {
                    self.release(item, "error", "stopped by request");
                    break;
                }
                let mut meta = Map::new();
                if !refused.is_empty() {
                    meta.insert(
                        "not_answerable_by".into(),
                        json!(refused.iter().collect::<Vec<_>>()),
                    );
                }
                let mut req = ModelRequest {
                    prompt: current.clone(),
                    kind: kind.clone(),
                    doc_id: doc.clone(),
                    work_item_id: wid.clone(),
                    step: step.clone(),
                    attempt,
                    tries,
                    meta,
                };
                st.inc("model_calls");
                st.inc_by(
                    "chars_sent",
                    i64::try_from(tks_pull::pystr::clen(&current)).unwrap_or(0),
                );
                self.debug(&format!("{}.prompt.txt", req.request_id()), &current);
                let raw = match self.transport.complete(&mut req) {
                    Ok(r) => r,
                    Err(e) => {
                        st.inc("transport_errors");
                        self.log.event(
                            "transport_error",
                            &[
                                ("item", json!(wid)),
                                ("retryable", json!(e.retryable)),
                                ("reason", json!(e.reason)),
                            ],
                        );
                        tries += 1;
                        if e.retryable && tries < o.max_item_tries && !self.stopping() {
                            #[allow(clippy::cast_possible_truncation)]
                            Self::sleep(o.backoff_max.min(o.backoff_base * 2f64.powi((tries - 1) as i32)));
                            continue;
                        }
                        let reason = if matches!(e.reason, "cannot_do" | "too_large") {
                            e.reason
                        } else {
                            "error"
                        };
                        self.release(
                            item,
                            reason,
                            &tks_pull::pystr::head(&format!("transport failed: {}", e.message), 200),
                        );
                        break;
                    }
                };
                st.inc_by(
                    "chars_received",
                    i64::try_from(tks_pull::pystr::clen(&raw)).unwrap_or(0),
                );
                self.debug(&format!("{}.answer.txt", req.request_id()), &raw);
                let answerer = req.meta.get("answered_by").filter(|v| truthy(v)).map(py_str);
                let (obj, why) = extract_json(&raw);
                let Some(obj) = obj.filter(|m| !m.is_empty()) else {
                    st.inc("unusable_answers");
                    tries += 1;
                    if tries >= o.max_item_tries || self.stopping() {
                        self.release(
                            item,
                            "error",
                            &format!("no usable JSON answer after {tries} tries"),
                        );
                        break;
                    }
                    current = retry_hint(
                        &prompt,
                        why.as_deref()
                            .unwrap_or("the reply was an empty object ({} is never a valid answer)"),
                    );
                    continue;
                };
                let obj = Value::Object(obj);
                let outcome = self.submit(item, &obj, step_token.as_ref(), submits, answerer.as_deref());
                submits += 1;
                match outcome {
                    Submitted::Accepted | Submitted::Done => break,
                    Submitted::NotIndependent(who) => {
                        refused.insert(who);
                        tries += 1;
                        if tries >= o.max_item_tries || self.stopping() {
                            self.release(item, "error", "no independent answerer for the review");
                            break;
                        }
                    }
                    Submitted::Rejected(issues, left, tok) => {
                        step_token = tok;
                        attempt = (attempt + 1).min(99);
                        if left <= 0 {
                            break;
                        }
                        tries = 0;
                        current = repair_prompt(&prompt, &obj, &issues);
                    }
                }
            }
            hb.finish();
        });
    }

    fn submit(
        &self,
        item: &Value,
        obj: &Value,
        step_token: Option<&Value>,
        n: i64,
        answerer: Option<&str>,
    ) -> Submitted {
        let st = &self.stats;
        let wid = item.get("work_item_id").cloned().unwrap_or(Value::Null);
        let lease = item
            .get("lease")
            .and_then(|l| l.get("lease_id"))
            .cloned()
            .unwrap_or(Value::Null);
        let mut token = step_token.cloned();
        let mut refreshed = false;
        loop {
            let mut args = Map::new();
            args.insert("work_item_id".into(), wid.clone());
            args.insert("lease_id".into(), lease.clone());
            args.insert("response".into(), obj.clone());
            if let Some(t) = token.as_ref().filter(|t| truthy(t)) {
                args.insert("step_token".into(), t.clone());
            }
            if let Some(a) = answerer {
                args.insert(
                    "actor".into(),
                    json!({"kind": "agent", "id": a, "on_behalf_of": null}),
                );
            }
            let mut ident = vec![
                wid.clone(),
                lease.clone(),
                token.clone().unwrap_or(Value::Null),
                json!(n),
                obj.clone(),
            ];
            if let Some(a) = answerer {
                ident.push(json!(a));
            }
            let h = Sha256::digest(canon(&Value::Array(ident)).as_bytes());
            args.insert(
                "idempotency_key".into(),
                json!(format!("sub-{}", &tks_pull::make_doc::hex_encode(&h)[..40])),
            );
            let res = match self.call("tasks.submit", &Value::Object(args)) {
                Ok(r) => r,
                Err(e) => {
                    st.inc_key("submit_errors", &e.code);
                    if LOST_LEASE.contains(&e.code.as_str()) {
                        st.inc("lost_leases");
                        return Submitted::Done;
                    }
                    if e.code == "WORK_ITEM_STATE" {
                        st.inc("stale_items");
                        return Submitted::Done;
                    }
                    if e.code == "REVIEWER_NOT_INDEPENDENT" {
                        st.inc("reviews_refused_same_answerer");
                        return Submitted::NotIndependent(answerer.unwrap_or("").to_string());
                    }
                    if e.code == "STEP_TOKEN_MISMATCH" && !refreshed {
                        refreshed = true;
                        if let Ok(got) = self.call("tasks.get", &json!({"work_item_id": wid})) {
                            token = got.get("work_item").and_then(|w| w.get("step_token")).cloned();
                            continue;
                        }
                    }
                    self.release(item, "error", &format!("submit failed: {}", e.code));
                    return Submitted::Done;
                }
            };
            let kind = item.get("kind").cloned().unwrap_or(Value::Null);
            if res.get("accepted").is_some_and(truthy) {
                st.inc("accepted");
                st.inc_key("accepted_by_kind", &str_or_empty(item.get("kind")));
                let doc = str_or_empty(item.get("doc_id"));
                if let (false, Ok(mut d)) = (doc.is_empty(), self.accepted_docs.lock()) {
                    d.insert(doc);
                }
                self.log.event(
                    "submit",
                    &[("item", wid.clone()), ("accepted", json!(true)), ("kind", kind)],
                );
                return Submitted::Accepted;
            }
            st.inc("rejected_submissions");
            let issues = res
                .get("issues")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let codes: BTreeSet<String> = issues
                .iter()
                .map(|i| i.get("code").map_or_else(|| "ISSUE".to_string(), py_str))
                .collect();
            for c in &codes {
                st.inc_key("rejection_codes", c);
            }
            self.log.event(
                "submit",
                &[
                    ("item", wid.clone()),
                    ("accepted", json!(false)),
                    (
                        "codes",
                        json!(codes.iter().cloned().collect::<Vec<_>>().join(",")),
                    ),
                    (
                        "attempts_left",
                        res.get("attempts_left").cloned().unwrap_or(Value::Null),
                    ),
                ],
            );
            let left = res.get("attempts_left").and_then(Value::as_i64).unwrap_or(0);
            if res.get("state").and_then(Value::as_str) == Some("needs_attention") || left <= 0 {
                st.inc("needs_attention");
                return Submitted::Rejected(issues, 0, token);
            }
            return Submitted::Rejected(issues, left, token);
        }
    }
}

/// `int(sha256(worker_id).hexdigest(), 16) % n`.
fn rotation(worker_id: &str, n: usize) -> usize {
    let h = Sha256::digest(worker_id.as_bytes());
    let n = n as u128;
    let mut r: u128 = 0;
    for b in h {
        r = (r * 256 + u128::from(b)) % n;
    }
    usize::try_from(r).unwrap_or(0)
}

struct Heartbeat<'d, 'a> {
    outer: &'d Drain<'a>,
    item: &'d Value,
    lost: AtomicBool,
    stop: (Mutex<bool>, Condvar),
    interval: f64,
}

impl<'d, 'a> Heartbeat<'d, 'a> {
    fn new(outer: &'d Drain<'a>, item: &'d Value) -> Self {
        #[allow(clippy::cast_precision_loss)]
        let ttl = outer.o.lease_seconds.clamp(30, 3600) as f64;
        Self {
            outer,
            item,
            lost: AtomicBool::new(false),
            stop: (Mutex::new(false), Condvar::new()),
            interval: outer.o.heartbeat_interval.unwrap_or(ttl / 3.0),
        }
    }

    fn finish(&self) {
        if let Ok(mut s) = self.stop.0.lock() {
            *s = true;
        }
        self.stop.1.notify_all();
    }

    fn run(&self) {
        let lease = self
            .item
            .get("lease")
            .and_then(|l| l.get("lease_id"))
            .cloned()
            .unwrap_or(Value::Null);
        let lease_tail: String = str_or_empty(Some(&lease))
            .chars()
            .rev()
            .take(10)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let mut n = 0;
        loop {
            {
                let g = self
                    .stop
                    .0
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let (g, _) = self
                    .stop
                    .1
                    .wait_timeout_while(g, Duration::from_secs_f64(self.interval.max(0.001)), |stopped| {
                        !*stopped
                    })
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if *g {
                    return;
                }
            }
            n += 1;
            let args = json!({"work_item_id": self.item.get("work_item_id").cloned().unwrap_or(Value::Null), "lease_id": lease,
                              "extend_seconds": self.outer.o.lease_seconds.clamp(30, 3600),
                              "idempotency_key": format!("{}-hb-{lease_tail}-{n}", self.outer.o.run_id)});
            match self.outer.client.call("tasks.heartbeat", &args) {
                Ok(_) => {
                    self.outer.stats.inc("heartbeats");
                }
                Err(e) => {
                    if LOST_LEASE.contains(&e.code.as_str()) || e.code == "WORK_ITEM_STATE" {
                        self.lost.store(true, Ordering::SeqCst);
                        return;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HR-0: no document is withheld for HR terms: `possible_hr` is never a blocked flag (default, or named in an old config), and
    /// `allow_hr` changes nothing; another blocked flag the owner names still blocks.
    #[test]
    fn class_hr_flag_is_never_a_blocked_flag() {
        let m = |v: Value| v.as_object().cloned().unwrap_or_default();
        for (safety, want) in [
            (json!({}), Vec::<String>::new()),
            (json!({"blocked_flags": ["possible_hr"]}), vec![]),
            (
                json!({"blocked_flags": ["possible_hr", "sensitive"], "allow_hr": true}),
                vec!["sensitive".to_string()],
            ),
            (json!({"blocked_flags": [], "allow_hr": false}), vec![]),
            (json!({"allow_hr": true}), vec![]),
            (
                json!({"blocked_flags": ["sensitive", "possible_hr", "draft"]}),
                vec!["sensitive".to_string(), "draft".to_string()],
            ),
        ] {
            let o = DrainOptions::from_config(&Map::new(), &Map::new(), &m(safety.clone()));
            assert_eq!(o.blocked_flags, want, "{safety}");
        }
    }

    #[test]
    fn rotation_is_python_modulo() {
        // int(hashlib.sha256(b"tks-agent-x0").hexdigest(), 16) % 7
        let expect = {
            let h = Sha256::digest(b"tks-agent-x0");
            h.iter().fold(0u128, |r, b| (r * 256 + u128::from(*b)) % 7)
        };
        assert_eq!(rotation("tks-agent-x0", 7) as u128, expect);
    }

    #[test]
    fn repair_prompt_shape() {
        let p = repair_prompt(
            "P",
            &json!({"a": 1}),
            &[json!({"code": "BAD_QUOTE", "path": "$.x", "message": "m", "fix": {"instruction": "do"}})],
        );
        assert!(p.starts_with("P\n\n# YOUR PREVIOUS ANSWER WAS REJECTED\nYour previous answer:\n{\"a\":1}\n\nThe validator reported:\n- BAD_QUOTE at $.x: m Fix: do"));
    }
}
