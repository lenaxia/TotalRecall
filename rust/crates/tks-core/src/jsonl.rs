//! The one append of every JSON-lines log (D04): the registry log, the anchors log, the run logs, the exclusion log and the query
//! log all append through [`Appender`] / [`append`].
//!
//! A crash in the middle of an append can leave the log's last line without its newline (a torn tail). A plain append would then
//! glue its first line onto that fragment, and a reader loses the glued line (a non-strict reader skips it, a strict one fails). So
//! before the first write the appender checks the last byte: when the file is not empty and does not end in `\n`, the bytes after
//! the last `\n` (the fragment: a write that never finished, so a line no unit of work committed) are copied to a side file
//! `<log>.torn-<UTC>` next to the log (kept for a person, never deleted), the log is truncated to its last `\n`, and one warning
//! naming the side file and the byte count goes to stderr. Then the new lines are written.
//!
//! Concurrency: the repair and the write run under an exclusive advisory lock (`flock`) on the log file itself, so two appenders
//! of one log (threads or processes) never interleave a repair with a write. Callers keep their own locks as before (the registry
//! log is written inside a unit of work, which holds the database write lock).

use crate::SortDyn;
use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// How [`Appender`] writes.
#[derive(Debug, Clone, Copy, Default)]
pub struct Opts {
    /// create the log with mode 0600 and keep it 0600 (unix)
    pub private: bool,
    /// `sync_data` after the write (the registry and anchors logs)
    pub sync: bool,
}

/// A torn tail [`Appender::open`] moved aside: the side file and the number of bytes it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TornTail {
    pub side: PathBuf,
    pub bytes: u64,
}

/// An open log, locked and with its torn tail (if any) moved aside; [`Appender::append`] writes to it. The lock is released when
/// the appender is dropped.
#[derive(Debug)]
pub struct Appender {
    file: File,
    path: PathBuf,
    opts: Opts,
    /// the tail this open moved aside
    pub torn: Option<TornTail>,
}

impl Appender {
    /// Open (create) the log at `path`, take its lock, and move a torn tail aside.
    ///
    /// # Errors
    /// The log or its side file cannot be opened, read, written or truncated.
    pub fn open(path: &Path, opts: Opts) -> std::io::Result<Self> {
        if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(d)?;
        }
        let mut oo = OpenOptions::new();
        oo.read(true).append(true).create(true);
        #[cfg(unix)]
        if opts.private {
            use std::os::unix::fs::OpenOptionsExt as _;
            oo.mode(0o600);
        }
        let file = oo.open(path)?;
        file.lock()?;
        let torn = repair(&file, path)?;
        if let Some(t) = &torn {
            eprintln!(
                "warning: {}: its last line had no newline (a write cut short); moved those {} bytes to {} and appended after the last complete line",
                path.display(),
                t.bytes,
                t.side.display()
            );
        }
        Ok(Self {
            file,
            path: path.to_path_buf(),
            opts,
            torn,
        })
    }

    /// Write `bytes` (whole lines, each ending in `\n`) at the end of the log.
    ///
    /// # Errors
    /// The write, the permission change or the sync fails.
    pub fn append(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.file.write_all(bytes)?;
        #[cfg(unix)]
        if self.opts.private {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o600))?;
        }
        if self.opts.sync {
            self.file.sync_data()?;
        }
        Ok(())
    }
}

/// [`Appender::open`] then [`Appender::append`]: append `bytes` to the log at `path`. Returns the torn tail moved aside, if any.
///
/// # Errors
/// As [`Appender::open`] and [`Appender::append`].
pub fn append(path: &Path, bytes: &[u8], opts: Opts) -> std::io::Result<Option<TornTail>> {
    let mut a = Appender::open(path, opts)?;
    a.append(bytes)?;
    Ok(a.torn)
}

/// The side files of earlier torn tails of the log at `path` (`<log>.torn-*`), sorted by name.
#[must_use]
pub fn torn_side_files(path: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else {
        return Vec::new();
    };
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let prefix = format!("{name}.torn-");
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with(&prefix)))
        .map(|e| e.path())
        .collect();
    out.sort_dyn();
    out
}

/// Does `text` end with a line that has no newline (a non-empty file whose last byte is not `\n`)?
#[must_use]
pub fn has_torn_tail(text: &str) -> bool {
    !text.is_empty() && !text.ends_with('\n')
}

#[cfg(unix)]
fn read_at(f: &File, buf: &mut [u8], off: u64) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt as _;
    f.read_exact_at(buf, off)
}

#[cfg(not(unix))]
fn read_at(f: &File, buf: &mut [u8], off: u64) -> std::io::Result<()> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let mut g = f.try_clone()?;
    g.seek(SeekFrom::Start(off))?;
    g.read_exact(buf)
}

/// The offset just after the last `\n` of the file's first `len` bytes (0 when there is none).
fn after_last_newline(f: &File, len: u64) -> std::io::Result<u64> {
    const CHUNK: u64 = 64 * 1024;
    let mut end = len;
    while end > 0 {
        let start = end.saturating_sub(CHUNK);
        let mut buf = vec![0u8; usize::try_from(end - start).unwrap_or(0)];
        read_at(f, &mut buf, start)?;
        if let Some(i) = buf.iter().rposition(|&b| b == b'\n') {
            return Ok(start + i as u64 + 1);
        }
        end = start;
    }
    Ok(0)
}

/// Move the torn tail of the locked, open log aside: copy it to a new side file, then truncate the log to its last `\n`.
fn repair(f: &File, path: &Path) -> std::io::Result<Option<TornTail>> {
    let len = f.metadata()?.len();
    if len == 0 {
        return Ok(None);
    }
    let mut last = [0u8; 1];
    read_at(f, &mut last, len - 1)?;
    if last[0] == b'\n' {
        return Ok(None);
    }
    let cut = after_last_newline(f, len - 1)?;
    let mut frag = vec![0u8; usize::try_from(len - cut).unwrap_or(0)];
    read_at(f, &mut frag, cut)?;
    let side = write_side(path, &frag, f)?;
    f.set_len(cut)?;
    f.sync_data()?;
    Ok(Some(TornTail {
        side,
        bytes: len - cut,
    }))
}

/// Write `frag` to a new side file `<log>.torn-<UTC>[-N]` (same permissions as the log) and sync it.
fn write_side(path: &Path, frag: &[u8], log: &File) -> std::io::Result<PathBuf> {
    let stamp = utc_stamp(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    );
    let name = path
        .file_name()
        .map_or_else(|| "log".to_string(), |n| n.to_string_lossy().into_owned());
    let mut n = 0u32;
    loop {
        let leaf = if n == 0 {
            format!("{name}.torn-{stamp}")
        } else {
            format!("{name}.torn-{stamp}-{n}")
        };
        let side = path.with_file_name(leaf);
        match OpenOptions::new().write(true).create_new(true).open(&side) {
            Ok(mut s) => {
                s.set_permissions(log.metadata()?.permissions())?;
                s.write_all(frag)?;
                s.sync_all()?;
                return Ok(side);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 10_000 => n += 1,
            Err(e) => return Err(e),
        }
    }
}

/// `YYYYMMDDTHHMMSSZ` of epoch seconds (UTC).
fn utc_stamp(secs: u64) -> String {
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    // civil from days (H. Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_stamp_known_instants() {
        assert_eq!(utc_stamp(0), "19700101T000000Z");
        assert_eq!(utc_stamp(1_893_456_000), "20300101T000000Z");
        assert_eq!(utc_stamp(1_930_000_000 + 59), "20310227T230739Z");
    }

    #[test]
    fn append_to_a_clean_log_and_to_a_new_one() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("sub").join("a.jsonl");
        assert_eq!(append(&p, b"{\"n\":1}\n", Opts::default()).unwrap(), None);
        assert_eq!(
            append(
                &p,
                b"{\"n\":2}\n",
                Opts {
                    private: true,
                    sync: true
                }
            )
            .unwrap(),
            None
        );
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{\"n\":1}\n{\"n\":2}\n");
        assert_eq!(torn_side_files(&p), Vec::<PathBuf>::new());
    }

    #[test]
    fn a_log_that_is_all_fragment_is_moved_whole() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("b.jsonl");
        std::fs::write(&p, "{\"half").unwrap();
        let t = append(&p, b"{\"n\":1}\n", Opts::default()).unwrap().unwrap();
        assert_eq!(t.bytes, 6);
        assert_eq!(std::fs::read(&t.side).unwrap(), b"{\"half");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{\"n\":1}\n");
        assert_eq!(torn_side_files(&p), vec![t.side]);
    }

    #[test]
    fn two_repairs_in_one_second_get_two_side_files() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("c.jsonl");
        std::fs::write(&p, "{\"a\":1}\n{\"x").unwrap();
        let t1 = append(&p, b"{\"a\":2}\n{\"y", Opts::default()).unwrap().unwrap();
        let t2 = append(&p, b"{\"a\":3}\n", Opts::default()).unwrap().unwrap();
        assert_ne!(t1.side, t2.side);
        assert_eq!(std::fs::read(&t2.side).unwrap(), b"{\"y");
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            "{\"a\":1}\n{\"a\":2}\n{\"a\":3}\n"
        );
    }
}
