//! The file helpers every writer of derived files shares (debt DB-2): the atomic replace of a file and the size-and-mtime signature
//! the read caches key on. With [`crate::jsonl`], the only modules of this crate that touch the file system.

use std::io::Write as _;
use std::path::Path;

/// How [`write_atomic`] writes.
#[derive(Debug, Clone, Copy, Default)]
pub struct Atomic {
    /// mode 0600 for the file, 0700 for the directories this call creates (unix)
    pub private: bool,
    /// fsync the file before the rename
    pub sync: bool,
}

/// The step of [`write_atomic`] that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// creating the parent directory
    Dir,
    /// creating or writing the temporary file
    Write,
    /// fsync of the temporary file
    Sync,
    /// renaming it over the target
    Rename,
}

/// A failed [`write_atomic`]: the step and the I/O error.
#[derive(Debug)]
pub struct AtomicError {
    pub stage: Stage,
    pub error: std::io::Error,
}

/// Write `bytes` to `path` atomically: a temporary sibling (named by the process and the thread, so concurrent writers of one path
/// never share it), written (and synced when asked), then renamed over `path`. The parent directory is created first. On a failure
/// the temporary file is removed and `path` is unchanged.
///
/// # Errors
/// The step that failed, with its I/O error.
pub fn write_atomic(path: &Path, bytes: &[u8], how: Atomic) -> Result<(), AtomicError> {
    let fail = |stage| move |error| AtomicError { stage, error };
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        create_dir(dir, how.private).map_err(fail(Stage::Dir))?;
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("state");
    let tmp = path.with_file_name(
        format!(
            "{name}.{}.{:?}.tmp",
            std::process::id(),
            std::thread::current().id()
        )
        .replace(['(', ')'], ""),
    );
    let res = (|| {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        if how.private {
            use std::os::unix::fs::OpenOptionsExt as _;
            o.mode(0o600);
        }
        let mut f = o.open(&tmp).map_err(fail(Stage::Write))?;
        f.write_all(bytes).map_err(fail(Stage::Write))?;
        f.flush().map_err(fail(Stage::Write))?;
        if how.sync {
            f.sync_all().map_err(fail(Stage::Sync))?;
        }
        drop(f);
        std::fs::rename(&tmp, path).map_err(fail(Stage::Rename))
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

fn create_dir(dir: &Path, private: bool) -> std::io::Result<()> {
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::DirBuilderExt as _;
        return std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir);
    }
    let _ = private;
    std::fs::create_dir_all(dir)
}

/// The modification time of a file in nanoseconds since the epoch (0 when the platform has none).
#[must_use]
pub fn mtime_ns(m: &std::fs::Metadata) -> u128 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos())
}

/// `<size>:<mtime ns>` of a file's metadata: what the read caches key a file on.
#[must_use]
pub fn size_mtime(m: &std::fs::Metadata) -> String {
    format!("{}:{}", m.len(), mtime_ns(m))
}

/// [`size_mtime`] of the file at `p`, `None` when it cannot be read.
#[must_use]
pub fn stat_sig(p: &Path) -> Option<String> {
    std::fs::metadata(p).ok().map(|m| size_mtime(&m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_replaces_and_reports_the_stage() {
        let dir = std::env::temp_dir().join(format!("tks-fsio-{}", std::process::id()));
        let p = dir.join("a").join("f.json");
        write_atomic(&p, b"one", Atomic::default()).unwrap();
        write_atomic(
            &p,
            b"two",
            Atomic {
                private: true,
                sync: true,
            },
        )
        .unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
        let sig = stat_sig(&p).unwrap();
        assert!(sig.starts_with("3:"), "{sig}");
        // no temporary sibling left behind
        assert_eq!(std::fs::read_dir(p.parent().unwrap()).unwrap().count(), 1);
        // a directory as the target: the rename fails
        let e = write_atomic(&dir.join("a"), b"x", Atomic::default()).unwrap_err();
        assert_eq!(e.stage, Stage::Rename);
        assert!(stat_sig(&dir.join("missing")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
