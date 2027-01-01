//! D33: the one configuration directory of a workspace. Every workspace data file that lives in a `config/` directory
//! (`alias_guard.json`, `entity_anchors.json`, `holidays.json`, the word files they name) is looked up in `<root>/config` first, then
//! in `<corpus>/config` as a fallback, so a workspace whose files are only in the corpus keeps working. When both directories hold
//! the same file, the root's is read and a named warning says the other is not. The two are one directory when `corpus_dir` is `.`.
//!
//! D32: a file that is present but does not parse, or holds a value of the wrong type, is refused by its reader with a message that
//! names the file and the key (never the value), in the wording of the pull configuration (`<file> <key> must be ...`). A reader
//! that cannot refuse without stopping reads reports the refusal once per process as a `WARNING:` line on stderr ([`warn_once`]).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// The name of the configuration directory under the workspace root (and under the corpus, the fallback).
pub const DIR: &str = "config";

/// Where a configuration file was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    /// the file that is read
    pub path: PathBuf,
    /// the directory holding it (a relative path in the file is relative to it)
    pub dir: PathBuf,
    /// set when the other directory holds the same file too: it is not read
    pub warning: Option<String>,
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// The configuration directories of a workspace, in the order they are searched: `<root>/config`, then `<corpus>/config` (either
/// may be unknown: an environment workspace has no root, a default guard neither).
#[must_use]
pub fn dirs(root: Option<&Path>, corpus: Option<&Path>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for d in [root, corpus].into_iter().flatten() {
        let c = d.join(DIR);
        if !out.iter().any(|o| same_file(o, &c)) {
            out.push(c);
        }
    }
    out
}

/// The configuration file `file` of the workspace (`None`: in neither directory). A path that exists but is not a file (a
/// directory named `alias_guard.json`) counts as present, so its reader refuses it rather than skipping it.
#[must_use]
pub fn locate(root: Option<&Path>, corpus: Option<&Path>, file: &str) -> Option<Located> {
    let found: Vec<PathBuf> = dirs(root, corpus)
        .into_iter()
        .filter(|d| d.join(file).exists())
        .collect();
    let first = found.first()?;
    let warning = found.get(1).map(|other| {
        format!(
            "WARNING: {file} is in {} and in {}: the first is read, the second is not (move or delete one)",
            first.display(),
            other.display()
        )
    });
    Some(Located {
        path: first.join(file),
        dir: first.clone(),
        warning,
    })
}

/// Print `msg` on stderr once per process (the same text again is not printed). Returns whether it was printed.
pub fn warn_once(msg: &str) -> bool {
    static SEEN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| Mutex::new(HashSet::new()));
    let new = seen.lock().map_or(true, |mut s| s.insert(msg.to_string()));
    if new {
        eprintln!("{msg}");
    }
    new
}

/// The text of a present configuration file, or the refusal `<file> cannot be read` / `<file> is not UTF-8 text`.
///
/// # Errors
/// The file cannot be read.
pub fn read_text(path: &Path, name: &str) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|_| format!("{name} cannot be read"))?;
    String::from_utf8(bytes).map_err(|_| format!("{name} is not UTF-8 text"))
}

/// A list of strings at `key` of `m` (absent: `None`), or the refusal `<file> <key> must be a list of strings` /
/// `<file> <key>[i] must be a string`.
///
/// # Errors
/// Not a list, or an item that is not a string.
pub fn strings(
    m: &serde_json::Map<String, serde_json::Value>,
    file: &str,
    key: &str,
) -> Result<Option<Vec<String>>, String> {
    match m.get(key) {
        None => Ok(None),
        Some(serde_json::Value::Array(a)) => a
            .iter()
            .enumerate()
            .map(|(i, v)| {
                v.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| format!("{file} {key}[{i}] must be a string"))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        Some(_) => Err(format!("{file} {key} must be a list of strings")),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn root_first_then_corpus_and_a_warning_for_both() {
        let t = std::env::temp_dir().join(format!("tks-config-dir-{}", std::process::id()));
        let root = t.join("ws");
        let corpus = root.join("corpus");
        std::fs::create_dir_all(root.join(DIR)).unwrap();
        std::fs::create_dir_all(corpus.join(DIR)).unwrap();
        assert_eq!(locate(Some(&root), Some(&corpus), "a.json"), None);
        std::fs::write(corpus.join(DIR).join("a.json"), "{}").unwrap();
        let l = locate(Some(&root), Some(&corpus), "a.json").unwrap();
        assert_eq!(l.path, corpus.join(DIR).join("a.json"));
        assert!(l.warning.is_none());
        std::fs::write(root.join(DIR).join("a.json"), "{}").unwrap();
        let l = locate(Some(&root), Some(&corpus), "a.json").unwrap();
        assert_eq!(l.path, root.join(DIR).join("a.json"));
        assert!(
            l.warning
                .as_deref()
                .is_some_and(|w| w.contains("a.json") && !w.contains("{}"))
        );
        // corpus_dir `.`: one directory, no warning
        let l = locate(Some(&root), Some(&root.join(".")), "a.json").unwrap();
        assert!(l.warning.is_none());
        std::fs::remove_dir_all(&t).unwrap();
    }
}
