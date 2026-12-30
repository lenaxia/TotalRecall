//! simp-g SIG-1: the one-slot caches recall keeps per store and read token (`about`'s titles, NS-1's row frequencies, XL-C's
//! registry people, SC-COST's staged subjects, COST-R's candidates). The store's rows change only with its read token, so a value
//! read under one token holds until the token moves.

use std::sync::{Arc, Mutex};
use tks_sdk::{Tks, TksError};

/// One cached value and the [`store_token`] it was read under.
pub(crate) type Slot<T> = Mutex<Option<(String, Arc<T>)>>;

/// `<database path>|<read token>`. It ends with `|` when the store has no read token: such a key never answers from a cache.
pub(crate) fn store_token(tks: &Tks) -> Result<String, TksError> {
    tks.with_dispatcher(|x| {
        format!(
            "{}|{}",
            x.tks.ws.db_path.display(),
            tks_engine::read::read_token(&x.tks.store).unwrap_or_default()
        )
    })
}

/// The value `slot` holds for the store's current [`store_token`], else `load`'s, which `slot` then holds.
pub(crate) fn per_token<T>(
    slot: &Slot<T>,
    tks: &Tks,
    load: impl FnOnce() -> Result<T, TksError>,
) -> Result<Arc<T>, TksError> {
    let key = store_token(tks)?;
    let hit = slot
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .filter(|(k, _)| *k == key && !k.ends_with('|'))
        .map(|(_, v)| v);
    if let Some(v) = hit {
        return Ok(v);
    }
    let v = Arc::new(load()?);
    if let Ok(mut g) = slot.lock() {
        *g = Some((key, Arc::clone(&v)));
    }
    Ok(v)
}
