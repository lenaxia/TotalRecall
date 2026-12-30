//! `tks_agent/runlog.py`: thread-safe counters and the progress log of a run (ids, kinds, counts and sizes; never prompt or answer
//! text).

use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// Named counters and maps of counters.
type Counters = (BTreeMap<String, i64>, BTreeMap<String, BTreeMap<String, i64>>);

/// A human line printer (stderr in the CLI).
pub type Echo = Box<dyn Fn(&str) + Send + Sync>;

#[derive(Debug, Default)]
pub struct Stats {
    inner: Mutex<Counters>,
}

impl Stats {
    pub fn inc(&self, name: &str) -> i64 {
        self.inc_by(name, 1)
    }

    pub fn inc_by(&self, name: &str, by: i64) -> i64 {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let e = g.0.entry(name.to_string()).or_insert(0);
        *e += by;
        *e
    }

    pub fn inc_key(&self, name: &str, key: &str) {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *g.1.entry(name.to_string())
            .or_default()
            .entry(key.to_string())
            .or_insert(0) += 1;
    }

    pub fn get(&self, name: &str) -> i64 {
        let g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        g.0.get(name).copied().unwrap_or(0)
    }

    /// `snapshot()`: the counters (sorted) then the maps (sorted), as one object.
    pub fn snapshot(&self) -> Value {
        let g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut out = Map::new();
        for (k, v) in &g.0 {
            out.insert(k.clone(), json!(v));
        }
        for (k, m) in &g.1 {
            out.insert(k.clone(), json!(m));
        }
        Value::Object(out)
    }
}

/// JSON lines to `path` (0600, appended), and a human line on `echo` for `stop` / `phase` / `warning` (every event when verbose).
pub struct ProgressLog {
    path: Option<PathBuf>,
    echo: Option<Echo>,
    verbose: bool,
    lock: Mutex<()>,
}

impl std::fmt::Debug for ProgressLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProgressLog")
            .field("path", &self.path)
            .field("verbose", &self.verbose)
            .finish_non_exhaustive()
    }
}

impl Default for ProgressLog {
    fn default() -> Self {
        Self {
            path: None,
            echo: None,
            verbose: false,
            lock: Mutex::new(()),
        }
    }
}

/// `round(time.time(), 3)`; GE-1: the instant `TKS_FIXED_NOW` pins when it pins one (GEC-1: `tks_store::fixed_now`, the one
/// parser, through `tks_pull::make_doc::fixed_now`; a malformed value pins nothing, as everywhere else).
#[must_use]
#[allow(clippy::cast_precision_loss)] // epoch seconds fit an f64 exactly
pub fn now_secs() -> f64 {
    if let Some(t) = tks_pull::make_doc::fixed_now() {
        return t as f64;
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

impl ProgressLog {
    #[must_use]
    pub fn new(path: Option<PathBuf>, echo: Option<Echo>, verbose: bool) -> Self {
        if let Some(p) = path.as_ref().and_then(|p| p.parent()) {
            let _ = std::fs::create_dir_all(p);
        }
        Self {
            path,
            echo,
            verbose,
            lock: Mutex::new(()),
        }
    }

    /// One event; `None` fields are dropped.
    pub fn event(&self, name: &str, fields: &[(&str, Value)]) {
        let t = (now_secs() * 1000.0).round() / 1000.0;
        let mut rec = Map::new();
        rec.insert("t".into(), json!(t));
        rec.insert("event".into(), json!(name));
        for (k, v) in fields {
            if !v.is_null() {
                rec.insert((*k).to_string(), v.clone());
            }
        }
        let _g = self
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(p) = &self.path {
            let line = tks_core::pyjson::Dumps::default()
                .sorted(true)
                .dumps(&Value::Object(rec.clone()));
            let _ = tks_pull::make_doc::append_private(p, &format!("{line}\n"));
        }
        if let Some(echo) = &self.echo
            && (self.verbose || matches!(name, "stop" | "phase" | "warning"))
        {
            let line: Vec<String> = rec
                .iter()
                .filter(|(k, _)| *k != "t")
                .map(|(k, v)| format!("{k}={}", tks_pull::pyjson::py_str(v)))
                .collect();
            echo(&line.join(" "));
        }
    }
}
