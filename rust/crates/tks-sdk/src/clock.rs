//! A clock read from a file: a test and fixture facility (`tks serve --clock-file`).
//!
//! The file holds one RFC 3339 UTC timestamp (`2026-12-09T09:00:00Z`). Every `now()` rereads it, so another process (a test
//! harness that lapses leases) moves the time of this one by rewriting the file. A missing or unreadable file keeps the last
//! good value; the first read must succeed. Never use it in production: the wall clock is the default.

use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use tks_workspace::{Clock, parse_iso};

/// See the module documentation.
#[derive(Debug)]
pub struct FileClock {
    path: PathBuf,
    last: AtomicI64,
}

impl FileClock {
    /// Read the file once; fails when it is missing or does not hold a timestamp.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, String> {
        let path = path.into();
        let first = Self::read(&path).ok_or_else(|| {
            format!(
                "{}: a clock file must hold one timestamp like 2026-12-09T09:00:00Z",
                path.display()
            )
        })?;
        Ok(Self {
            path,
            last: AtomicI64::new(first),
        })
    }

    fn read(path: &std::path::Path) -> Option<i64> {
        parse_iso(std::fs::read_to_string(path).ok()?.trim())
    }
}

impl Clock for FileClock {
    fn now_epoch(&self) -> i64 {
        if let Some(t) = Self::read(&self.path) {
            self.last.store(t, Ordering::SeqCst);
            t
        } else {
            self.last.load(Ordering::SeqCst)
        }
    }
}
