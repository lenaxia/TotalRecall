//! Time as an input. Engine code asks the workspace for `now`; tests and scenarios settle it.

use chrono::{DateTime, NaiveDateTime};
use std::fmt::Debug;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

/// A source of the current time, in whole seconds since the Unix epoch (UTC).
pub trait Clock: Debug + Send + Sync {
    fn now_epoch(&self) -> i64;
}

/// The wall clock, or the instant `TKS_FIXED_NOW` pins (`tks_store::fixed_now`; the harness contract of `PORT_PLAN` section 3).
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_epoch(&self) -> i64 {
        tks_store::system_epoch()
    }
}

/// A clock a test moves by hand; clones share the same time.
#[derive(Debug, Clone, Default)]
pub struct SettableClock(Arc<AtomicI64>);

impl SettableClock {
    #[must_use]
    pub fn at(epoch: i64) -> Self {
        Self(Arc::new(AtomicI64::new(epoch)))
    }

    pub fn set(&self, epoch: i64) {
        self.0.store(epoch, Ordering::SeqCst);
    }

    pub fn advance(&self, seconds: i64) {
        self.0.fetch_add(seconds, Ordering::SeqCst);
    }
}

impl Clock for SettableClock {
    fn now_epoch(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

const FORMAT: &str = "%Y-%m-%dT%H:%M:%SZ";

/// RFC 3339 UTC with `Z` and whole seconds (spec `Timestamp`).
#[must_use]
pub fn iso(epoch: i64) -> String {
    DateTime::from_timestamp(epoch, 0).map_or_else(
        || "1970-01-01T00:00:00Z".to_string(),
        |d| d.format(FORMAT).to_string(),
    )
}

/// The inverse of [`iso`]: `None` for anything that does not parse as `%Y-%m-%dT%H:%M:%SZ`.
#[must_use]
pub fn parse_iso(s: &str) -> Option<i64> {
    NaiveDateTime::parse_from_str(s, FORMAT)
        .ok()
        .map(|d| d.and_utc().timestamp())
}
