//! `tools/pull/pull_state.py` (the last-pull mark per source) and `tools/pull/known_ids.py` (which source items are already documents).

use serde_json::{Map, Value, json};
use std::path::Path;
use std::sync::LazyLock;
use tks_core::SortDyn;

use crate::make_doc::{PResult, PullError, write_private};
use crate::pyjson::py_str;
use crate::pyrx::{M, Regex};

pub const SEEN_MAX: usize = 2000;
static ISO: LazyLock<Regex> = LazyLock::new(|| Regex::constant(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z", 0));

fn refused<T>(m: impl Into<String>) -> PResult<T> {
    Err(PullError::Refused(m.into()))
}

/// `{"version": 1, "sources": {}}`.
#[must_use]
pub fn empty_state() -> Value {
    json!({"version": 1, "sources": {}})
}

/// `pull_state.advance`: a new state with `source` moved to `when`; backwards only with `force`; `seen` merged (only when the time
/// does not move), at most [`SEEN_MAX`], newest last.
pub fn advance(state: &Value, source: &str, when: &str, seen: &[Value], force: bool) -> PResult<Value> {
    if !crate::sources::valid_name(source) {
        return refused(format!("bad source name {source:?} ([a-z][a-z0-9_-]{{0,31}})"));
    }
    if !ISO.full(when) {
        return refused(format!("time must look like 2026-12-09T18:30:00Z, not {when:?}"));
    }
    let mut new = state.clone();
    let Value::Object(top) = &mut new else {
        return refused("not a pull-state object");
    };
    let sources = top.entry("sources").or_insert_with(|| Value::Object(Map::new()));
    let Value::Object(sources) = sources else {
        return refused("sources is not a table");
    };
    let cur = sources
        .get(source)
        .filter(|v| crate::pyjson::truthy(v))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let old = cur
        .get("last_pull")
        .filter(|v| crate::pyjson::truthy(v))
        .map(py_str);
    if let Some(o) = &old
        && when < o.as_str()
        && !force
    {
        return refused(format!(
            "{source}: {when} is before the stored {o}; pass --force to move it back"
        ));
    }
    let mut keep: Vec<Value> = if old.as_deref() == Some(when) {
        cur.get("seen")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    for k in seen {
        if !keep.contains(k) {
            keep.push(k.clone());
        }
    }
    let start = keep.len().saturating_sub(SEEN_MAX);
    // other keys of the source (the Slack per-channel `channels` marks) are kept
    let mut entry = cur.as_object().cloned().unwrap_or_default();
    entry.insert("last_pull".into(), json!(when));
    entry.insert("seen".into(), json!(keep[start..].to_vec()));
    sources.insert(source.to_string(), Value::Object(entry));
    top.insert("version".into(), json!(1));
    Ok(new)
}

/// `pull_state.load` (a missing file is the empty state).
pub fn load(path: &Path) -> PResult<Value> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(empty_state()),
        Err(e) => return refused(format!("{}: {e}", path.display())),
    };
    let mut d: Value = tks_core::json::parse_str(&text)
        .map_err(|e| PullError::Refused(format!("{}: not valid JSON ({e})", path.display())))?;
    let Value::Object(m) = &mut d else {
        return refused(format!("{}: not a pull-state file", path.display()));
    };
    if m.get("sources").is_some_and(|s| !s.is_object()) {
        return refused(format!("{}: not a pull-state file", path.display()));
    }
    m.entry("version").or_insert(json!(1));
    m.entry("sources").or_insert(json!({}));
    Ok(d)
}

/// `pull_state.save`: `indent=1, sort_keys=True` plus a newline, 0600, atomic.
pub fn save(path: &Path, state: &Value) -> PResult<()> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).map_err(|e| PullError::Refused(e.to_string()))?;
    }
    write_private(path, &(crate::pyjson::indent1_sorted().dumps(state) + "\n"))
        .map_err(|e| PullError::Refused(format!("{}: {e}", path.display())))
}

/// `pull_state.update`: read-modify-write under an exclusive lock on `<path>.lock`.
pub fn update(path: &Path, source: &str, when: &str, seen: &[Value], force: bool) -> PResult<Value> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).map_err(|e| PullError::Refused(e.to_string()))?;
    }
    let lock_path = format!("{}.lock", path.display());
    let lk = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .read(true)
        .open(&lock_path)
        .map_err(|e| PullError::Refused(format!("{lock_path}: {e}")))?;
    lk.lock()
        .map_err(|e| PullError::Refused(format!("{lock_path}: {e}")))?;
    let res = load(path)
        .and_then(|st| advance(&st, source, when, seen, force))
        .and_then(|st| save(path, &st).map(|()| st));
    let _ = lk.unlock();
    res
}

/// A Slack `ts` as `(seconds, microseconds)` for ordering.
fn ts_key(v: &Value) -> Option<(i64, i64)> {
    let t = py_str(v);
    let (a, b) = t.split_once('.').unwrap_or((t.as_str(), "0"));
    Some((a.parse().ok()?, format!("{b:0<6}").get(..6)?.parse().ok()?))
}

/// SL-6: `sources.<source>.channels` merged with `marks` (`{channel: ts}`), each channel's mark only ever moving forward, under the
/// same lock as [`update`].
pub fn update_marks(path: &Path, source: &str, marks: &Map<String, Value>) -> PResult<Value> {
    if !crate::sources::valid_name(source) {
        return refused(format!("bad source name {source:?}"));
    }
    let lock_path = format!("{}.lock", path.display());
    let lk = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .read(true)
        .open(&lock_path)
        .map_err(|e| PullError::Refused(format!("{lock_path}: {e}")))?;
    lk.lock()
        .map_err(|e| PullError::Refused(format!("{lock_path}: {e}")))?;
    let res = load(path).and_then(|mut st| {
        let src = st["sources"]
            .as_object_mut()
            .map(|m| m.entry(source).or_insert_with(|| json!({})));
        let Some(Value::Object(src)) = src else {
            return refused("sources is not a table");
        };
        let ch = src.entry("channels").or_insert_with(|| json!({}));
        let Value::Object(ch) = ch else {
            return refused("channels is not a table");
        };
        for (c, ts) in marks {
            if ts_key(ts).is_some() && ch.get(c).and_then(ts_key) < ts_key(ts) {
                ch.insert(c.clone(), ts.clone());
            }
        }
        save(path, &st).map(|()| st)
    });
    let _ = lk.unlock();
    res
}

// ------------------------------------------------------------------------------------------------ known_ids

static ID_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::constant(r"^Id:[ \t]*(.+?)[ \t]*$", M));
static SOURCE_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::constant(r"^Source:[ \t]*(.+?)[ \t]*$", M));

/// `known_ids.scan`: `{"<source id>": {doc_id, external_key, date, modified, source}}` and the duplicated source ids.
pub fn known_scan(workspace: &Path) -> PResult<(Map<String, Value>, Vec<String>)> {
    let read = |p: &Path| {
        std::fs::read_to_string(p).map_err(|e| PullError::Refused(format!("{}: {e}", p.display())))
    };
    let parse = |p: &Path, t: &str| {
        tks_core::json::parse_str(t).map_err(|e| PullError::Refused(format!("{}: {e}", p.display())))
    };
    let wsj = workspace.join("workspace.json");
    let mf = parse(&wsj, &read(&wsj)?)?;
    let corpus_dir = mf
        .get("poc")
        .and_then(|p| p.get("corpus_dir"))
        .map_or_else(|| "corpus".to_string(), py_str);
    let corpus = workspace.join(corpus_dir);
    let mp = corpus.join("manifest.json");
    let manifest = parse(&mp, &read(&mp)?)?;
    let Value::Object(manifest) = manifest else {
        return refused("manifest.json is not an object");
    };
    let mut ids: Vec<&String> = manifest.keys().collect();
    ids.sort_dyn();
    let mut out = Map::new();
    let mut dup = Vec::new();
    for doc_id in ids {
        let meta = &manifest[doc_id];
        let Some(file) = meta.get("file") else {
            return refused(format!("manifest entry {doc_id} has no file"));
        };
        let f = corpus.join("docs").join(py_str(file));
        if !f.is_file() {
            continue;
        }
        let bytes = std::fs::read(&f).map_err(|e| PullError::Refused(e.to_string()))?;
        let text = String::from_utf8_lossy(&bytes);
        let head: String = text.chars().take(2000).collect();
        let head = head.split("\n\n").next().unwrap_or("").to_string();
        let hc: Vec<char> = head.chars().collect();
        let Some(m) = ID_LINE.search(&hc) else { continue };
        let key = m.text(&hc, 1).unwrap_or_default();
        let source = SOURCE_LINE.search(&hc).and_then(|s| s.text(&hc, 1));
        let truthy = |k: &str| meta.get(k).filter(|v| crate::pyjson::truthy(v)).cloned();
        let entry = json!({"doc_id": doc_id, "external_key": truthy("source").unwrap_or_else(|| json!(doc_id)),
                           "date": meta.get("date").cloned().unwrap_or(Value::Null),
                           "modified": truthy("modified").unwrap_or_else(|| meta.get("date").cloned().unwrap_or(Value::Null)),
                           "source": source});
        if out.contains_key(&key) {
            dup.push(key.clone());
        }
        out.insert(key, entry);
    }
    dup.sort_dyn();
    dup.dedup();
    Ok((out, dup))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks() {
        let s = advance(
            &empty_state(),
            "email",
            "2026-12-09T18:00:00Z",
            &[json!("k1")],
            false,
        )
        .unwrap_or_default();
        assert_eq!(
            s,
            json!({"version": 1, "sources": {"email": {"last_pull": "2026-12-09T18:00:00Z", "seen": ["k1"]}}})
        );
        assert!(advance(&s, "email", "2026-12-08T18:00:00Z", &[], false).is_err());
        assert!(advance(&s, "email", "2026-12-09 18:00:00", &[], false).is_err());
    }
}
