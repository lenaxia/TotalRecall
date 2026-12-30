//! The passes state files: atomic JSON in the layout of the reference (`passes.write_json`: `indent=1`, `ensure_ascii=False`,
//! temp file in the same directory, fsync, rename) and the lenient reader (`passes.read_json`).
//!
//! The reference keeps the insertion order of every dictionary and so does `serde_json` here (`preserve_order`), so a value read
//! from a file the reference wrote is written back in the same key order. [`write_json`] still takes a list of key hints: in every
//! object the hinted keys come first, in the order of the list, the other keys follow in insertion order (for objects that Rust
//! built in another order than the reference). Python and Rust read each other's files either way.

use serde_json::Value;
use std::path::Path;
use tks_core::Error;
use tks_core::pyjson::Dumps;

/// `json.dumps(v, indent=1, ensure_ascii=False)` with the key hints described in the module documentation (through
/// `tks_core::pyjson::Dumps`, simp-e SE-1). `stats` and `response` keep the order their writer built (the key `chunks` of the stats
/// is not the list of chunks; an answer keeps the order of the agent that wrote it).
#[must_use]
pub fn dumps(v: &Value, hints: &[&str]) -> String {
    Dumps::default()
        .indent(1)
        .ascii(false)
        .lone(false)
        .dumps_hinted(v, hints, &["stats", "response"])
}

/// `json.dumps(v, ensure_ascii=False, separators=(",", ":"))`: the compact form of `jsonio.write_json(..., compact=True)`.
#[must_use]
pub fn dumps_compact(v: &Value) -> String {
    Dumps::compact().ascii(false).lone(false).dumps(v)
}

use tks_core::error::io_err;

/// Atomic write: temp file in the same directory, fsync, rename (`passes.write_json`).
pub fn write_json(path: &Path, v: &Value, hints: &[&str]) -> Result<(), Error> {
    write_text(path, &dumps(v, hints))
}

/// `jsonio.write_json(path, obj, compact=True)`: the same atomic write, no indentation.
pub fn write_json_compact(path: &Path, v: &Value) -> Result<(), Error> {
    write_text(path, &dumps_compact(v))
}

fn write_text(path: &Path, text: &str) -> Result<(), Error> {
    use tks_core::fsio::{Atomic, Stage};
    tks_core::fsio::write_atomic(
        path,
        text.as_bytes(),
        Atomic {
            private: false,
            sync: true,
        },
    )
    .map_err(|e| {
        let what = match e.stage {
            Stage::Dir => "cannot create the passes directory",
            Stage::Write => "cannot write a passes file",
            Stage::Sync => "cannot sync a passes file",
            Stage::Rename => "cannot replace a passes file",
        };
        io_err(what, &e.error)
    })
}

/// `passes.read_json`: the parsed file, `None` when it is missing or not JSON.
#[must_use]
pub fn read_json(path: &Path) -> Option<Value> {
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    tks_core::json::parse_str(&text).ok()
}

/// A JSON object file, parsed once per process and shared while its `(inode, mtime, size)` stays the same (`None`: missing, unreadable,
/// not JSON or not an object). For the large batch files every reconciled document reads (`foreign_entries`, `is_current`): the parse is
/// done once instead of once per document, and the content handed out is never copied.
#[must_use]
pub fn shared_object(path: &Path) -> Option<std::sync::Arc<serde_json::Map<String, Value>>> {
    use std::collections::HashMap;
    use std::os::unix::fs::MetadataExt as _;
    use std::sync::{Arc, Mutex, OnceLock};
    type Key = (u64, i64, i64, u64);
    type Shared = Option<Arc<serde_json::Map<String, Value>>>;
    static C: OnceLock<Mutex<HashMap<std::path::PathBuf, (Key, Shared)>>> = OnceLock::new();
    let md = std::fs::metadata(path).ok()?;
    let key: Key = (md.ino(), md.mtime(), md.mtime_nsec(), md.len());
    let cache = C.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(c) = cache.lock()
        && let Some((k, v)) = c.get(path)
        && *k == key
    {
        return v.clone();
    }
    let v = match read_json(path) {
        Some(Value::Object(m)) => Some(Arc::new(m)),
        _ => None,
    };
    if let Ok(mut c) = cache.lock() {
        c.insert(path.to_path_buf(), (key, v.clone()));
    }
    v
}
