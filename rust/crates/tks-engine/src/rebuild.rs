//! `rebuild`: seed (registry replay) + `extract apply` + `commitments apply` from the saved responses, into a fresh database.
//! This is the acceptance procedure of the port (`docs/STATE.md`): the saved responses ARE the extraction, so the same inputs give
//! the same state in any implementation.

use crate::{commitments, extract, seed};
use std::time::{Duration, Instant};
use tks_core::Error;
use tks_workspace::Workspace;

/// What a rebuild did and how long each part took.
#[derive(Debug, Clone)]
pub struct Report {
    pub extract: extract::ApplySummary,
    pub commitments: commitments::ApplySummary,
    pub seed_time: Duration,
    pub extract_time: Duration,
    pub commitments_time: Duration,
}

/// Rebuild the database of `ws` (which must not exist yet). The workspace policy `auto_promotion.enabled` must be false.
pub fn rebuild(ws: &Workspace) -> Result<Report, Error> {
    let store = ws.open_store_raw(false)?;
    let t0 = Instant::now();
    seed::seed(&store, &ws.corpus_dir)?;
    let t1 = Instant::now();
    let extract = extract::apply(ws, &store)?;
    let t2 = Instant::now();
    let commitments = commitments::apply(ws, &store)?;
    let t3 = Instant::now();
    Ok(Report {
        extract,
        commitments,
        seed_time: t1 - t0,
        extract_time: t2 - t1,
        commitments_time: t3 - t2,
    })
}
