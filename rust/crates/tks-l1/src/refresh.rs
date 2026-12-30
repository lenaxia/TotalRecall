//! The writer half of the read-cache refresh of the reference (`tks.l1_ops.Dispatcher.call`, `tks.readcache.refreshing`,
//! docs/DECISIONS.md IS-7): a write that changes what the read views are built from holds `<corpus_out>/cache/refresh.json`
//! (`{"pid", "started"}`) from its start to the end of its cache refresh, and refreshes the read caches
//! (`tks_incremental::refresh_read_caches`) before it answers, so the first read after a write is fresh. Readers in other processes
//! that find a live marker answer from their caches as they were before the write (`readcache.refresh_in_progress`) instead of
//! rebuilding them while it writes.

use serde_json::{Value, json};
use std::path::PathBuf;
use tks_workspace::Workspace;

/// The operations whose writes leave the read views as they were (`l1_ops.NO_READ_EFFECT`).
pub(crate) const NO_READ_EFFECT: &[&str] = &[
    "tasks.next",
    "tasks.heartbeat",
    "tasks.submit",
    "tasks.release",
    "tasks.requeue",
    "tasks.plan",
    "poc.prune_idempotency",
];

/// The marker of one write; removed on drop when it is still this process's.
pub(crate) struct Refreshing(Option<PathBuf>);

/// `readcache.refreshing(store)`: write the marker (tmp file then rename); a directory that cannot be written leaves no marker.
pub(crate) fn start(ws: &Workspace) -> Refreshing {
    let dir = ws.corpus_out().join("cache");
    let p = dir.join("refresh.json");
    let pid = std::process::id();
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let tmp = dir.join(format!("refresh.json.tmp{pid}"));
    let body = json!({"pid": pid, "started": started}).to_string();
    let ok = mkdir_private(&dir).is_ok()
        && std::fs::write(&tmp, body).is_ok()
        && std::fs::rename(&tmp, &p).is_ok();
    Refreshing(ok.then_some(p))
}

fn mkdir_private(dir: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

impl Drop for Refreshing {
    fn drop(&mut self) {
        let Some(p) = self.0.take() else { return };
        let mine = std::fs::read_to_string(&p)
            .ok()
            .and_then(|t| tks_core::json::parse_str(&t).ok())
            .and_then(|v| v.get("pid").and_then(Value::as_u64))
            == Some(u64::from(std::process::id()));
        if mine {
            let _ = std::fs::remove_file(&p);
        }
    }
}
