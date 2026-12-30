//! Named failure points for the atomicity tests (`store.atomic`). The reference's tests make a function raise with
//! `unittest.mock`; this is the Rust counterpart: `arm("triage.insert_audit", 1)` makes the 1st following [`hit`] of that name
//! return an error, the others succeed. Nothing is armed in production, so a hit is one relaxed atomic load.

use crate::{Error, ErrorCode};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

static ARMED_ANY: AtomicBool = AtomicBool::new(false);
static POINTS: Mutex<Vec<(String, u64)>> = Mutex::new(Vec::new());

/// Make the `nth` (1-based) next [`hit`] of `name` fail (and only that one).
pub fn arm(name: &str, nth: u64) {
    if let Ok(mut p) = POINTS.lock() {
        p.retain(|(n, _)| n != name);
        p.push((name.to_string(), nth.max(1)));
        ARMED_ANY.store(true, Ordering::SeqCst);
    }
}

/// Disarm every point.
pub fn disarm_all() {
    if let Ok(mut p) = POINTS.lock() {
        p.clear();
    }
    ARMED_ANY.store(false, Ordering::SeqCst);
}

/// `Err(Internal "injected failure at <name>")` when `name` is armed and this is its turn.
pub fn hit(name: &str) -> Result<(), Error> {
    if !ARMED_ANY.load(Ordering::Relaxed) {
        return Ok(());
    }
    let Ok(mut p) = POINTS.lock() else {
        return Ok(());
    };
    if let Some(i) = p.iter().position(|(n, _)| n == name) {
        if p[i].1 <= 1 {
            p.remove(i);
            return Err(Error::new(
                ErrorCode::Internal,
                format!("injected failure at {name}"),
            ));
        }
        p[i].1 -= 1;
    }
    Ok(())
}
