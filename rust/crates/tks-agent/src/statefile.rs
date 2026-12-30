//! Concurrency-safe writes of a JSON state file (`state.json` of a daily run and of the pipeline), DECISIONS DY-1.
//!
//! A writer loads the file, works for a while (a fetch, an add) and saves. Two writers that ran side by side used to lose each
//! other's changes: the second save rewrote the file from its own stale copy. [`save_merged`] takes the exclusive advisory lock
//! `<path>.lock` (the `pull_state::update` style), re-reads the file, applies this writer's changes since its `base` (the copy it
//! loaded or last saved) onto what is on disk, and replaces the file atomically. Without a concurrent writer the result is the
//! writer's own state, byte for byte.

use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// Three-way merge of JSON values: `mine`'s changes since `base`, applied onto `theirs` (the file as it is now).
/// Objects merge key by key; an array both sides changed keeps `theirs`, drops what `mine` removed and appends what `mine`
/// added; any other conflict goes to `mine` (the later writer).
#[must_use]
pub fn merge3(base: &Value, mine: &Value, theirs: &Value) -> Value {
    if mine == base || mine == theirs {
        return theirs.clone();
    }
    if theirs == base {
        return mine.clone();
    }
    match (base, mine, theirs) {
        (_, Value::Object(m), Value::Object(t)) => {
            let empty = Map::new();
            let b = base.as_object().unwrap_or(&empty);
            let mut out = Map::new();
            let mut keys: Vec<&String> = t.keys().chain(m.keys()).chain(b.keys()).collect();
            keys.sort_unstable();
            keys.dedup();
            for k in keys {
                match (b.get(k), m.get(k), t.get(k)) {
                    // mine left it alone: theirs (present or absent)
                    (bv, mv, Some(tv)) if bv == mv => {
                        out.insert(k.clone(), tv.clone());
                    }
                    // mine left it absent, or removed it
                    (_, None, _) => {}
                    (bv, Some(mv), tv) => {
                        let merged = match tv {
                            None => mv.clone(),
                            Some(tv) => merge3(bv.unwrap_or(&Value::Null), mv, tv),
                        };
                        out.insert(k.clone(), merged);
                    }
                }
            }
            Value::Object(out)
        }
        (_, Value::Array(m), Value::Array(t)) => {
            let empty = Vec::new();
            let b = base.as_array().unwrap_or(&empty);
            let removed: Vec<&Value> = b.iter().filter(|x| !m.contains(x)).collect();
            let mut out: Vec<Value> = t.iter().filter(|x| !removed.contains(x)).cloned().collect();
            for x in m {
                if !b.contains(x) && !out.contains(x) {
                    out.push(x.clone());
                }
            }
            Value::Array(out)
        }
        _ => mine.clone(),
    }
}

fn lock_path(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.lock", path.display()))
}

/// Read-modify-write of `path` under the exclusive lock `<path>.lock`: merge `mine` (changed since `base`) onto the file as it is
/// now (read with `load`, the same normalisation that produced `base`), write the result with `write` (atomic), and return it (the
/// caller's new state and new base).
///
/// # Errors
/// The lock cannot be opened or taken, or `write` fails.
pub fn save_merged(
    path: &Path,
    base: &Value,
    mine: &Value,
    load: impl FnOnce(&Path) -> Value,
    write: impl FnOnce(&Path, &Value) -> std::io::Result<()>,
) -> std::io::Result<Value> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let lk = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .read(true)
        .open(lock_path(path))?;
    lk.lock()?;
    let theirs = load(path);
    let merged = merge3(base, mine, &theirs);
    let r = write(path, &merged);
    let _ = lk.unlock();
    r.map(|()| merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn merge_keeps_both_sides_and_mine_wins_a_conflict() {
        let base = json!({"items": {"a": {"o": 1}}, "docs": ["d1"], "status": "open"});
        let mine = json!({"items": {"a": {"o": 1}, "b": {"o": 2}}, "docs": ["d1", "d2"], "status": "open"});
        let theirs = json!({"items": {"a": {"o": 1}, "c": {"o": 3}}, "docs": ["d1", "d3"], "status": "done"});
        assert_eq!(
            merge3(&base, &mine, &theirs),
            json!({"items": {"a": {"o": 1}, "b": {"o": 2}, "c": {"o": 3}}, "docs": ["d1", "d3", "d2"], "status": "done"})
        );
        // a key mine removed stays removed; a scalar both changed goes to mine
        let base = json!({"x": {"error": "e", "o": "error"}});
        let mine = json!({"x": {"o": "written"}});
        let theirs = json!({"x": {"error": "e", "o": "dropped"}, "y": 1});
        assert_eq!(
            merge3(&base, &mine, &theirs),
            json!({"x": {"o": "written"}, "y": 1})
        );
        // no concurrent writer: mine exactly
        assert_eq!(merge3(&base, &mine, &base), mine);
    }
}
