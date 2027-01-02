//! Commitment corrections: deterministic repairs of STORED commitment rows, kept in a reversible sidecar (port of
//! `tks/commitment_fix.py`, docs/DECISIONS.md CF-1..CF-8). This module holds the read side (`hidden_reason`, the sidecar map
//! `corrections_map`, the retriever hook); the rules are in [`rules`], plan / apply / undo / reapply and the review data in [`ops`].

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use tks_core::SortDyn;

use serde_json::{Map, Value};
use tks_engine::read::Retriever;
use tks_store::Row;

#[cfg(test)]
mod class_tests;
#[cfg(test)]
mod class_tests_a6b;
#[cfg(test)]
mod class_tests_a9f;
#[cfg(test)]
mod class_tests_d43;
#[cfg(test)]
mod class_tests_d45;
#[cfg(test)]
mod class_tests_dp;
#[cfg(test)]
mod class_tests_dp3;
#[cfg(test)]
mod class_tests_fr;
#[cfg(test)]
mod class_tests_lh;
#[cfg(test)]
mod class_tests_oa;
#[cfg(test)]
mod class_tests_rp;
#[cfg(test)]
mod class_tests_undo;
pub mod ops;
pub mod prune;
pub mod rules;
pub mod template;

pub const VERSION: i64 = 1;
/// D06: the version of a `fix apply` undo file. Version 2 adds `after` (each changed row's columns as the apply set them) and
/// `sidecar_after` (each row's sidecar entry as the apply left it); an undo restores a row only when it still holds `after`. A
/// file without `after` (version 1) is not checked and restores nothing (`unchecked`).
pub const UNDO_VERSION: i64 = 2;
pub const SIDECAR: &str = "commitment_fixes.json";
pub const REVIEW_QUEUE: &str = "commitment_review.json";
pub const OPEN: [&str; 4] = ["open", "planned", "blocked", "hedged"];
pub const COLUMNS: [&str; 13] = [
    "owner_surface",
    "owner_entity_id",
    "due",
    "due_raw",
    "due_basis",
    "due_confidence",
    "due_end",
    "status",
    "stated_by",
    "stated_at",
    "flags",
    "kind",
    "text",
];
/// The flag names the entity page reads (`tks.entity_view RECORD_MARKS`): reason -> flag.
pub const HIDE_FLAGS: [(&str, &str); 3] =
    [("duplicate", "duplicate"), ("stale", "stale"), ("noise", "noise")];
pub const RULE_FLAGS: [(&str, &str); 9] = [
    ("layout", "fix_layout"),
    ("due", "fix_due"),
    ("stated_by", "fix_stated_by"),
    ("status", "fix_status"),
    ("thread", "fix_thread"),
    ("owner_name", "fix_owner_name"),
    ("addressee", "fix_addressee"),
    ("review", "fix_review"),
    ("human", "fix_human"),
];
/// RX-2 `template` runs after `duplicate`: a hidden copy is not counted as an open item of its document. RX-13 `thread` runs after
/// `status` (a later message's completion first, then the conditional and owner-role repairs). R5-4 `owner_name` is not listed: a plan
/// runs it only when named (`--rules owner_name`). OA-1 `addressee` runs after `thread` (its owner-role repair first).
pub const ALL_RULES: [&str; 9] = [
    "layout",
    "due",
    "stated_by",
    "status",
    "thread",
    "addressee",
    "stale",
    "duplicate",
    "template",
];
pub const HEAD_PREFIX: &str = "commitment:";
pub use tks_asks::my_asks::STALE_AFTER_DAYS;

/// The flags of a row (`flags_of`).
#[must_use]
pub fn flags_of(flags: Option<&str>) -> Vec<String> {
    flags
        .unwrap_or("")
        .split(',')
        .filter(|f| !f.is_empty())
        .map(str::to_string)
        .collect()
}

/// `duplicate` / `stale` / `noise` when the row is hidden by default, else `None` (`hidden_reason`).
#[must_use]
pub fn hidden_reason(flags: Option<&str>) -> Option<&'static str> {
    let fl = flags_of(flags);
    if fl.iter().any(|f| f == "superseded_duplicate") {
        return Some("duplicate");
    }
    HIDE_FLAGS
        .iter()
        .find(|(_, f)| fl.iter().any(|x| x == f))
        .map(|(k, _)| *k)
}

/// `<corpus_out>/commitment_fixes.json`.
#[must_use]
pub fn sidecar_path(corpus_out: &Path) -> PathBuf {
    corpus_out.join(SIDECAR)
}

/// `load_sidecar`: `{version, corrections: {rec_id: correction}}`; a missing or malformed file is empty.
#[must_use]
pub fn load_sidecar(corpus_out: &Path) -> Value {
    let got = std::fs::read_to_string(sidecar_path(corpus_out))
        .ok()
        .and_then(|t| tks_core::json::parse_str(&t).ok())
        .filter(|v| v.get("corrections").is_some_and(Value::is_object));
    got.unwrap_or_else(|| serde_json::json!({"version": VERSION, "corrections": {}}))
}

/// The stored row flags only `commitments fix apply` writes: the rule marks `fix_*` (FR-1). The hide flags (`duplicate`, `stale`,
/// `noise`) are not counted: a row may carry them without a correction (an imported or hand-made row; conformance
/// `commitment_fix.plan_rows`).
fn fix_marks() -> Vec<&'static str> {
    RULE_FLAGS.iter().map(|(_, f)| *f).collect()
}

/// FR-1: refuse to plan or apply against a corrections sidecar that does not belong to the rows. Two cases, each named in the error:
/// the rows carry the `fix_*` marks only `fix apply` writes but the sidecar the workspace resolves (`Workspace::corpus_out`) has no correction
/// (missing, empty, or a copy whose output directory is named after another directory); or the sidecar holds corrections and none of
/// them names a stored row (the sidecar of another workspace); or the output directory named after the corpus directory holds a
/// different, non-empty sidecar (a copy that was corrected under its own name). A workspace with no marks and no sidecar passes.
///
/// # Errors
/// `INVALID_REQUEST` naming the sidecar path, the marked row count, and the directory named after the corpus directory when it differs.
pub fn check_sidecar(
    store: &dyn tks_store::Store,
    ws: &tks_workspace::Workspace,
) -> Result<(), tks_core::Error> {
    let out = ws.corpus_out();
    let side = load_sidecar(&out);
    let corr = side["corrections"].as_object().cloned().unwrap_or_default();
    let marks = fix_marks();
    let rows = store.query("SELECT rec_id, flags FROM commitments", &[])?;
    let marked = rows
        .iter()
        .filter(|r| {
            flags_of(r.get("flags").and_then(Value::as_str))
                .iter()
                .any(|f| marks.contains(&f.as_str()))
        })
        .count();
    let other = ws
        .corpus_out_by_dir()
        .map(|d| {
            format!(
                " (the directory named after the corpus directory, {}, is not used)",
                d.display()
            )
        })
        .unwrap_or_default();
    let bad = |m: String| Err(tks_core::Error::new(tks_core::ErrorCode::InvalidRequest, m));
    if let Some(d) = ws.corpus_out_by_dir() {
        let theirs = load_sidecar(&d)["corrections"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        if !theirs.is_empty() && theirs != corr {
            return bad(format!(
                "two corrections sidecars disagree: {} ({} correction(s), the workspace's own, out/<workspace.json name>) and {} ({} \
                 correction(s), named after the directory); refusing to plan or apply until one is chosen (move the other away)",
                sidecar_path(&out).display(),
                corr.len(),
                sidecar_path(&d).display(),
                theirs.len()
            ));
        }
    }
    if marked > 0 && corr.is_empty() {
        return bad(format!(
            "{marked} commitment row(s) carry correction marks but the corrections sidecar {} is missing or empty{other}; \
             refusing to plan against it (a copy of a workspace keeps its output directory out/<workspace.json name>)",
            sidecar_path(&out).display()
        ));
    }
    if !corr.is_empty() && !rows.is_empty() {
        let ids: std::collections::HashSet<&str> = rows
            .iter()
            .filter_map(|r| r.get("rec_id").and_then(Value::as_str))
            .collect();
        if !corr.keys().any(|k| ids.contains(k.as_str())) {
            return bad(format!(
                "the corrections sidecar {} names {} row(s) and none of them is stored here: it belongs to another workspace{other}",
                sidecar_path(&out).display(),
                corr.len()
            ));
        }
    }
    Ok(())
}

/// `root_of(side, rid)`: the canonical record a hidden duplicate stands for (`None` on a cycle).
#[must_use]
pub fn root_of(side: &Map<String, Value>, rid: &str) -> Option<String> {
    let canon = |x: &str| {
        side.get(x)
            .and_then(|c| c.get("canonical"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let hidden_dup =
        |x: &str| side.get(x).and_then(|c| c.get("hide")).and_then(Value::as_str) == Some("duplicate");
    let mut seen = vec![rid.to_string()];
    let mut x = canon(rid)?.to_string();
    while hidden_dup(&x) {
        let Some(next) = canon(&x) else { break };
        if seen.contains(&x) {
            return None;
        }
        seen.push(x.clone());
        x = next.to_string();
    }
    Some(x)
}

/// `corrections_map(ws)`: the sidecar's corrections by id, and `{canonical: [hidden duplicates]}`.
#[derive(Debug, Default, Clone)]
pub struct CorrectionsMap {
    pub by_id: Map<String, Value>,
    pub also_in: BTreeMap<String, Vec<String>>,
}

#[must_use]
pub fn corrections_map(corpus_out: &Path) -> CorrectionsMap {
    let side = load_sidecar(corpus_out);
    let by_id = side["corrections"].as_object().cloned().unwrap_or_default();
    let mut also: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (rid, e) in &by_id {
        let canon = e
            .get("canonical")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
        if canon
            && e.get("hide").and_then(Value::as_str) == Some("duplicate")
            && let Some(root) = root_of(&by_id, rid)
        {
            also.entry(root).or_default().push(rid.clone());
        }
    }
    for v in also.values_mut() {
        v.sort_dyn();
    }
    CorrectionsMap { by_id, also_in: also }
}

type Stamp = Option<(std::time::SystemTime, u64)>;
/// A per-path cache of a value read from a file, with the file's stamp.
type StampCache<T> = std::sync::OnceLock<std::sync::Mutex<HashMap<PathBuf, (Stamp, T)>>>;

fn stamp(p: &Path) -> Stamp {
    std::fs::metadata(p)
        .ok()
        .map(|m| (m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len()))
}

/// The corpus output directory of the workspace a retriever reads (`W.of(store).corpus_out`), kept per corpus directory while its
/// `workspace.json` is unchanged.
#[must_use]
pub fn corpus_out_of(rt: &Retriever<'_>) -> Option<PathBuf> {
    static CACHE: StampCache<Option<PathBuf>> = std::sync::OnceLock::new();
    // the workspace this process opened for the store (`W.of(store)`): its corpus_out is the parent of its cache directory
    if let Some((_, cache)) = tks_engine::read::workspace_of(rt.store)
        && let Some(out) = cache.parent()
    {
        return Some(out.to_path_buf());
    }
    let corpus = rt
        .catalog
        .docs_dir()
        .and_then(Path::parent)
        .map(Path::to_path_buf);
    let root = tks_asks::workspace_root(rt.store, corpus.as_deref())?;
    let st = stamp(&root.join("workspace.json"));
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    if let Ok(c) = cache.lock()
        && let Some((s, v)) = c.get(&root)
        && *s == st
    {
        return v.clone();
    }
    let got = tks_workspace::Workspace::open(&root, true, None)
        .ok()
        .map(|w| w.corpus_out());
    if let Ok(mut c) = cache.lock() {
        c.insert(root, (st, got.clone()));
    }
    got
}

impl tks_engine::read::Corrections for CorrectionsMap {
    fn hidden_reason(&self, row: &Row) -> Option<&'static str> {
        hidden_reason(row.get("flags").and_then(Value::as_str))
    }
    fn by_id(&self) -> &Map<String, Value> {
        &self.by_id
    }
    fn also_in(&self) -> &BTreeMap<String, Vec<String>> {
        &self.also_in
    }
}

/// A sidecar map shared between retrievers while its file is unchanged.
struct Shared(std::sync::Arc<CorrectionsMap>);

impl tks_engine::read::Corrections for Shared {
    fn hidden_reason(&self, row: &Row) -> Option<&'static str> {
        hidden_reason(row.get("flags").and_then(Value::as_str))
    }
    fn by_id(&self) -> &Map<String, Value> {
        &self.0.by_id
    }
    fn also_in(&self) -> &BTreeMap<String, Vec<String>> {
        &self.0.also_in
    }
}

/// `corrections_map` of a corpus output directory, read once per stamp (mtime, size) of the sidecar file.
#[must_use]
pub fn corrections_cached(corpus_out: &Path) -> std::sync::Arc<CorrectionsMap> {
    static CACHE: StampCache<std::sync::Arc<CorrectionsMap>> = std::sync::OnceLock::new();
    let p = sidecar_path(corpus_out);
    let st = stamp(&p);
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    if let Ok(c) = cache.lock()
        && let Some((s, v)) = c.get(&p)
        && *s == st
    {
        return std::sync::Arc::clone(v);
    }
    let got = std::sync::Arc::new(corrections_map(corpus_out));
    if let Ok(mut c) = cache.lock() {
        c.insert(p, (st, std::sync::Arc::clone(&got)));
    }
    got
}

/// The hook factory of `tks_engine::read::set_commitment_hooks` (`Retriever.corrections`; a workspace that cannot be found reads
/// no correction, as the reference's `except Exception`).
#[must_use]
pub fn factory(rt: &Retriever<'_>) -> Box<dyn tks_engine::read::Corrections> {
    match corpus_out_of(rt) {
        Some(p) => Box::new(Shared(corrections_cached(&p))),
        None => Box::new(CorrectionsMap::default()),
    }
}

/// Register both commitment hooks (addressees and corrections); `false` when they were already set.
pub fn register_hooks() -> bool {
    tks_engine::read::set_commitment_hooks(tks_asks::Addressees::factory, factory)
}
