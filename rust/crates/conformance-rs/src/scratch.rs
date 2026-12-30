//! TL-1 (tmp-leak): the process's scratch root. Every case workspace of the `tks-conf-*` builders (l1/mcp/http sessions, the scale
//! area's built workspaces and generated corpora, cli sessions) is made inside ONE directory of this process, `$TMPDIR/tks-conf-run-*`,
//! and `release` (called by `main` before the process exits) removes it. A case directory removes itself on drop, but a later case can
//! write into an earlier one's path after that (the read memos of tks-engine keep the cache file of the first workspace a thread
//! primed and recreate its directory), and a static cache is never dropped: both end inside the root, which goes as a whole.
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

static ROOT: Mutex<Option<tempfile::TempDir>> = Mutex::new(None);

fn root() -> std::io::Result<PathBuf> {
    let mut g = ROOT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(r) = g.as_ref() {
        return Ok(r.path().to_path_buf());
    }
    let r = tempfile::Builder::new().prefix("tks-conf-run-").tempdir()?;
    let p = r.path().to_path_buf();
    *g = Some(r);
    Ok(p)
}

/// A case directory `<root>/<prefix>XXXXXX`, removed when the guard drops (and with the root at the latest).
pub(crate) fn tempdir(prefix: &str) -> std::io::Result<tempfile::TempDir> {
    tempfile::Builder::new().prefix(prefix).tempdir_in(root()?)
}

/// Removes the root and everything under it; a later `tempdir` makes a new root.
pub(crate) fn release() {
    let r = ROOT.lock().unwrap_or_else(PoisonError::into_inner).take();
    drop(r);
}
