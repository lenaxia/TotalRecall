//! The state files of the passes (`passes.write_json` / `passes.read_json`): `json.dumps(obj, indent=1, ensure_ascii=False)`, written
//! atomically (temp file in the same directory, fsync, rename). Insertion order is kept (`serde_json` `preserve_order`), so a value read from a
//! file the reference wrote is written back byte for byte. The writer is `tks_core::pyjson::Dumps` (simp-e SE-1; until then a copy of
//! `tks-tasks::json`'s).

use super::{Result, internal};
use serde_json::{Map, Value};
use std::path::Path;

/// `json.dumps(v, indent=1, ensure_ascii=False)` (`tks_core::pyjson::Dumps`, simp-e SE-1).
#[must_use]
pub fn dumps(v: &Value) -> String {
    tks_core::pyjson::Dumps::default()
        .indent(1)
        .ascii(false)
        .lone(false)
        .dumps(v)
}

/// Atomic write of bytes: temp file in the same directory, fsync, rename (`revisions.write_atomic`; [`tks_core::fsio::write_atomic`]).
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    use tks_core::fsio::{Atomic, Stage};
    tks_core::fsio::write_atomic(
        path,
        data,
        Atomic {
            private: false,
            sync: true,
        },
    )
    .map_err(|e| {
        let what = match e.stage {
            Stage::Dir => "cannot create a directory",
            Stage::Write => "cannot write a file",
            Stage::Sync => "cannot sync a file",
            Stage::Rename => "cannot replace a file",
        };
        internal(format!("{what}: {}", e.error.kind()))
    })
}

/// `revisions._write_json`: [`dumps`] through [`write_atomic`].
pub fn write_json(path: &Path, v: &Value) -> Result<()> {
    write_atomic(path, dumps(v).as_bytes())
}

/// `revisions._read_json`: the parsed file, `None` when it is missing or not JSON.
#[must_use]
pub fn read_json(path: &Path) -> Option<Value> {
    let bytes = std::fs::read(path).ok()?;
    tks_core::json::parse_str(&String::from_utf8(bytes).ok()?).ok()
}

/// The object behind a value (`{}` for anything else).
#[must_use]
pub fn obj_of(v: Option<Value>) -> Map<String, Value> {
    match v {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    }
}
