//! The read side over a store (`tks/doccat.py`, `tks/search.py`, `tks/retrieve.py` as they are used by `documents_list`,
//! `search` and `commitments_query`): nothing here writes.
//!
//! * [`DocCatalog`]: the documents of a corpus (manifest + the first bytes of each file + per-document row counts);
//! * [`Retriever`]: a snapshot of the registry with the lookup tables of the reference (exact forms, first names, variants);
//! * [`documents_list`], [`search`], [`commitments_query`]: the three operations. Each takes its keyword arguments as a JSON
//!   object (the reference's `**kw`) and returns the JSON result the reference returns (compared as parsed JSON; scores are
//!   floats rounded to 4 places by `tks_core::numeric`).
//!
//! The pure parts (tokens, query grammar, BM25, argument checks, title matching) are in `tks-search`. Which rows an automatic
//! decision touched (`provenance_maps`) lives in `tks-autopromote`, which sits above the engine: the caller passes it in as a
//! [`Provenance`].

use crate::ctable::Col;
use crate::revisions::RevisionView;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use tks_candidates::Form;
use tks_core::CollectBTree;
use tks_core::numeric::{q3f, quantise};
use tks_core::{Error, ErrorCode};
use tks_matcher::{Index, score_entity};
use tks_search::args::{self, OPEN_STATUSES, RECORD_STATUSES};
use tks_search::corpus::{Corpus, Folds, KIND_ORDER, kind_order, order_key};
use tks_search::doccat;
use tks_search::query::{Parsed, Registry, expand_units, parse_query_folded};
use tks_search::tokens::{stems, tokenize};
use tks_store::{Result, Row, Store, row_str};
use tks_textnorm::{casefold, is_py_space, loose_key};

/// Rows touched by an automatic (flagged, reversible) decision: `{facts, records, entities}` -> the text shown as provenance
/// (`tks_autopromote::review::provenance_maps`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Provenance {
    pub facts: BTreeMap<String, String>,
    pub records: BTreeMap<String, String>,
    pub entities: BTreeMap<String, String>,
}

/// How a process computes [`Provenance`] from a store (`tks_autopromote::review::provenance_maps` lives above the engine, so the process
/// that links both registers it once, like the ingest hook).
pub type ProvenanceFn = fn(&dyn Store) -> Result<Provenance>;

static PROVENANCE: std::sync::OnceLock<ProvenanceFn> = std::sync::OnceLock::new();

/// Register the provenance function of this process. Returns `false` when one is already registered (the first one stays).
pub fn set_provenance_fn(f: ProvenanceFn) -> bool {
    PROVENANCE.set(f).is_ok()
}

/// The rows touched by a live automatic decision: the registered function of this process, else `readproj::provenance_maps` (the
/// projection lives on the read side, `tks/readproj.py`).
///
/// Kept per store while its change token holds (a server computes it for every read otherwise).
pub fn provenance_of(store: &dyn Store) -> Result<Provenance> {
    thread_local! {
        static PROV_CACHE: RefCell<Option<(String, Provenance)>> = const { RefCell::new(None) };
    }
    let key = read_token(store).map(|t| format!("{}\u{0}{t}", store.path()));
    if let Some(k) = &key
        && let Some(p) = PROV_CACHE.with(|c| {
            c.borrow()
                .as_ref()
                .filter(|(x, _)| x == k)
                .map(|(_, p)| p.clone())
        })
    {
        return Ok(p);
    }
    let p = match PROVENANCE.get() {
        Some(f) => f(store)?,
        None => crate::readproj::provenance_maps(store)?,
    };
    if let Some(k) = key {
        PROV_CACHE.with(|c| *c.borrow_mut() = Some((k, p.clone())));
    }
    Ok(p)
}

/// The result limit of `commitments_query` groups.
const MAX_LIMIT: usize = 200;
/// HR-0 (2026-12-20): the document flag of the removed `possible_hr` keyword screen. Old manifests may still carry it; the catalogue
/// drops it on read, so no row, page or filter sees it.
pub const RETIRED_HR_FLAG: &str = "possible_hr";
const ROW_OWNER_FLAGS: [&str; 6] = [
    "owner_unverified",
    "owner_inferred_author",
    "owner_tbd",
    "owner_composite",
    "due_resolved_postpass",
    "due_period",
];
const HEAD_BYTES: usize = 4096;

pub(crate) fn bad(msg: impl Into<String>) -> Error {
    Error::new(ErrorCode::InvalidRequest, msg)
}

use tks_core::SortDyn;
use tks_textnorm::py_strip;

/// Python truthiness of a column value, as text: a non-empty string.
pub(crate) fn text(r: &Row, k: &str) -> Option<String> {
    row_str(r, k).filter(|s| !s.is_empty()).map(str::to_string)
}

/// A column that may be NULL: its string, or `None`.
pub(crate) fn opt(r: &Row, k: &str) -> Option<String> {
    row_str(r, k).map(str::to_string)
}

pub(crate) fn val(r: &Row, k: &str) -> Value {
    r.get(k).cloned().unwrap_or(Value::Null)
}

pub(crate) fn or_null(s: Option<&str>) -> Value {
    s.map_or(Value::Null, |x| json!(x))
}

/// `(x or "")[:10] or None`.
fn date10(s: Option<&str>) -> Option<String> {
    let d: String = s.unwrap_or("").chars().take(10).collect();
    if d.is_empty() { None } else { Some(d) }
}

/// Python's `f"{x}"` of an optional string.
fn py_opt(s: Option<&str>) -> String {
    s.unwrap_or("None").to_string()
}

pub(crate) fn json_list(t: Option<&str>) -> Vec<Value> {
    match t.filter(|t| !t.is_empty()).map(tks_core::json::parse_str) {
        Some(Ok(Value::Array(a))) => a,
        _ => Vec::new(),
    }
}

pub(crate) fn json_obj(t: Option<&str>) -> Value {
    match t.filter(|t| !t.is_empty()).map(tks_core::json::parse_str) {
        Some(Ok(v)) => v,
        _ => Value::Null,
    }
}

/// The quote texts of a fact row (`source_spans_json`: strings or `{quote}` objects).
pub fn quotes_of(r: &Row) -> Vec<String> {
    json_list(row_str(r, "source_spans_json"))
        .iter()
        .filter_map(|x| match x {
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            Value::Object(o) => o
                .get("quote")
                .and_then(Value::as_str)
                .filter(|q| !q.is_empty())
                .map(str::to_string),
            _ => None,
        })
        .collect()
}

/// `args[key]` of a JSON object of keyword arguments (`Null` when absent).
pub(crate) fn arg<'a>(a: &'a Map<String, Value>, k: &str) -> &'a Value {
    a.get(k).unwrap_or(&Value::Null)
}

pub(crate) fn arg_str(a: &Map<String, Value>, k: &str) -> Result<Option<String>> {
    match arg(a, k) {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s.clone())),
        _ => Err(bad(format!("{k} must be a string"))),
    }
}

/// `x is not None` then `bool(x)`.
pub(crate) fn arg_bool(a: &Map<String, Value>, k: &str) -> Result<Option<bool>> {
    match arg(a, k) {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(*b)),
        _ => Err(bad(format!("{k} must be true or false"))),
    }
}

/// A flag the reference reads with Python truthiness (`if detail:`, `bool(unconfirmed)`): `None` when absent or null.
pub(crate) fn arg_truthy(a: &Map<String, Value>, k: &str) -> Option<bool> {
    match arg(a, k) {
        Value::Null => None,
        v => Some(tks_core::pyval::truthy(v)),
    }
}

pub(crate) fn known_args(a: &Map<String, Value>, allowed: &[&str]) -> Result<()> {
    match a.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(k) => Err(bad(format!("unexpected argument {k}"))),
        None => Ok(()),
    }
}

fn cursor_offset(a: &Map<String, Value>) -> Result<Option<u64>> {
    match arg(a, "cursor") {
        Value::Null => Ok(None),
        Value::String(c) if c.is_empty() => Ok(None),
        Value::String(c) => c
            .strip_prefix('o')
            .filter(|d| !d.is_empty() && d.chars().all(|ch| ch.is_ascii_digit()))
            .and_then(|d| d.parse::<u64>().ok())
            .map(Some)
            .ok_or_else(|| bad("cursor must be a value returned as next_cursor")),
        _ => Err(bad("cursor must be a value returned as next_cursor")),
    }
}

fn usize_of(n: u64) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

/// `_casefold_set(v)`: `None` for an absent value, else the case-folded items (a string is split on commas).
fn casefold_set(v: &Value) -> Option<BTreeSet<String>> {
    match v {
        Value::Null => None,
        Value::String(s) if s.is_empty() => None,
        Value::Array(a) if a.is_empty() => None,
        Value::String(s) => Some(
            s.split(',')
                .map(py_strip)
                .filter(|x| !x.is_empty())
                .map(casefold)
                .collect(),
        ),
        Value::Array(a) => Some(a.iter().map(|x| casefold(&args::py_str(x))).collect()),
        other => Some(std::iter::once(casefold(&args::py_str(other))).collect()),
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// the document catalogue
// ---------------------------------------------------------------------------------------------------------------------

/// `(title, source_type)` of a document file.
type Head = (Option<String>, Option<String>);

/// What a [`DocCatalog`] reads from the manifest and the store: shared by every catalogue of one database state (the retriever
/// cache, [`Retriever::new`]).
#[derive(Debug, Default)]
pub struct CatalogData {
    entries: BTreeMap<String, Map<String, Value>>,
    docs_dir: Option<PathBuf>,
    manifest: Option<PathBuf>,
    counts: BTreeMap<String, [i64; 3]>,
    first_seen: BTreeMap<String, String>,
    stated: BTreeMap<String, i64>,
    /// file key (`doc_key(source_doc)`) -> the `doc_id`s of the rows read from it, where the two differ (storage migration 5)
    files: BTreeMap<String, BTreeSet<String>>,
    /// file key -> document id (`DocCatalog.canonical`), built on first use
    by_file: std::cell::OnceCell<BTreeMap<String, String>>,
    /// document key -> the manifest id its entry was read under
    ids: BTreeMap<String, String>,
    /// D12: document key -> the head of the text of the revision the database holds, for an entry the manifest shows ahead of it
    /// (the document file already holds the next revision's text)
    held_heads: BTreeMap<String, Head>,
}

/// A snapshot of the documents of one workspace: manifest entries, titles from the first bytes of each file, and the per-document
/// row counts (`tks/doccat.py::DocCatalog`).
pub struct DocCatalog<'a> {
    /// the catalogue describes one store's state (the store is read once, by [`CatalogData::load`])
    store: std::marker::PhantomData<&'a dyn Store>,
    data: std::rc::Rc<CatalogData>,
    plain: RefCell<HashMap<String, Map<String, Value>>>,
    heads: RefCell<HashMap<PathBuf, Head>>,
    /// MW-1: the directory of this workspace's read memos ([`memo_dir`]): the thread memos this catalogue and its retriever use are
    /// the ones of this workspace, and only they are written there
    memo: Option<PathBuf>,
}

impl std::ops::Deref for DocCatalog<'_> {
    type Target = CatalogData;
    fn deref(&self) -> &CatalogData {
        &self.data
    }
}

impl std::fmt::Debug for DocCatalog<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocCatalog")
            .field("documents", &self.entries.len())
            .finish_non_exhaustive()
    }
}

thread_local! {
    /// The heads (title, source type) of document files this thread read, by path and file signature, per workspace (MW-1): each
    /// workspace's memo is primed from that workspace's `<corpus_out>/cache/heads.rs.bin` and written back there when it grew (the
    /// catalogue reads the head of every document), never into another's.
    static HEADS: ExitLeak<RefCell<WsMemos<HeadMemo>>> = const { ExitLeak(RefCell::new(Vec::new())) };
}

#[derive(Default)]
struct HeadMemo {
    map: HashMap<String, (String, Head)>,
    primed: bool,
    added: usize,
}

fn heads_key() -> String {
    format!("heads|{}", tks_search::bin::code_key())
}

/// The size, modification time and inode of a file (what its head is a function of, with its path).
fn file_sig(p: &Path) -> Option<String> {
    let m = std::fs::metadata(p).ok()?;
    #[cfg(unix)]
    let ino = std::os::unix::fs::MetadataExt::ino(&m);
    #[cfg(not(unix))]
    let ino = 0u64;
    Some(format!("{}:{ino}", tks_core::fsio::size_mtime(&m)))
}

/// [`head_info`] through the thread's head memo of the workspace whose memo directory is `memo` ([`DocCatalog`]'s).
fn cached_head(memo: Option<&Path>, p: &Path) -> Head {
    let Some(sig) = file_sig(p) else {
        return head_info(p);
    };
    let key = p.to_string_lossy().to_string();
    HEADS.with(|m| {
        let mut slots = m.borrow_mut();
        let mm = ws_memo(&mut slots, memo);
        if !mm.primed {
            mm.primed = true;
            if let Some(buf) = memo.and_then(|d| std::fs::read(memo_file(d, "heads")).ok()) {
                let read = || -> Option<Vec<(String, String, Head)>> {
                    let mut r = tks_search::bin::Reader::open(&buf, &heads_key())?;
                    let n = r.usize()?;
                    let mut v = Vec::with_capacity(n.min(1 << 20));
                    for _ in 0..n {
                        v.push((r.str()?, r.str()?, (r.opt_str()?, r.opt_str()?)));
                    }
                    r.done().then_some(v)
                };
                for (k, sg, h) in read().unwrap_or_default() {
                    mm.map.entry(k).or_insert((sg, h));
                }
            }
        }
        if let Some((sg, h)) = mm.map.get(&key)
            && *sg == sig
        {
            return h.clone();
        }
        let h = head_info(p);
        mm.map.insert(key, (sig, h.clone()));
        mm.added += 1;
        h
    })
}

/// Write the head memo of the workspace whose memo directory is `memo` when this thread read new heads for it; another workspace's
/// memo is never written there (MW-1).
fn save_heads(memo: Option<&Path>) {
    let Some(dir) = memo else { return };
    let path = memo_file(dir, "heads");
    HEADS.with(|m| {
        let mut slots = m.borrow_mut();
        let Some((_, m)) = slots.iter_mut().find(|(d, _)| same_dir(d.as_deref(), Some(dir))) else {
            return;
        };
        if m.added == 0 {
            return;
        }
        m.added = 0;
        let mut keys: Vec<&String> = m.map.keys().collect();
        keys.sort_dyn();
        let mut w = tks_search::bin::Writer::new();
        w.usize(keys.len());
        for k in keys {
            let (sg, (a, b)) = &m.map[k];
            w.str(k);
            w.str(sg);
            w.opt_str(a.as_deref());
            w.opt_str(b.as_deref());
        }
        tks_search::bin::write_file(&path, &w.finish(&heads_key()));
    });
}

fn head_info(path: &Path) -> Head {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(path) else {
        return (None, None);
    };
    let mut raw = Vec::with_capacity(HEAD_BYTES);
    if file.take(HEAD_BYTES as u64).read_to_end(&mut raw).is_err() {
        return (None, None);
    }
    doccat::head_of(&String::from_utf8_lossy(&raw))
}

/// The revision of a manifest entry: an integer >= 1, else 1 (`revisions::docs::meta_revision`).
fn entry_revision(meta: &Map<String, Value>) -> i64 {
    meta.get("revision")
        .filter(|v| !v.is_boolean())
        .and_then(Value::as_i64)
        .filter(|r| *r >= 1)
        .unwrap_or(1)
}

/// D12: a manifest entry written for a revision after `rev` (the one the database holds), as it was at `rev`: the revision and its
/// listed revisions up to it (revision 1 has neither, as a new document's entry), and the date of `rev` (its listed date, else the
/// stored revision's anchor date); a `modified` date follows it, as a put sets both.
fn hold_entry(meta: &mut Map<String, Value>, rev: i64, anchor: Option<&str>) {
    let listed = meta
        .get("revisions")
        .and_then(Value::as_array)
        .and_then(|a| {
            a.iter()
                .find(|r| r.get("revision").and_then(Value::as_i64) == Some(rev))
        })
        .and_then(|r| r.get("date"))
        .and_then(Value::as_str)
        .filter(|d| !d.is_empty())
        .map(str::to_string);
    if rev <= 1 {
        meta.remove("revision");
        meta.remove("revisions");
    } else {
        meta.insert("revision".into(), json!(rev));
        if let Some(Value::Array(a)) = meta.get_mut("revisions") {
            a.retain(|r| r.get("revision").and_then(Value::as_i64).is_none_or(|x| x <= rev));
        }
    }
    if let Some(d) = listed.or_else(|| anchor.filter(|d| !d.is_empty()).map(str::to_string)) {
        if meta.get("modified").is_some_and(|v| !v.is_null()) {
            meta.insert("modified".into(), json!(d));
        }
        meta.insert("date".into(), json!(d));
    }
}

/// D30: the title of a document in the document views (`documents.list`, `documents.get`): its manifest `title`, else the title of
/// its file's head.
#[must_use]
pub fn view_title(meta: Option<&Map<String, Value>>, head: Option<&str>) -> Option<String> {
    meta.and_then(|m| m.get("title"))
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .or(head)
        .map(str::to_string)
}

/// A document's manifest entry and its title in the document views ([`document_entry`]).
pub type DocumentEntry = (Map<String, Value>, Option<String>);

/// D12 / D30: one document as the catalogue shows it (`documents.get`): its manifest entry held to the database's revision
/// ([`CatalogData::hold_to_db`]) and its title by [`view_title`]. `None` when the manifest has no entry of that id.
///
/// # Errors
/// A store error.
pub fn document_entry(store: &dyn Store, corpus_dir: &Path, doc_id: &str) -> Result<Option<DocumentEntry>> {
    let mut data = CatalogData::default();
    data.load_entries(store, corpus_dir)?;
    let key = doccat::doc_key(Some(doc_id));
    if data.ids.get(&key).map(String::as_str) != Some(doc_id) {
        return Ok(None);
    }
    let Some(meta) = data.entries.get(&key).cloned() else {
        return Ok(None);
    };
    let cat = DocCatalog::with_data(store, std::rc::Rc::new(data));
    let head = cat.title_of_file(&key, Some(&meta)).0;
    save_heads(cat.memo.as_deref());
    let title = view_title(Some(&meta), head.as_deref());
    Ok(Some((meta, title)))
}

impl CatalogData {
    /// Read the manifest of `corpus_dir` (if any), as the database has committed it ([`CatalogData::hold_to_db`]), and the
    /// per-document row counts of `store`.
    fn load(store: &dyn Store, corpus_dir: Option<&Path>) -> Result<Self> {
        let mut cat = Self::default();
        if let Some(dir) = corpus_dir {
            cat.load_entries(store, dir)?;
        }
        let (counts, first_seen, stated, files) = persisted(
            store,
            "catalog_counts",
            || {
                let mut c = Self::default();
                c.load_counts(store)?;
                Ok((c.counts, c.first_seen, c.stated, c.files))
            },
            |(counts, first, stated, files), w| {
                w.usize(counts.len());
                for (k, v) in counts {
                    w.str(k);
                    for x in v {
                        w.u64(enc_i64(*x));
                    }
                }
                w.usize(first.len());
                for (k, v) in first {
                    w.str(k);
                    w.str(v);
                }
                w.usize(stated.len());
                for (k, v) in stated {
                    w.str(k);
                    w.u64(enc_i64(*v));
                }
                w.usize(files.len());
                for (k, v) in files {
                    w.str(k);
                    w.strs(&v.iter().collect::<Vec<_>>());
                }
            },
            |r| {
                let mut counts = BTreeMap::new();
                for _ in 0..r.usize()? {
                    let k = r.str()?;
                    counts.insert(k, [dec_i64(r.u64()?), dec_i64(r.u64()?), dec_i64(r.u64()?)]);
                }
                let mut first = BTreeMap::new();
                for _ in 0..r.usize()? {
                    let k = r.str()?;
                    first.insert(k, r.str()?);
                }
                let mut stated = BTreeMap::new();
                for _ in 0..r.usize()? {
                    let k = r.str()?;
                    stated.insert(k, dec_i64(r.u64()?));
                }
                let mut files = BTreeMap::new();
                for _ in 0..r.usize()? {
                    let k = r.str()?;
                    files.insert(k, r.strs()?.into_iter().collect());
                }
                Some((counts, first, stated, files))
            },
        )?;
        cat.counts = counts;
        cat.first_seen = first_seen;
        cat.stated = stated;
        cat.files = files;
        Ok(cat)
    }

    /// The manifest entries of `dir` (`manifest.json`, `docs/`), held to the database ([`CatalogData::hold_to_db`]).
    fn load_entries(&mut self, store: &dyn Store, dir: &Path) -> Result<()> {
        let mf = dir.join("manifest.json");
        if mf.is_file()
            && let Some(Value::Object(m)) = std::fs::read_to_string(&mf)
                .ok()
                .and_then(|t| tks_core::json::parse_str(&t).ok())
        {
            for (k, v) in m {
                if let Value::Object(o) = v {
                    let key = doccat::doc_key(Some(&k));
                    self.ids.insert(key.clone(), k);
                    self.entries.insert(key, o);
                }
            }
        }
        self.manifest = Some(mf);
        self.docs_dir = Some(dir.join("docs"));
        self.hold_to_db(store)
    }

    /// D12: the catalogue never runs ahead of the database. A put of a document's next revision writes the manifest (and the
    /// document file) inside its unit of work, before it commits its rows; a reader in that window, or after a crash there (until
    /// the next writable open records or heals it), read revision N+1 from the files beside revision N's rows. So each document's
    /// revision is the one of the `documents` table (`current_revision`): an entry ahead of it is shown as it was at that revision
    /// (its listed revisions up to it, that revision's date from the entry's `revisions` list, else from the revision's row; the
    /// head of that revision's stored text). An entry the database is at or ahead of is left as it is, and so is an entry without a
    /// row: a new document's entry is written before its row exists by `poc.ingest_doc` too, which leaves the row to the next
    /// backfill, so such an entry is a committed state as well.
    fn hold_to_db(&mut self, store: &dyn Store) -> Result<()> {
        if self.entries.is_empty() || !store.has_table("documents")? {
            return Ok(());
        }
        let rows = store.query(
            "SELECT doc_id, current_revision FROM documents ORDER BY doc_id",
            &[],
        )?;
        let cur: BTreeMap<String, (String, i64)> = rows
            .iter()
            .filter_map(|r| {
                let id = row_str(r, "doc_id")?;
                Some((
                    doccat::doc_key(Some(id)),
                    (id.to_string(), tks_store::row_i64(r, "current_revision")?),
                ))
            })
            .collect_btree();
        let held: Vec<(String, String, i64)> = self
            .entries
            .iter()
            .filter_map(|(k, meta)| {
                let (id, n) = cur.get(k)?;
                (*n < entry_revision(meta)).then(|| (k.clone(), id.clone(), *n))
            })
            .collect();
        for (k, id, n) in held {
            let row = store
                .query(
                    "SELECT anchor_date, text FROM document_revisions WHERE doc_id=? AND revision=? ORDER BY revision",
                    &[json!(id), json!(n)],
                )?
                .into_iter()
                .next();
            let Some(meta) = self.entries.get_mut(&k) else {
                continue;
            };
            hold_entry(meta, n, row.as_ref().and_then(|r| row_str(r, "anchor_date")));
            if let Some(text) = row.as_ref().and_then(|r| row_str(r, "text")) {
                let cut: String = text.chars().take(HEAD_BYTES).collect();
                self.held_heads.insert(k, doccat::head_of(&cut));
            }
        }
        Ok(())
    }

    fn bump(&mut self, doc: Option<&str>, field: usize, n: i64, observed: Option<String>) {
        let k = doccat::doc_key(doc);
        self.counts.entry(k.clone()).or_insert([0; 3])[field] += n;
        if let Some(o) = observed {
            let slot = self.first_seen.entry(k).or_insert_with(|| o.clone());
            if o < *slot {
                *slot = o;
            }
        }
    }

    fn note_file(&mut self, r: &Row) {
        let k = doccat::doc_key(row_str(r, "source_doc"));
        if let Some(d) = row_str(r, "doc_id").filter(|d| !d.is_empty() && *d != k) {
            self.files.entry(k).or_default().insert(d.to_string());
        }
    }

    fn load_counts(&mut self, st: &dyn Store) -> Result<()> {
        let dismissed = st.dismissed_claims()?;
        let dcol = if st.has_column("facts", "doc_id")? {
            ", doc_id"
        } else {
            ""
        };
        for r in st.query(
            &format!("SELECT source_doc, claim_key, observed_at{dcol} FROM facts ORDER BY fact_id"),
            &[],
        )? {
            self.note_file(&r);
            if !dismissed.contains(row_str(&r, "claim_key").unwrap_or("")) {
                let d = doccat::row_doc(row_str(&r, "doc_id"), row_str(&r, "source_doc"));
                self.bump(Some(&d), 0, 1, date10(row_str(&r, "observed_at")));
            }
        }
        if st.has_table("staged_facts")? {
            for r in st.query(
                &format!("SELECT source_doc, claim_key, observed_at{dcol} FROM staged_facts WHERE status IN ('open','promoted') ORDER BY fact_id"),
                &[],
            )? {
                self.note_file(&r);
                if !dismissed.contains(row_str(&r, "claim_key").unwrap_or("")) {
                    let d = doccat::row_doc(row_str(&r, "doc_id"), row_str(&r, "source_doc"));
                    self.bump(Some(&d), 1, 1, date10(row_str(&r, "observed_at")));
                }
            }
        }
        if st.has_table("commitments")? {
            for r in st.query(
                "SELECT source_doc, COUNT(*) AS n, MIN(observed_at) AS o FROM commitments GROUP BY source_doc ORDER BY source_doc",
                &[],
            )? {
                let n = tks_store::row_i64(&r, "n").unwrap_or(0);
                self.bump(row_str(&r, "source_doc"), 2, n, date10(row_str(&r, "o")));
            }
            if st.has_column("commitments", "stated_by")? {
                for r in st.query(
                    "SELECT source_doc, COUNT(*) AS n FROM commitments WHERE stated_by IS NOT NULL GROUP BY source_doc ORDER BY source_doc",
                    &[],
                )? {
                    *self.stated.entry(doccat::doc_key(row_str(&r, "source_doc"))).or_insert(0) +=
                        tks_store::row_i64(&r, "n").unwrap_or(0);
                }
            }
        }
        Ok(())
    }
}

impl<'a> DocCatalog<'a> {
    /// The catalogue of `store`'s workspace; `corpus_dir` holds `manifest.json` and `docs/` (`None`: only the documents that
    /// have rows are known).
    pub fn new(store: &'a dyn Store, corpus_dir: Option<&Path>) -> Result<Self> {
        Ok(Self::with_data(
            store,
            std::rc::Rc::new(CatalogData::load(store, corpus_dir)?),
        ))
    }

    fn with_data(store: &'a dyn Store, data: std::rc::Rc<CatalogData>) -> Self {
        Self {
            store: std::marker::PhantomData,
            data,
            plain: RefCell::new(HashMap::new()),
            heads: RefCell::new(HashMap::new()),
            memo: memo_dir(store),
        }
    }

    /// Every document key known (manifest or rows), sorted.
    #[must_use]
    pub fn keys(&self) -> Vec<String> {
        let mut s: BTreeSet<String> = self.entries.keys().cloned().collect();
        s.extend(self.counts.keys().cloned());
        s.into_iter().collect()
    }

    /// The manifest entry of a document key.
    #[must_use]
    pub fn entry(&self, key: &str) -> Option<&Map<String, Value>> {
        self.entries.get(key)
    }

    /// Every manifest entry by document key.
    #[must_use]
    pub fn entries(&self) -> &BTreeMap<String, Map<String, Value>> {
        &self.entries
    }

    /// `<corpus>/docs`, when the catalogue has a corpus directory.
    #[must_use]
    pub fn docs_dir(&self) -> Option<&Path> {
        self.docs_dir.as_deref()
    }

    /// The manifest this catalogue was read from.
    #[must_use]
    pub fn manifest_path(&self) -> Option<&Path> {
        self.manifest.as_deref()
    }

    fn knows(&self, key: &str) -> bool {
        self.entries.contains_key(key) || self.counts.contains_key(key)
    }

    /// `DocCatalog.canonical`: a document key as given, or the document id when `key` is the file name of one (manifest `file`, or the
    /// `source_doc` of rows that carry a different `doc_id`: storage migration 5). Unknown keys are returned unchanged.
    #[must_use]
    pub fn canonical(&self, key: &str) -> String {
        let key = doccat::doc_key(Some(key));
        if self.knows(&key) {
            return key;
        }
        let by_file = self.by_file.get_or_init(|| {
            let mut m: BTreeMap<String, String> = BTreeMap::new();
            for (k, meta) in &self.entries {
                if let Some(f) = meta.get("file").and_then(Value::as_str) {
                    m.entry(doccat::doc_key(Some(f))).or_insert_with(|| k.clone());
                }
            }
            for (f, ids) in &self.files {
                if let Some(first) = ids.iter().next() {
                    m.entry(f.clone()).or_insert_with(|| first.clone());
                }
            }
            m
        });
        by_file.get(&key).cloned().unwrap_or(key)
    }

    fn title_of_file(
        &self,
        key: &str,
        meta: Option<&Map<String, Value>>,
    ) -> (Option<String>, Option<String>) {
        if let Some(h) = self.held_heads.get(key) {
            return h.clone();
        }
        let Some(dir) = &self.docs_dir else {
            return (None, None);
        };
        let mut cands: Vec<String> = Vec::new();
        if let Some(f) = meta
            .and_then(|m| m.get("file"))
            .and_then(Value::as_str)
            .filter(|f| !f.is_empty())
        {
            cands.push(f.to_string());
        }
        cands.push(format!("{key}.md"));
        for c in cands {
            let p = dir.join(c);
            if p.is_file() {
                if let Some(h) = self.heads.borrow().get(&p) {
                    return h.clone();
                }
                let h = cached_head(self.memo.as_deref(), &p);
                self.heads.borrow_mut().insert(p, h.clone());
                return h;
            }
        }
        (None, None)
    }

    /// `[facts, staged, commitments]` of a document: the `counts` of [`DocCatalog::item`] without building the item.
    #[must_use]
    pub fn row_counts(&self, key: &str) -> [i64; 3] {
        self.counts.get(&self.canonical(key)).copied().unwrap_or([0; 3])
    }

    /// One document as an item (`with_counts`: `counts` and `commitments_stated_by`).
    #[must_use]
    pub fn item(&self, key: &str, with_counts: bool) -> Map<String, Value> {
        let key = self.canonical(key);
        let mut out = if with_counts {
            None
        } else {
            self.plain.borrow().get(&key).cloned()
        }
        .unwrap_or_else(|| {
            let meta = self.entries.get(&key);
            let (title, source_type) = self.title_of_file(&key, meta);
            let empty = Value::Object(Map::new());
            let metav = meta.map_or(empty.clone(), |m| Value::Object(m.clone()));
            let (date, basis) = match meta
                .filter(|m| !m.is_empty())
                .and_then(|_| tks_dates::doc_anchor(&metav))
            {
                Some((d, b)) => (Some(d.format("%Y-%m-%d").to_string()), Some(b.to_string())),
                None => match meta
                    .and_then(|m| m.get("date"))
                    .and_then(tks_dates::parse_date_value)
                {
                    Some(d) => (Some(d.format("%Y-%m-%d").to_string()), Some("date".to_string())),
                    None => match self.first_seen.get(&key) {
                        Some(d) => (Some(d.clone()), Some("first_observed_at".to_string())),
                        None => (None, None),
                    },
                },
            };
            let mut flags: Vec<String> = match meta.and_then(|m| m.get("flags")) {
                Some(Value::Array(a)) => a.iter().filter_map(|f| f.as_str().map(str::to_string)).collect(),
                Some(Value::String(s)) => s.chars().map(String::from).collect(),
                _ => Vec::new(),
            };
            // HR-0: the possible_hr screen is removed; a flag an older manifest still carries is read and dropped, so no answer shows it
            flags.retain(|f| f != RETIRED_HR_FLAG);
            flags.sort_dyn();
            let sget = |k: &str| {
                meta.and_then(|m| m.get(k))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            };
            let kind = sget("type");
            let revision = meta
                .and_then(|m| m.get("revision"))
                .and_then(|r| if r.is_boolean() { None } else { r.as_i64() })
                .filter(|r| *r >= 1)
                .unwrap_or(1);
            let mut o = Map::new();
            o.insert("doc_id".into(), json!(key));
            o.insert("title".into(), or_null(title.as_deref()));
            o.insert("date".into(), or_null(date.as_deref()));
            o.insert("date_basis".into(), or_null(basis.as_deref()));
            o.insert("created".into(), or_null(sget("created").as_deref()));
            o.insert("modified".into(), or_null(sget("modified").as_deref()));
            o.insert("kind".into(), or_null(kind.as_deref()));
            o.insert("fidelity".into(), or_null(kind.as_deref()));
            o.insert("source_type".into(), or_null(source_type.as_deref()));
            o.insert("age".into(), or_null(sget("age").as_deref()));
            o.insert("flags".into(), json!(flags));
            o.insert(
                "possible_hr".into(),
                json!(flags.iter().any(|f| f == "possible_hr")),
            );
            o.insert("revision".into(), json!(revision));
            o.insert("state".into(), json!("active"));
            o.insert("in_manifest".into(), json!(self.entries.contains_key(&key)));
            if !with_counts {
                self.plain.borrow_mut().insert(key.clone(), o.clone());
            }
            o
        });
        if with_counts {
            let c = self.counts.get(&key).copied().unwrap_or([0; 3]);
            out.insert(
                "counts".into(),
                json!({"facts": c[0], "staged": c[1], "commitments": c[2]}),
            );
            if let Some(n) = self.stated.get(&key).filter(|n| **n != 0) {
                out.insert("commitments_stated_by".into(), json!(n));
            }
        }
        out
    }

    /// Row decoration `{doc_title, doc_date, doc_kind}` for a `source_doc` value.
    #[must_use]
    pub fn info(&self, doc: Option<&str>) -> Map<String, Value> {
        let it = self.item(doc.unwrap_or(""), false);
        let mut o = Map::new();
        o.insert("doc_title".into(), it["title"].clone());
        o.insert("doc_date".into(), it["date"].clone());
        o.insert("doc_kind".into(), it["kind"].clone());
        o
    }

    /// Matching items, newest first (date descending, doc id ascending; undated last).
    #[allow(clippy::too_many_arguments)]
    pub fn find(
        &self,
        title: Option<&str>,
        date_from: Option<&str>,
        date_to: Option<&str>,
        kind: &Value,
        source_type: &Value,
        with_rows: Option<bool>,
    ) -> Vec<Map<String, Value>> {
        let qt = title.map(tokenize).unwrap_or_default();
        let (kinds, srcs) = (casefold_set(kind), casefold_set(source_type));
        // T-11 (rows-a4): a kind that names a kind of document (`ticket`, `mail`, `chat`, `meeting`, `design`, or a `Source:` type such
        // as `slack`) matches by the one source-kind test (WP3-5); any other value is the manifest type (a fidelity), as before
        let named: BTreeSet<tks_textnorm::kind::SourceKind> = kinds
            .iter()
            .flatten()
            .filter_map(|k| tks_textnorm::kind::named_kind(k))
            .collect();
        let mut out: Vec<Map<String, Value>> = Vec::new();
        for key in self.keys() {
            let it = self.item(&key, true);
            let s = |k: &str| it[k].as_str().map(str::to_string);
            if !qt.is_empty() && !doccat::title_matches(s("title").as_deref(), &qt) {
                continue;
            }
            if kinds.as_ref().is_some_and(|k| {
                !k.contains(&casefold(&s("kind").unwrap_or_default()))
                    && !tks_textnorm::kind::doc_kind(s("source_type").as_deref(), s("kind").as_deref())
                        .is_some_and(|dk| named.contains(&dk))
            }) {
                continue;
            }
            if srcs
                .as_ref()
                .is_some_and(|k| !k.contains(&casefold(&s("source_type").unwrap_or_default())))
            {
                continue;
            }
            let date = s("date");
            if date_from.is_some_and(|f| !f.is_empty() && date.as_deref().is_none_or(|d| d < f)) {
                continue;
            }
            if date_to.is_some_and(|t| !t.is_empty() && date.as_deref().is_none_or(|d| d > t)) {
                continue;
            }
            if let Some(w) = with_rows {
                let n: i64 = it["counts"]
                    .as_object()
                    .map_or(0, |c| c.values().filter_map(Value::as_i64).sum());
                if (n > 0) != w {
                    continue;
                }
            }
            out.push(it);
        }
        out.sort_by_cached_key_dyn(|x| {
            let date = x["date"].as_str().map(str::to_string);
            let mirrored: String = date
                .as_deref()
                .unwrap_or("")
                .chars()
                .map(|c| {
                    c.to_digit(10)
                        .filter(|_| c.is_ascii_digit())
                        .map_or(c, |d| char::from(b'9' - u8::try_from(d).unwrap_or(0)))
                })
                .collect();
            (
                date.is_none(),
                mirrored,
                x["doc_id"].as_str().unwrap_or("").to_string(),
            )
        });
        out
    }

    /// `doc=` argument -> the set of document keys, or `None` for "no filter". An id that is known (or has rows) resolves to
    /// itself; any other text is a title query. A spec that matches nothing gives the EMPTY set.
    #[must_use]
    pub fn resolve(&self, spec: &str) -> Option<BTreeSet<String>> {
        if spec.is_empty() {
            return None;
        }
        let key = doccat::doc_key(Some(py_strip(spec)));
        if self.knows(&key) {
            return Some(std::iter::once(key).collect());
        }
        let by_file: BTreeSet<String> = self
            .entries
            .iter()
            .filter(|(_, m)| {
                m.get("file")
                    .and_then(Value::as_str)
                    .is_some_and(|f| doccat::doc_key(Some(f)) == key)
            })
            .map(|(k, _)| k.clone())
            .collect();
        if !by_file.is_empty() {
            return Some(by_file);
        }
        if let Some(ids) = self.files.get(&key) {
            return Some(ids.clone());
        }
        if tokenize(spec).is_empty() {
            return Some(std::iter::once(key).collect());
        }
        Some(
            self.find(Some(spec), None, None, &Value::Null, &Value::Null, None)
                .iter()
                .filter_map(|i| i["doc_id"].as_str().map(str::to_string))
                .collect(),
        )
    }
}

impl DocCatalog<'_> {
    /// `DocCatalog.resolve(spec)` with the full selector of P7-50: `null` / `""` / `[]` = no filter (`None`); an id (with or without `.md`) or
    /// title words (a string); a LIST of those (the union; a list holding a non-string is `INVALID_REQUEST`); anything else is
    /// `INVALID_REQUEST` (`field: doc`). A selector that names nothing is the EMPTY set.
    pub fn resolve_spec(&self, spec: &Value) -> Result<Option<BTreeSet<String>>> {
        let bad_doc = || {
            let mut e = bad("doc must be a document id, title words, or a list of them");
            e.details = Some(json!({"field": "doc"}));
            e
        };
        match spec {
            Value::Null => Ok(None),
            Value::String(s) => Ok(self.resolve(s)),
            Value::Array(items) => {
                let mut parts: Vec<&str> = Vec::new();
                for x in items {
                    let Value::String(s) = x else {
                        return Err(bad_doc());
                    };
                    if !s.trim_matches(is_py_space).is_empty() {
                        parts.push(s);
                    }
                }
                if parts.is_empty() {
                    return Ok(None);
                }
                let mut out = BTreeSet::new();
                for x in parts {
                    out.extend(self.resolve(x).unwrap_or_default());
                }
                Ok(Some(out))
            }
            _ => Err(bad_doc()),
        }
    }
}

/// `documents.list`: documents by title words, date range, kind, source type, flags; newest first.
/// Arguments: `title, date_from, date_to, kind, fidelity, source_type, possible_hr, flags_any, with_rows, state, age, limit, offset,
/// cursor`. -> `{items, total, limit_applied, offset, truncated, next_cursor}`.
pub fn documents_list(cat: &DocCatalog<'_>, kw: &Value) -> Result<Value> {
    let empty = Map::new();
    let a = kw.as_object().unwrap_or(&empty);
    known_args(
        a,
        &[
            "title",
            "date_from",
            "date_to",
            "kind",
            "fidelity",
            "source_type",
            "possible_hr",
            "flags_any",
            "with_rows",
            "state",
            "age",
            "limit",
            "offset",
            "cursor",
        ],
    )?;
    let date_from = args::check_date("date_from", arg(a, "date_from"))?;
    let date_to = args::check_date("date_to", arg(a, "date_to"))?;
    let cursor = cursor_offset(a)?;
    let offset_v = cursor.map_or_else(|| arg(a, "offset").clone(), |o| json!(o));
    let lim = usize::try_from(args::check_limit(arg(a, "limit"), 50)?).unwrap_or(usize::MAX);
    let off = usize_of(args::check_offset(&offset_v)?);
    let state = arg_str(a, "state")?;
    let mut items: Vec<Map<String, Value>> =
        if state.as_deref().is_some_and(|s| !s.is_empty() && s != "active") {
            Vec::new()
        } else {
            let kind = if tks_core::pyval::truthy(arg(a, "kind")) {
                arg(a, "kind")
            } else {
                arg(a, "fidelity")
            };
            let title = arg_str(a, "title")?.filter(|t| !t.is_empty());
            // HR-0 / D30: `possible_hr` is a plain flag no document carries; it is accepted (checked as a boolean) and ignored
            arg_bool(a, "possible_hr")?;
            let mut items = cat.find(
                title.as_deref(),
                date_from.as_deref(),
                date_to.as_deref(),
                kind,
                arg(a, "source_type"),
                arg_bool(a, "with_rows")?,
            );
            if let Some(fl) = casefold_set(arg(a, "flags_any")) {
                items.retain(|i| {
                    i["flags"].as_array().is_some_and(|f| {
                        f.iter()
                            .any(|x| x.as_str().is_some_and(|x| fl.contains(&casefold(x))))
                    })
                });
            }
            if let Some(age) = arg_str(a, "age")?.filter(|x| !x.is_empty()) {
                items.retain(|i| i["age"].as_str() == Some(age.as_str()));
            }
            items
        };
    let total = items.len();
    let page: Vec<Value> = items
        .drain(..)
        .skip(off)
        .take(lim)
        .map(|mut it| {
            // D30: the title of the document views ([`view_title`]), as `documents.get` shows it
            let id = it["doc_id"].as_str().unwrap_or("").to_string();
            let t = view_title(cat.entry(&id), it["title"].as_str());
            it.insert("title".into(), or_null(t.as_deref()));
            Value::Object(it)
        })
        .collect();
    let more = total > off + page.len();
    Ok(json!({
        "items": page, "total": total, "limit_applied": lim, "offset": off, "truncated": more,
        "next_cursor": if more { json!(format!("o{}", off + page.len())) } else { Value::Null },
    }))
}

// ---------------------------------------------------------------------------------------------------------------------
// the retriever
// ---------------------------------------------------------------------------------------------------------------------

/// Which form of an entity an exact match hit; lower is better.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum FormKind {
    Id,
    Name,
    Alias,
}

impl FormKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Id => "id",
            Self::Name => "name",
            Self::Alias => "alias",
        }
    }
}

/// An insertion-ordered map of `entity_id -> kind` (the reference's dicts; the order decides ties).
type FormTable = HashMap<String, Vec<(String, FormKind)>>;

/// An entity the query refers to: `how` (`id` | `name` | `alias` | `first_name` | `likely_variant` | `possible_variant`).
#[derive(Debug, Clone)]
pub struct Target {
    pub entity_id: String,
    pub how: String,
    pub score: f64,
    pub reasons: Vec<String>,
}

/// How a row was linked to the query (`MATCH_ORDER`: best first).
#[derive(Debug, Clone)]
pub struct Link {
    pub kind: &'static str,
    pub score: f64,
    pub reasons: Vec<String>,
    pub entity: Option<String>,
    pub surface: Option<String>,
    /// `query_resolution`: how the query reached the entity (`how`, `score`), when the link went through one.
    pub qres: Option<(String, f64)>,
}

fn match_order(kind: &str) -> usize {
    [
        "entity",
        "alias",
        "surface",
        "likely_variant",
        "possible_variant",
        "quote",
    ]
    .iter()
    .position(|k| *k == kind)
    .unwrap_or(usize::MAX)
}

type SurfaceScore = Option<(&'static str, f64, Vec<String>)>;

/// A snapshot of the registry (entities, aliases), the dismissed claims, the provenance maps and the document catalogue, with
/// caches (`tks/retrieve.py::Retriever`).
pub struct Retriever<'a> {
    pub store: &'a dyn Store,
    pub prov: &'a Provenance,
    pub catalog: DocCatalog<'a>,
    /// `true`: rows a newer document revision withdrew stay visible (`include_history`)
    pub include_history: std::cell::Cell<bool>,
    /// what the retriever read from the store and the manifest; shared while the database is unchanged (see [`Retriever::new`])
    data: std::rc::Rc<RetrieverData>,
    search_idx: std::cell::OnceCell<std::sync::Arc<SearchIndex>>,
    err: RefCell<Option<Error>>,
}

/// The part of a [`Retriever`] that depends only on the database content and the manifest: built once per database state and
/// shared by every retriever of that state on this thread (the owner thread of a server keeps it between requests; rows 61-62 of
/// `docs/archive/RUST_PLAN.md` section 11). Reached through `Deref` (`rt.idx`, `rt.names`, ...).
pub struct RetrieverData {
    pub idx: Index,
    pub dismissed: BTreeSet<String>,
    pub names: BTreeMap<String, String>,
    /// `{entity_id: definition}` of the entities that have one.
    pub definitions: BTreeMap<String, String>,
    /// row provenance of revised documents (`RevisionView`); inactive when no document has two revisions
    pub rev: RevisionView,
    catalog: std::rc::Rc<CatalogData>,
    registry_forms: BTreeMap<String, Vec<String>>,
    by_key: FormTable,
    by_compact: FormTable,
    /// memo of pure functions of the content above (surface scores, matcher suggestions)
    score_cache: RefCell<HashMap<(String, String, bool), SurfaceScore>>,
    sugg_cache: RefCell<HashMap<String, Option<Value>>>,
    /// the suggestions file (`suggestions-v2.marshal` of the reference): keyed by the code and the matcher registry, read at the first
    /// miss, written when new suggestions were computed
    sugg_file: Option<(PathBuf, String)>,
    sugg_primed: std::cell::Cell<bool>,
    sugg_added: std::cell::Cell<usize>,
    /// the per-table versions this state was read at (`table_versions`), when the counters are installed
    versions: Option<BTreeMap<String, String>>,
    /// D13: the read key ([`retriever_key`]) this state was read at, when it held from before the first read to after the last
    /// (no write committed while it was read); `None` otherwise, or without a key
    loaded_at: Option<String>,
    /// memo of the read views built over this content (`rt._score_cache` of the reference: decision links, entity-page tables, ...)
    memo: RefCell<HashMap<String, std::rc::Rc<dyn std::any::Any>>>,
    addressees: std::cell::OnceCell<Box<dyn AddresseeLookup>>,
    corrections: std::cell::OnceCell<Box<dyn Corrections>>,
}

/// Who an ask is addressed to (`Retriever.addressees`, tks.addressee; package b implements it). Built once per database state.
pub trait AddresseeLookup {
    /// The workspace has an owner (the reader asks are addressed to).
    fn active(&self) -> bool;
    /// The owner's entity id.
    fn owner_id(&self) -> Option<&str>;
    /// The addressee of a commitment row (the owner's entity id), when the record asks the reader.
    fn of(&self, row: &Row) -> Option<String>;
    /// Write what this lookup computed to its disk cache, if it has one (called when a read ends).
    fn persist(&self) {}
    /// What happened to an open ask later in its own thread (RAS-1): the reader's reply, the records of the later messages. Derived at
    /// read time, never stored; `None` when nothing later is known.
    fn closure(&self, _row: &Row) -> Option<Value> {
        None
    }
    /// Whether the message that holds the row's quote was written by the reader (`None`: the document has no messages, or the
    /// quote is not found in one). In-process readers only (`commitments.asks`).
    fn said_by_reader(&self, _row: &Row) -> Option<bool> {
        None
    }
}

/// The commitment corrections sidecar (`Retriever.corrections`, `tks.commitment_fix`; package b implements it).
pub trait Corrections {
    /// Why a corrected commitment row is hidden (`duplicate` | `stale` | `noise`), if it is.
    fn hidden_reason(&self, row: &Row) -> Option<&'static str>;
    /// `corrections_map(...)["by_id"]`.
    fn by_id(&self) -> &Map<String, Value>;
    /// `corrections_map(...)["also_in"]`.
    fn also_in(&self) -> &BTreeMap<String, Vec<String>>;
}

#[derive(Debug)]
struct NoAddressees;
impl AddresseeLookup for NoAddressees {
    fn active(&self) -> bool {
        false
    }
    fn owner_id(&self) -> Option<&str> {
        None
    }
    fn of(&self, _row: &Row) -> Option<String> {
        None
    }
}

#[derive(Debug, Default)]
struct NoCorrections {
    by_id: Map<String, Value>,
    also_in: BTreeMap<String, Vec<String>>,
}
impl Corrections for NoCorrections {
    fn hidden_reason(&self, _row: &Row) -> Option<&'static str> {
        None
    }
    fn by_id(&self) -> &Map<String, Value> {
        &self.by_id
    }
    fn also_in(&self) -> &BTreeMap<String, Vec<String>> {
        &self.also_in
    }
}

/// Factories of the two commitment hooks.
pub type AddresseeFactory = fn(&Retriever<'_>) -> Box<dyn AddresseeLookup>;
/// See [`AddresseeFactory`].
pub type CorrectionsFactory = fn(&Retriever<'_>) -> Box<dyn Corrections>;

static COMMITMENT_HOOKS: std::sync::OnceLock<(AddresseeFactory, CorrectionsFactory)> =
    std::sync::OnceLock::new();

/// Register the commitment hooks (package b); the default reads no addressee and no correction. `false` when already set.
pub fn set_commitment_hooks(addressees: AddresseeFactory, corrections: CorrectionsFactory) -> bool {
    COMMITMENT_HOOKS.set((addressees, corrections)).is_ok()
}

impl std::fmt::Debug for RetrieverData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RetrieverData")
            .field("entities", &self.names.len())
            .finish_non_exhaustive()
    }
}

impl std::ops::Deref for Retriever<'_> {
    type Target = RetrieverData;
    fn deref(&self) -> &RetrieverData {
        &self.data
    }
}

/// Key of the retriever cache: store path, corpus directory, the store's change token and the manifest's mtime and size.
/// Tables the read side never reads (the work queue, request bookkeeping): a write to one leaves every read cache valid.
const UNREAD_TABLES: [&str; 5] = [
    "work_items",
    "leases",
    "work_item_responses",
    "idempotency_keys",
    "schema_migrations",
];

/// The row prefix of the counters in `sqlite_stat1` (`tbl`); the row `tv:` alone holds the epoch of the install.
const TV_PREFIX: &str = "tv:";

fn names_of(store: &dyn Store, sql: &str) -> Result<Vec<String>> {
    Ok(store
        .query(sql, &[])?
        .iter()
        .filter_map(|r| row_str(r, "name").map(str::to_string))
        .collect())
}

/// The tables whose writes are counted: every user table but the work queue (names the triggers can be written for).
fn counted_tables(store: &dyn Store) -> Result<Vec<String>> {
    Ok(names_of(
        store,
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    )?
    .into_iter()
    .filter(|n| !UNREAD_TABLES.contains(&n.as_str()))
    .filter(|n| n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
    .collect())
}

/// Install the per-table change counters (idempotent; a writer runs it when it opens a workspace). On every user table but the work
/// queue, AFTER INSERT / UPDATE / DELETE triggers `tv2_<table>_{ins,upd,del}` bump a counter; the read caches key on the counters of
/// the tables they read instead of `PRAGMA data_version`, so a work-queue write (tasks.next / heartbeat / submit) invalidates nothing on
/// the read side.
///
/// The counters live in SQLite's own `sqlite_stat1` (rows `tbl = 'tv:<table>'`, `idx` NULL, `stat` the count; the row `tv:` an epoch
/// nonce), which every table listing of the reference and of this port leaves out (`name NOT LIKE 'sqlite_%'`): a workspace keeps its
/// table count, its logical state and its schema version, and the reference's writes fire the triggers like any other. The query
/// planner ignores rows for tables that do not exist. A full `ANALYZE` rewrites `sqlite_stat1` and drops the counter rows: readers then
/// see them missing and key on `data_version` until the next writer open reinstalls them (under a new epoch, so no earlier key can match).
///
/// # Errors
/// A store error (the caller ignores it: the read side then falls back to `data_version`).
pub fn ensure_table_versions(store: &dyn Store) -> Result<()> {
    let tables: Vec<String> = counted_tables(store)?;
    let have: BTreeSet<String> = names_of(
        store,
        "SELECT name FROM sqlite_master WHERE type='trigger' AND substr(name, 1, 4) = 'tv2_'",
    )?
    .into_iter()
    .collect();
    let rows: BTreeSet<String> = if store.has_table("sqlite_stat1")? {
        store
            .query(
                "SELECT tbl FROM sqlite_stat1 WHERE tbl LIKE 'tv:%' AND idx IS NULL",
                &[],
            )?
            .iter()
            .filter_map(|r| row_str(r, "tbl").map(str::to_string))
            .collect()
    } else {
        BTreeSet::new()
    };
    let epoch_ok = rows.contains(TV_PREFIX);
    let missing: Vec<&String> = tables
        .iter()
        .filter(|t| {
            !epoch_ok
                || !rows.contains(&format!("{TV_PREFIX}{t}"))
                || ["ins", "upd", "del"]
                    .iter()
                    .any(|k| !have.contains(&format!("tv2_{t}_{k}")))
        })
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    let mut sql = String::from("BEGIN;\n");
    if !store.has_table("sqlite_stat1")? {
        // sqlite_stat1 exists once ANALYZE ran on some table: an empty scratch table, analyzed and dropped, leaves no statistics behind
        sql.push_str("CREATE TABLE tv_scratch (x); ANALYZE tv_scratch; DROP TABLE tv_scratch;\n");
    }
    if !epoch_ok {
        // a new epoch: every counter restarts, and no key read under the old ones can match again
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let _ = writeln!(
            sql,
            "DELETE FROM sqlite_stat1 WHERE tbl LIKE 'tv:%' AND idx IS NULL; \
             INSERT INTO sqlite_stat1(tbl, idx, stat) VALUES ('{TV_PREFIX}', NULL, '{nonce}-{}');",
            std::process::id()
        );
    }
    for t in missing {
        let row = format!("{TV_PREFIX}{t}");
        if epoch_ok {
            let _ = writeln!(
                sql,
                "DELETE FROM sqlite_stat1 WHERE tbl = '{row}' AND idx IS NULL;"
            );
        }
        let _ = writeln!(
            sql,
            "INSERT INTO sqlite_stat1(tbl, idx, stat) VALUES ('{row}', NULL, '0');"
        );
        for (k, ev) in [("ins", "INSERT"), ("upd", "UPDATE"), ("del", "DELETE")] {
            let _ = writeln!(
                sql,
                "DROP TRIGGER IF EXISTS tv2_{t}_{k}; CREATE TRIGGER tv2_{t}_{k} AFTER {ev} ON \"{t}\" BEGIN \
                 UPDATE sqlite_stat1 SET stat = CAST(stat AS INTEGER) + 1 WHERE tbl = '{row}' AND idx IS NULL; END;"
            );
        }
    }
    sql.push_str("COMMIT;");
    store.execute_batch(&sql)
}

/// The change key of what the read side reads: the per-table counters when they are installed and cover every table, else the
/// store's change token (`PRAGMA data_version`).
#[must_use]
pub fn read_token(store: &dyn Store) -> Option<String> {
    // ST-1: after a write inside an open unit of work the counters may be taken back by a rollback and reached again by another
    // commit; the change token never repeats (a rolled-back change still counts), so nothing read now is ever matched later
    if store.unit_written() {
        return store.change_token();
    }
    counters_token(store).or_else(|| store.change_token())
}

/// [`read_token`] when it comes from the per-table counters (the same in every process that opens the database), `None` when
/// they are not installed (the change token of [`Store::change_token`] belongs to one connection).
#[must_use]
pub fn counters_token(store: &dyn Store) -> Option<String> {
    table_versions(store).map(|v| {
        format!(
            "tv:{}",
            v.iter()
                .map(|(n, x)| format!("{n}={x}"))
                .collect::<Vec<_>>()
                .join(",")
        )
    })
}

/// `{table: count}` of the counted tables (and `""`: the epoch), or `None` when the counters are missing or do not cover every table.
#[must_use]
pub fn table_versions(store: &dyn Store) -> Option<BTreeMap<String, String>> {
    let rows = store
        .query(
            "SELECT tbl, stat FROM sqlite_stat1 WHERE tbl LIKE 'tv:%' AND idx IS NULL",
            &[],
        )
        .ok()?;
    let v: BTreeMap<String, String> = rows
        .iter()
        .filter_map(|r| {
            let t = row_str(r, "tbl")?.strip_prefix(TV_PREFIX)?.to_string();
            let x = match r.get("stat")? {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => return None,
            };
            Some((t, x))
        })
        .collect_btree();
    if !v.contains_key("") {
        return None;
    }
    let triggers: BTreeSet<String> = names_of(
        store,
        "SELECT name FROM sqlite_master WHERE type='trigger' AND substr(name, 1, 4) = 'tv2_'",
    )
    .ok()?
    .into_iter()
    .collect();
    for t in counted_tables(store).ok()? {
        if !v.contains_key(&t)
            || ["ins", "upd", "del"]
                .iter()
                .any(|k| !triggers.contains(&format!("tv2_{t}_{k}")))
        {
            return None;
        }
    }
    Some(v)
}

fn retriever_key(store: &dyn Store, corpus_dir: Option<&Path>) -> Option<String> {
    let token = read_token(store)?;
    let mut key = format!("{}\u{0}{token}", store.path());
    if let Some(dir) = corpus_dir {
        use std::os::unix::fs::MetadataExt;
        let _ = write!(key, "\u{0}{}", dir.display());
        match std::fs::metadata(dir.join("manifest.json")) {
            Ok(md) => {
                let _ = write!(key, "\u{0}{}:{}:{}", md.mtime(), md.mtime_nsec(), md.len());
            }
            Err(_) => key.push_str("\u{0}-"),
        }
    }
    Some(key)
}

const RETRIEVER_CACHE_SIZE: usize = 4;

thread_local! {
    /// Replaced retriever data waiting to be freed (`collect_garbage`): freeing a state costs 30-70 ms, which a read should not pay.
    static GRAVE: ExitLeak<RefCell<Vec<std::rc::Rc<RetrieverData>>>> = const { ExitLeak(RefCell::new(Vec::new())) };
    /// The commitment rows of the newest state, by store path and `commitments` version (shared by the states that did not change it).
    static COMMITMENT_ROWS: ExitLeak<RefCell<Option<KeyedRows>>> = const { ExitLeak(RefCell::new(None)) };
    static GRAVE_ROWS: ExitLeak<RefCell<Vec<std::rc::Rc<crate::ctable::Commitments>>>> = const { ExitLeak(RefCell::new(Vec::new())) };
}

/// The commitment table with the key it was read at.
type KeyedRows = (String, std::rc::Rc<crate::ctable::Commitments>);

/// At most this many replaced states wait in the grave; a further one is freed at once.
const GRAVE_MAX: usize = 4;

fn bury(gone: Vec<std::rc::Rc<RetrieverData>>) {
    let mut free_now = Vec::new();
    GRAVE.with(|g| {
        let mut g = g.borrow_mut();
        g.extend(gone);
        while g.len() > GRAVE_MAX {
            free_now.push(g.remove(0));
        }
    });
    drop(free_now);
}

/// Free the read state this thread replaced (call it when idle: after a response is written, before waiting for the next request).
pub fn collect_garbage() {
    let gone: Vec<std::rc::Rc<RetrieverData>> = GRAVE.with(|g| std::mem::take(&mut *g.borrow_mut()));
    drop(gone);
    let rows: Vec<std::rc::Rc<crate::ctable::Commitments>> =
        GRAVE_ROWS.with(|g| std::mem::take(&mut *g.borrow_mut()));
    drop(rows);
}

thread_local! {
    /// The retriever data of the last database states this thread read (newest last).
    static RETRIEVER_CACHE: ExitLeak<RefCell<RetrieverCache>> = const { ExitLeak(RefCell::new(Vec::new())) };
}

type RetrieverCache = Vec<(String, std::rc::Rc<RetrieverData>)>;

/// A thread-local value the MAIN thread does not free at its exit (the process is ending: freeing a large read cache only costs a
/// command-line call 10-20 ms); any other thread frees it as usual.
#[derive(Debug)]
pub struct ExitLeak<T: Default>(pub T);

impl<T: Default> std::ops::Deref for ExitLeak<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Default> Drop for ExitLeak<T> {
    fn drop(&mut self) {
        if std::thread::current().name() == Some("main") {
            std::mem::forget(std::mem::take(&mut self.0));
        }
    }
}

impl std::fmt::Debug for Retriever<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Retriever")
            .field("entities", &self.names.len())
            .finish_non_exhaustive()
    }
}

fn offer_form(table: &mut FormTable, key: &str, eid: &str, kind: FormKind) {
    if key.is_empty() {
        return;
    }
    let cur = table.entry(key.to_string()).or_default();
    match cur.iter_mut().find(|(e, _)| e == eid) {
        Some(slot) => {
            if kind < slot.1 {
                slot.1 = kind;
            }
        }
        None => cur.push((eid.to_string(), kind)),
    }
}

impl<'a> Retriever<'a> {
    /// `corpus_dir`: the workspace's corpus directory (manifest and documents); `prov`: see [`Provenance`].
    ///
    /// The content-derived part ([`RetrieverData`]) is reused while the store's [`Store::change_token`] and the manifest are
    /// unchanged, so a long-lived process (the HTTP owner thread, `tks mcp`) does not rebuild it for every read.
    pub fn new(store: &'a dyn Store, corpus_dir: Option<&Path>, prov: &'a Provenance) -> Result<Self> {
        let key = retriever_key(store, corpus_dir);
        let hit = key.as_ref().and_then(|k| {
            RETRIEVER_CACHE.with(|c| {
                c.borrow()
                    .iter()
                    .find(|(x, _)| x == k)
                    .map(|(_, d)| std::rc::Rc::clone(d))
            })
        });
        let data = if let Some(d) = hit {
            d
        } else {
            let mut d = RetrieverData::load(store, corpus_dir)?;
            // D13: a state read across a commit mixes two database versions: it is used for this read only, never kept
            if key.is_some() && retriever_key(store, corpus_dir) == key {
                d.loaded_at.clone_from(&key);
            }
            let d = std::rc::Rc::new(d);
            if let Some(k) = key.filter(|_| d.loaded_at.is_some()) {
                RETRIEVER_CACHE.with(|c| {
                    let mut c = c.borrow_mut();
                    // the states it replaces are freed later, off the request (`collect_garbage`)
                    let prefix = format!("{}\u{0}", store.path());
                    let mut gone: Vec<std::rc::Rc<RetrieverData>> = Vec::new();
                    let mut i = 0;
                    while i < c.len() {
                        if c[i].0.starts_with(&prefix) {
                            gone.push(c.remove(i).1);
                        } else {
                            i += 1;
                        }
                    }
                    if c.len() >= RETRIEVER_CACHE_SIZE {
                        gone.push(c.remove(0).1);
                    }
                    c.push((k, std::rc::Rc::clone(&d)));
                    bury(gone);
                });
            }
            d
        };
        Ok(Self {
            store,
            prov,
            catalog: DocCatalog::with_data(store, std::rc::Rc::clone(&data.catalog)),
            include_history: std::cell::Cell::new(false),
            data,
            search_idx: std::cell::OnceCell::new(),
            err: RefCell::new(None),
        })
    }
}

impl Drop for Retriever<'_> {
    /// The forms this read computed go to disk for the next process (`readcache._save_forms`); nothing when none was new.
    fn drop(&mut self) {
        save_forms(self.catalog.memo.as_deref());
        save_heads(self.catalog.memo.as_deref());
        self.data.save_suggestions();
        if let Some(a) = self.data.addressees.get() {
            a.persist();
        }
        // the last holder of a replaced search index frees it on another thread
        if let Some(i) = self.search_idx.take()
            && std::sync::Arc::strong_count(&i) == 1
        {
            let _ = std::thread::Builder::new()
                .name("tks-free-index".into())
                .spawn(move || drop(i));
        }
    }
}

impl RetrieverData {
    fn load_suggestions(&self) {
        let Some((path, key)) = &self.sugg_file else {
            return;
        };
        let Some(buf) = std::fs::read(path).ok() else {
            return;
        };
        let read = || -> Option<Vec<(String, Value)>> {
            let mut r = tks_search::bin::Reader::open(&buf, key)?;
            let n = r.usize()?;
            let mut v = Vec::with_capacity(n.min(1 << 20));
            for _ in 0..n {
                v.push((r.str()?, r.value()?));
            }
            r.done().then_some(v)
        };
        let mut c = self.sugg_cache.borrow_mut();
        for (k, v) in read().unwrap_or_default() {
            c.entry(k).or_insert(if v.is_null() { None } else { Some(v) });
        }
    }

    fn save_suggestions(&self) {
        let Some((path, key)) = &self.sugg_file else {
            return;
        };
        if self.sugg_added.get() == 0 {
            return;
        }
        self.sugg_added.set(0);
        let c = self.sugg_cache.borrow();
        let mut keys: Vec<&String> = c.keys().collect();
        keys.sort_dyn();
        let mut w = tks_search::bin::Writer::new();
        w.usize(keys.len());
        for k in keys {
            w.str(k);
            w.value(c[k].as_ref().unwrap_or(&Value::Null));
        }
        tks_search::bin::write_file(path, &w.finish(key));
    }

    fn load(store: &dyn Store, corpus_dir: Option<&Path>) -> Result<Self> {
        let reg = crate::registry::matcher_registry(store)?;
        let idx = Index::new(&reg);
        let names: BTreeMap<String, String> = reg
            .entities
            .iter()
            .map(|e| (e.entity_id.clone(), e.name.clone()))
            .collect_btree();
        let mut aliases: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for r in store.aliases_all()? {
            aliases
                .entry(opt(&r, "entity_id").unwrap_or_default())
                .or_default()
                .push(opt(&r, "alias").unwrap_or_default());
        }
        let (mut registry_forms, mut by_key, mut by_compact) =
            (BTreeMap::new(), FormTable::new(), FormTable::new());
        let memo = memo_dir(store);
        for e in &reg.entities {
            let mut forms = vec![
                (e.entity_id.clone(), FormKind::Id),
                (e.name.clone(), FormKind::Name),
            ];
            forms.extend(
                aliases
                    .get(&e.entity_id)
                    .into_iter()
                    .flatten()
                    .map(|a| (a.clone(), FormKind::Alias)),
            );
            for (raw, kind) in &forms {
                let f = make_form(memo.as_deref(), raw);
                offer_form(&mut by_key, &f.key, &e.entity_id, *kind);
                offer_form(&mut by_compact, &f.compact, &e.entity_id, *kind);
            }
            registry_forms.insert(e.entity_id.clone(), forms.into_iter().map(|(r, _)| r).collect());
        }
        let dismissed = store.dismissed_claims()?;
        let definitions = store.entity_definitions()?;
        let catalog = std::rc::Rc::new(CatalogData::load(store, corpus_dir)?);
        let rev = RevisionView::load(store);
        Ok(Self {
            idx,
            dismissed,
            names,
            definitions,
            catalog,
            rev,
            registry_forms,
            by_key,
            by_compact,
            score_cache: RefCell::new(HashMap::new()),
            sugg_cache: RefCell::new(HashMap::new()),
            sugg_file: cache_file(store, "suggestions").map(|path| {
                let mut h = Sha256::new();
                h.update(tks_search::bin::code_key().as_bytes());
                for e in &reg.entities {
                    h.update(
                        serde_json::to_string(&json!([e.entity_id, e.type_id, e.name, e.aliases]))
                            .unwrap_or_default()
                            .as_bytes(),
                    );
                    h.update(b"\n");
                }
                (path, format!("suggestions|{:x}", h.finalize()))
            }),
            sugg_primed: std::cell::Cell::new(false),
            sugg_added: std::cell::Cell::new(0),
            versions: table_versions(store),
            loaded_at: None,
            memo: RefCell::new(HashMap::new()),
            addressees: std::cell::OnceCell::new(),
            corrections: std::cell::OnceCell::new(),
        })
    }
}

impl Retriever<'_> {
    /// Is this row hidden by default: it belongs to a revised document and the current text no longer holds its quote?
    #[must_use]
    pub fn hidden(&self, kind: &str, source_doc: Option<&str>, row_id: &str) -> bool {
        self.rev.active && !self.include_history.get() && self.rev.withdrawn(kind, source_doc, row_id)
    }

    /// `Retriever.hidden(kind, row, row_id)`: [`Retriever::hidden`], or a commitment a correction hid (a duplicate, a stale or a noise
    /// row: `tks.commitment_fix`). `include_history` shows both.
    #[must_use]
    pub fn hidden_row(&self, kind: &str, row: &Row, row_id: &str) -> bool {
        if self.include_history.get() {
            return false;
        }
        if kind == "commitment"
            && row_str(row, "flags").is_some_and(|f| !f.is_empty())
            && self.corrections().hidden_reason(row).is_some()
        {
            return true;
        }
        self.hidden(kind, row_str(row, "source_doc"), row_id)
    }

    /// [`Retriever::hidden_row`] of row `i` of the commitment table (its map is built only for a row with flags).
    #[must_use]
    pub fn hidden_commitment(&self, ct: &crate::ctable::Commitments, i: usize) -> bool {
        if self.include_history.get() {
            return false;
        }
        if ct.t(i, Col::Flags).is_some() && self.corrections().hidden_reason(ct.row(i)).is_some() {
            return true;
        }
        self.hidden("commitment", ct.s(i, Col::SourceDoc), ct.rec_id(i))
    }

    /// `{entity_id: kind}` of the entities one of whose forms equals `text` normalised, in the reference's order.
    pub(crate) fn exact(&self, text: &str) -> Vec<(String, FormKind)> {
        let f = make_form(self.catalog.memo.as_deref(), text);
        let mut out: Vec<(String, FormKind)> = Vec::new();
        for (table, k) in [(&self.by_key, &f.key), (&self.by_compact, &f.compact)] {
            for (eid, kind) in table.get(k).into_iter().flatten() {
                match out.iter_mut().find(|(e, _)| e == eid) {
                    Some(slot) => {
                        if *kind < slot.1 {
                            slot.1 = *kind;
                        }
                    }
                    None => out.push((eid.clone(), *kind)),
                }
            }
        }
        out
    }

    /// The entities `text` refers to, in the reference's order.
    #[must_use]
    pub fn resolve(&self, text: &str, fuzzy: bool, weak: bool) -> Vec<Target> {
        let exact = self.exact(text);
        if !exact.is_empty() {
            return exact
                .into_iter()
                .map(|(eid, kind)| Target {
                    entity_id: eid,
                    how: kind.as_str().to_string(),
                    score: 1.0,
                    reasons: vec!["exact after normalisation".to_string()],
                })
                .collect();
        }
        if !fuzzy || make_form(self.catalog.memo.as_deref(), text).toks.is_empty() {
            return Vec::new();
        }
        let mut out: Vec<Target> = Vec::new();
        for c in tks_matcher::propose_in(text, &self.idx, None, 8) {
            let first = c.reasons.iter().any(|r| r.starts_with("first name of"));
            let how = if first {
                "first_name"
            } else if c.band == "likely_variant" {
                "likely_variant"
            } else if c.band == "possible_variant" && weak {
                "possible_variant"
            } else {
                continue;
            };
            out.push(Target {
                entity_id: c.entity_id,
                how: how.to_string(),
                score: c.score,
                reasons: c.reasons,
            });
        }
        out
    }

    /// `(kind, score, reasons)` of a surface against ONE entity: `alias` | `likely_variant` | `possible_variant` (weak only).
    fn surface_vs_entity(
        &self,
        surface: &str,
        eid: &str,
        type_guess: Option<&str>,
        weak: bool,
    ) -> SurfaceScore {
        let key = (
            surface.to_string(),
            format!("{eid}\u{0}{}", type_guess.unwrap_or("\u{1}")),
            weak,
        );
        if let Some(c) = self.score_cache.borrow().get(&key) {
            return c.clone();
        }
        let res = if self.exact(surface).iter().any(|(e, _)| e == eid) {
            Some((
                "alias",
                1.0,
                vec![format!("surface equals a registry form of {eid}")],
            ))
        } else {
            match score_entity(
                &make_form(self.catalog.memo.as_deref(), surface),
                eid,
                &self.idx,
                type_guess,
            ) {
                Some(c) if c.band == "likely_variant" => Some(("likely_variant", c.score, c.reasons)),
                Some(c) if c.band == "possible_variant" && weak => {
                    Some(("possible_variant", c.score, c.reasons))
                }
                _ => None,
            }
        };
        self.score_cache.borrow_mut().insert(key, res.clone());
        res
    }

    /// The best link between one endpoint and the query.
    #[must_use]
    pub fn match_endpoint(
        &self,
        entity_id: Option<&str>,
        surface: Option<&str>,
        type_guess: Option<&str>,
        targets: &[Target],
        text: &str,
        weak: bool,
    ) -> Option<Link> {
        let mut best: Option<Link> = None;
        let mut offer = |kind: &'static str,
                         score: f64,
                         reasons: Vec<String>,
                         eid: Option<&str>,
                         surf: Option<&str>,
                         qres: Option<&Target>| {
            let cand = Link {
                kind,
                score: q3f(score).unwrap_or(score),
                reasons,
                entity: eid.map(str::to_string),
                surface: surf.map(str::to_string),
                qres: qres.map(|t| (t.how.clone(), t.score)),
            };
            let better = best.as_ref().is_none_or(|b| {
                let (a, bo) = (match_order(kind), match_order(b.kind));
                a < bo || (a == bo && -score < -b.score)
            });
            if better {
                best = Some(cand);
            }
        };
        if let Some(eid) = entity_id.filter(|e| !e.is_empty()) {
            if let Some(t) = targets.iter().find(|t| t.entity_id == eid) {
                let mut reasons = vec!["endpoint resolves to the queried entity".to_string()];
                if !matches!(t.how.as_str(), "id" | "name" | "alias") {
                    reasons.extend(t.reasons.iter().cloned());
                }
                offer("entity", t.score, reasons, Some(eid), None, Some(t));
            }
            return best;
        }
        let surface = surface.filter(|s| !s.is_empty())?;
        for t in targets {
            if let Some((kind, score, reasons)) =
                self.surface_vs_entity(surface, &t.entity_id, type_guess, weak)
            {
                offer(
                    kind,
                    score.min(t.score),
                    reasons,
                    Some(&t.entity_id),
                    Some(surface),
                    Some(t),
                );
            }
        }
        let (qf, sf) = (
            make_form(self.catalog.memo.as_deref(), text),
            make_form(self.catalog.memo.as_deref(), surface),
        );
        if !qf.toks.is_empty() && !sf.toks.is_empty() && (qf.key == sf.key || qf.compact == sf.compact) {
            offer(
                "surface",
                1.0,
                vec!["surface equals the query text".to_string()],
                None,
                Some(surface),
                None,
            );
        } else if tks_owner_rule::surface::same_surface(text, surface) {
            offer(
                "surface",
                0.97,
                vec!["surface matches the query text after name normalisation".to_string()],
                None,
                Some(surface),
                None,
            );
        }
        best
    }

    /// The matcher's best suggestion for an unresolved surface (`None` below the floor): `{entity_id, score, band, reasons}`.
    pub(crate) fn suggestion(&self, surface: &str) -> Option<Value> {
        if let Some(c) = self.sugg_cache.borrow().get(surface) {
            return c.clone();
        }
        if !self.sugg_primed.get() {
            self.sugg_primed.set(true);
            self.load_suggestions();
            if let Some(c) = self.sugg_cache.borrow().get(surface) {
                return c.clone();
            }
        }
        self.sugg_added.set(self.sugg_added.get() + 1);
        let top = tks_matcher::propose_in(surface, &self.idx, None, 1);
        let sg = top.into_iter().next().filter(|p| p.band != "new_concept").map(
            |p| json!({"entity_id": p.entity_id, "score": p.score, "band": p.band, "reasons": p.reasons}),
        );
        self.sugg_cache
            .borrow_mut()
            .insert(surface.to_string(), sg.clone());
        sg
    }

    /// The first storage error a matcher closure met (they cannot return one), if any.
    /// The search index of this snapshot (built on first use; `tks.search.get_index`).
    ///
    /// Reused across calls while the revision stamp of the store is unchanged, as `get_index` does in the reference (there the index hangs
    /// on the store object; here on the store path in a process-wide cache), so a server does not rebuild it for every query.
    pub fn search_index(&self) -> Result<&SearchIndex> {
        if let Some(i) = self.search_idx.get() {
            return Ok(i);
        }
        let key = self.store.path().to_string();
        // the cheap check first: an unchanged change token (and manifest) is an unchanged stamp, so the stamp (ST-1: kept per table
        // with its change counter) is computed only after a write
        let fast = retriever_key(
            self.store,
            self.catalog.manifest.as_deref().and_then(Path::parent),
        );
        let cached = INDEX_CACHE.lock().ok().and_then(|m| m.get(&key).cloned());
        if let (Some(f), Some((Some(cf), _, i))) = (&fast, &cached)
            && f == cf
        {
            return Ok(self.search_idx.get_or_init(|| std::sync::Arc::clone(i)));
        }
        let side = index_file(self.store).map(|p| p.with_extension("key"));
        let seen = side
            .as_deref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| t.split_once('\n').map(|(a, b)| (a.to_string(), b.to_string())));
        // another process is writing and will refresh the caches when it is done (`readcache.refresh_in_progress`): answer from the
        // index as it was before that write (as a WAL reader sees the database before an uncommitted transaction) instead of
        // building one now
        if refresh_in_progress(self.store) {
            if let Some((_, _, i)) = &cached {
                return Ok(self.search_idx.get_or_init(|| std::sync::Arc::clone(i)));
            }
            if let Some(i) = seen
                .as_ref()
                .and_then(|(_, b)| index_file(self.store).and_then(|p| load_index(&p, Some(b))))
            {
                let i = std::sync::Arc::new(i);
                if let Ok(mut m) = INDEX_CACHE.lock() {
                    m.insert(key, (None, i.stamp.clone(), std::sync::Arc::clone(&i)));
                }
                return Ok(self.search_idx.get_or_init(|| i));
            }
        }
        // a new process: the stamp of the content the files on disk were last seen with, while they have not changed since
        let files = file_key(self.store, self.catalog.manifest.as_deref());
        let now = match (&files, seen) {
            (Some(f), Some((a, b))) if *f == a && cached.is_none() => b,
            _ => stamp(self.store, &self.catalog)?,
        };
        if let (Some(f), Some(p)) = (&files, &side)
            && seen_differs(p, f, &now)
        {
            tks_search::bin::write_file(p, format!("{f}\n{now}").as_bytes());
        }
        let idx = match cached {
            Some((_, s, i)) if s == now => i,
            other => {
                let disk = index_file(self.store);
                if let Some(i) = disk.as_deref().and_then(|p| load_index(p, Some(&now))) {
                    std::sync::Arc::new(i)
                } else {
                    // SX-1: rows of the index this process had, else of the one on disk, are reused where nothing they read changed
                    let prev = other.map(|(_, _, i)| i).or_else(|| {
                        disk.as_deref()
                            .and_then(|p| load_index(p, None))
                            .map(std::sync::Arc::new)
                    });
                    build_step("index:stamped");
                    let i = build_index_stamped(self, prev.as_deref(), Some(now.clone()))?;
                    build_step("index:built");
                    // D13: the stamp and the rows are separate reads (no unit of work spans them), and the content part of a stamp
                    // is the same again after a write and its undo: an index is kept under its stamp only when no write committed
                    // from before this retriever's state was read to after the build (the read key, with its change counters, held)
                    if !self.built_in_one_state(fast.as_deref(), &now)? {
                        return Ok(self.search_idx.get_or_init(|| std::sync::Arc::new(i)));
                    }
                    if let Some(p) = &disk {
                        save_index(p, &i);
                    }
                    std::sync::Arc::new(i)
                }
            }
        };
        if let Ok(mut m) = INDEX_CACHE.lock() {
            // the index it replaces is freed off this thread (a large structure: freeing it would add to this read)
            if let Some(old) = m.insert(key, (fast, now, std::sync::Arc::clone(&idx))) {
                let _ = std::thread::Builder::new()
                    .name("tks-free-index".into())
                    .spawn(move || drop(old));
            }
        }
        Ok(self.search_idx.get_or_init(|| idx))
    }

    /// D13: whether an index built now with stamp `now` read one database state: this retriever's state was read under one read key
    /// ([`retriever_key`]: the change counters, or the change token, and the manifest), the key when the index was asked for
    /// (`fast`) is that one, and it still is after the build. The counters only grow, so a write and its undo move them although
    /// the content is the same again. Without a read key the stamp is computed again and compared.
    fn built_in_one_state(&self, fast: Option<&str>, now: &str) -> Result<bool> {
        let Some(f) = fast else {
            return Ok(stamp(self.store, &self.catalog)? == now);
        };
        let after = retriever_key(
            self.store,
            self.catalog.manifest.as_deref().and_then(Path::parent),
        );
        Ok(self.data.loaded_at.as_deref() == Some(f) && after.as_deref() == Some(f))
    }

    /// The registry forms of every entity in id order: `(entity_id, forms)` with the id first, the name second, then the aliases.
    pub(crate) fn forms_by_entity(&self) -> impl Iterator<Item = (&String, &Vec<String>)> {
        self.registry_forms.iter()
    }

    /// `Retriever.addressees` (tks.addressee), built on first use and kept with the content.
    pub fn addressees(&self) -> &dyn AddresseeLookup {
        self.data
            .addressees
            .get_or_init(|| {
                COMMITMENT_HOOKS.get().map_or_else(
                    || Box::new(NoAddressees) as Box<dyn AddresseeLookup>,
                    |h| (h.0)(self),
                )
            })
            .as_ref()
    }

    /// `Retriever.corrections` (`tks.commitment_fix.corrections_map`), built on first use and kept with the content.
    pub fn corrections(&self) -> &dyn Corrections {
        self.data
            .corrections
            .get_or_init(|| {
                COMMITMENT_HOOKS.get().map_or_else(
                    || Box::new(NoCorrections::default()) as Box<dyn Corrections>,
                    |h| (h.1)(self),
                )
            })
            .as_ref()
    }

    /// The registry forms of one entity with their kind (`id`, `name`, `alias`): `rt.registry_forms[eid]` of the reference.
    #[must_use]
    pub fn registry_forms_of(&self, entity_id: &str) -> Vec<(&str, &'static str)> {
        self.registry_forms.get(entity_id).map_or_else(Vec::new, |v| {
            v.iter()
                .enumerate()
                .map(|(i, f)| (f.as_str(), ["id", "name"].get(i).copied().unwrap_or("alias")))
                .collect()
        })
    }

    /// Every entity's registry forms (id, name, aliases), in entity id order.
    #[must_use]
    pub fn registry_forms(&self) -> &BTreeMap<String, Vec<String>> {
        &self.registry_forms
    }

    /// Every commitment row (`SELECT * FROM commitments ORDER BY rec_id`) as the typed read model ([`crate::ctable`]), read once per
    /// state of the commitments table (empty without the table).
    ///
    /// # Errors
    /// A store error.
    pub fn commitments(&self) -> Result<std::rc::Rc<crate::ctable::Commitments>> {
        if let Some(v) = self.memo.borrow().get("_commitments")
            && let Ok(t) = std::rc::Rc::clone(v).downcast::<crate::ctable::Commitments>()
        {
            return Ok(t);
        }
        // the table of an earlier state while the commitments table is unchanged (its counter: `ensure_table_versions`)
        let version = self
            .versions
            .as_ref()
            .and_then(|v| Some((v.get("")?, v.get("commitments")?)))
            .map(|(e, v)| format!("{e}\u{0}{v}"));
        let key = version.as_ref().map(|v| format!("{}\u{0}{v}", self.store.path()));
        if let Some(k) = &key
            && let Some(rows) = COMMITMENT_ROWS.with(|c| {
                c.borrow()
                    .as_ref()
                    .filter(|(x, _)| x == k)
                    .map(|(_, r)| std::rc::Rc::clone(r))
            })
        {
            self.memo.borrow_mut().insert(
                "_commitments".into(),
                std::rc::Rc::clone(&rows) as std::rc::Rc<dyn std::any::Any>,
            );
            return Ok(rows);
        }
        let table = crate::ctable::load(self.store, version.as_deref())?;
        let rows = self.memo("_commitments", || table);
        if let Some(k) = key {
            let old = COMMITMENT_ROWS.with(|c| c.borrow_mut().replace((k, std::rc::Rc::clone(&rows))));
            if let Some((_, o)) = old {
                GRAVE_ROWS.with(|g| g.borrow_mut().push(o));
            }
        }
        Ok(rows)
    }

    /// A value computed once per database state (`rt._score_cache.setdefault(key, f())` of the reference). A key holds one type: a
    /// mismatch recomputes without storing.
    pub fn memo<T: 'static>(&self, key: &str, f: impl FnOnce() -> T) -> std::rc::Rc<T> {
        if let Some(v) = self.memo.borrow().get(key)
            && let Ok(t) = std::rc::Rc::clone(v).downcast::<T>()
        {
            return t;
        }
        let v = std::rc::Rc::new(f());
        self.memo.borrow_mut().insert(
            key.to_string(),
            std::rc::Rc::clone(&v) as std::rc::Rc<dyn std::any::Any>,
        );
        v
    }

    pub(crate) fn check(&self) -> Result<()> {
        self.err.borrow_mut().take().map_or(Ok(()), Err)
    }

    pub(crate) fn name_of(&self, eid: Option<&str>) -> Value {
        eid.filter(|e| !e.is_empty())
            .and_then(|e| self.names.get(e))
            .map_or(Value::Null, |n| json!(n))
    }
}

impl Registry for Retriever<'_> {
    fn exact_entities(&self, text: &str) -> BTreeSet<String> {
        self.exact(text).into_iter().map(|(e, _)| e).collect()
    }

    fn forms(&self, entity_id: &str) -> Vec<String> {
        self.registry_forms.get(entity_id).cloned().unwrap_or_default()
    }
}

fn owner_matcher<'r>(
    rt: &'r Retriever<'_>,
    who: &str,
    weak: bool,
) -> impl Fn(Option<&str>, Option<&str>) -> bool + 'r {
    let targets = rt.resolve(who, true, weak);
    let who = who.to_string();
    move |eid, surf| rt.match_endpoint(eid, surf, None, &targets, &who, weak).is_some()
}

/// `stated_by`: the same matching as `owner` on the surface a block header wrote; a row without `stated_by` never matches.
fn stated_by_matcher<'r>(rt: &'r Retriever<'_>, who: &str, weak: bool) -> impl Fn(Option<&str>) -> bool + 'r {
    let targets = rt.resolve(who, true, weak);
    let who = who.to_string();
    move |surf: Option<&str>| {
        let Some(surf) = surf.filter(|s| !s.is_empty()) else {
            return false;
        };
        let eid = match rt.store.resolve_entity(surf) {
            Ok(e) => e,
            Err(e) => {
                rt.err.borrow_mut().get_or_insert(e);
                return false;
            }
        };
        rt.match_endpoint(eid.as_deref(), Some(surf), None, &targets, &who, weak)
            .is_some()
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// rows of the reference's result shapes
// ---------------------------------------------------------------------------------------------------------------------

/// `SELECT * FROM commitments [WHERE ...] ORDER BY rec_id`, read as a table scan and put in `rec_id` order here: the ORDER BY walks the
/// primary-key index and looks every row up, about twice as slow at 20k rows. BINARY collation is byte order, as `str` compares, and a
/// NULL key sorts first, as SQLite sorts it; `rec_id` is the primary key, so the order is total.
pub(crate) fn commitments_by_rec_id(store: &dyn Store, where_: &str, params: &[Value]) -> Result<Vec<Row>> {
    let sql = if where_.is_empty() {
        "SELECT * FROM commitments".to_string()
    } else {
        format!("SELECT * FROM commitments WHERE {where_}")
    };
    let rows = store.query(&sql, params)?;
    let mut order: Vec<(Option<&str>, usize)> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| (row_str(r, "rec_id"), i))
        .collect();
    order.sort_unstable();
    let perm: Vec<usize> = order.into_iter().map(|(_, i)| i).collect();
    let mut slots: Vec<Option<Row>> = rows.into_iter().map(Some).collect();
    Ok(perm.into_iter().filter_map(|i| slots[i].take()).collect())
}

/// RAS-4: the catalogue flags of a row's document (`possible_hr`, `sensitive`, ...), sorted; empty for no document or no flag. Every
/// read row that names a document carries them as its `flags`, so a client can tell an HR-flagged row on any surface.
#[must_use]
pub fn doc_flags(rt: &Retriever<'_>, source_doc: Option<&str>) -> Vec<String> {
    let Some(d) = source_doc.filter(|d| !d.is_empty()) else {
        return Vec::new();
    };
    let key = doccat::doc_key(Some(d));
    rt.catalog.item(&key, false)["flags"]
        .as_array()
        .map(|a| a.iter().filter_map(|f| f.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// RAS-4: every object of a read answer that names a document (`doc_id`, else `source_doc`) gets that document's flags merged into its
/// `flags` list (kept sorted); objects of unflagged documents are left as they are. For answers assembled from rows that do not carry
/// the flags themselves (the timeline, the recall evidence).
pub fn mark_doc_flags(rt: &Retriever<'_>, v: &mut Value) {
    fn walk(rt: &Retriever<'_>, v: &mut Value, up: Option<&str>, memo: &mut HashMap<String, Vec<String>>) {
        match v {
            Value::Array(a) => a.iter_mut().for_each(|x| walk(rt, x, up, memo)),
            Value::Object(m) => {
                let own = m
                    .get("doc_id")
                    .or_else(|| m.get("source_doc"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                // a row of a document (a record, a value) inherits the document of the entry it is listed under
                let row = own.is_some() || m.contains_key("rec_id") || m.contains_key("fact_id");
                let doc = own.or_else(|| up.map(str::to_string));
                if let (true, Some(d)) = (row, &doc) {
                    let fl = memo
                        .entry(d.clone())
                        .or_insert_with(|| doc_flags(rt, Some(d)))
                        .clone();
                    if !fl.is_empty() {
                        let mut all: BTreeSet<String> = m
                            .get("flags")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect();
                        all.extend(fl);
                        m.insert("flags".into(), json!(all));
                    }
                }
                for x in m.values_mut() {
                    walk(rt, x, doc.as_deref(), memo);
                }
            }
            _ => {}
        }
    }
    walk(rt, v, None, &mut HashMap::new());
}

/// `commitment_row`: the common result shape of a `commitments` row. The private `_unresolved_surfaces` key is removed by
/// [`attach_suggestions`] (or by the caller).
#[allow(clippy::too_many_lines)] // one function in the reference
pub(crate) fn commitment_row(rt: &Retriever<'_>, r: &Row) -> Map<String, Value> {
    let mut row = Map::new();
    for k in [
        "rec_id",
        "kind",
        "text",
        "status",
        "due",
        "due_raw",
        "due_end",
        "due_confidence",
        "source_doc",
        "observed_at",
        "quote",
    ] {
        row.insert(k.to_string(), val(r, k));
    }
    if let Some(sb) = text(r, "stated_by") {
        row.insert("stated_by".into(), json!(sb));
        row.insert("stated_at".into(), val(r, "stated_at"));
    }
    // an ask addressed to the workspace owner as its reader (tks.addressee): additive, only when set
    let adr = if rt.addressees().active() {
        rt.addressees().of(r)
    } else {
        None
    };
    if let Some(x) = &adr {
        row.insert("addressee".into(), json!(x));
    }
    if rt.addressees().active()
        && let Some(c) = rt.addressees().closure(r)
    {
        row.insert("closure".into(), c); // RAS-1: additive, only when the thread went on after the ask
    }
    let fl = doc_flags(rt, row_str(r, "source_doc"));
    if !fl.is_empty() {
        row.insert("flags".into(), json!(fl)); // RAS-4: the document's flags (possible_hr, ...), only when it has some
    }
    row.insert(
        "quote_truncated".into(),
        json!(crate::quotes::quote_truncated(row_str(r, "quote"))),
    );
    let basis = json_obj(row_str(r, "due_basis"));
    let due = text(r, "due");
    let mut due_display = due
        .as_ref()
        .map_or(Value::Null, |d| tks_dates::display(&json!(d), &basis));
    if let Value::Object(info) = &basis {
        // a relative period phrase (tks.due_resolve): as written, with its span
        let truthy = |k: &str| info.get(k).is_some_and(tks_core::pyval::truthy);
        if truthy("period")
            && info.get("precision").and_then(Value::as_str) == Some("period")
            && truthy("relative_rule")
            && (due.is_none() || truthy("end"))
        {
            let shown = if truthy("raw") {
                info.get("raw")
            } else {
                info.get("period")
            };
            let span = match (&due, info.get("end").filter(|e| tks_core::pyval::truthy(e))) {
                (Some(d), Some(e)) => format!(", {d} to {}", args::py_str(e)),
                _ => String::new(),
            };
            due_display = json!(format!(
                "{} (period{span})",
                shown.map(args::py_str).unwrap_or_default()
            ));
        }
    }
    row.insert("date_basis".into(), basis);
    row.insert("due_display".into(), due_display);
    let mut unresolved: Vec<&str> = Vec::new();
    let mut surfaces = Map::new();
    for side in ["owner", "subject"] {
        let surf = text(r, &format!("{side}_surface"));
        let eid = text(r, &format!("{side}_entity_id"));
        row.insert(format!("{side}_surface"), val(r, &format!("{side}_surface")));
        row.insert(format!("{side}_entity_id"), val(r, &format!("{side}_entity_id")));
        row.insert(format!("{side}_name"), rt.name_of(eid.as_deref()));
        row.insert(
            format!("{side}_confirmed"),
            if surf.is_none() {
                Value::Null
            } else {
                json!(eid.is_some())
            },
        );
        row.insert(format!("{side}_suggestion"), Value::Null);
        if surf.is_some() && eid.is_none() {
            unresolved.push(side);
            surfaces.insert(side.to_string(), val(r, &format!("{side}_surface")));
        }
    }
    row.insert("unresolved_endpoints".into(), json!(unresolved));
    if let Some(p) = text(r, "project_entity_id") {
        // the project the record is about, from its document (XF-1): additive, only when set
        let name = rt.name_of(Some(&p));
        row.insert("project_entity_id".into(), json!(p));
        row.insert("project_name".into(), name);
        row.insert("project_basis".into(), val(r, "project_basis"));
    }
    row.insert("confirmed".into(), json!(record_confirmed(rt, r, adr.as_deref())));
    let prov = text(r, "rec_id")
        .and_then(|id| rt.prov.records.get(&id))
        .or_else(|| text(r, "owner_entity_id").and_then(|e| rt.prov.entities.get(&e)))
        .or_else(|| text(r, "subject_entity_id").and_then(|e| rt.prov.entities.get(&e)));
    if let Some(p) = prov {
        row.insert("provenance".into(), json!(p));
    }
    row.insert("_unresolved_surfaces".into(), Value::Object(surfaces));
    rt.rev.decorate(
        "commitment",
        &mut row,
        row_str(r, "source_doc"),
        row_str(r, "rec_id").unwrap_or_default(),
    );
    let rid = row_str(r, "rec_id").unwrap_or_default();
    if text(r, "flags").is_some() || rt.corrections().also_in().contains_key(rid) {
        correction_fields(rt, r, &mut row);
    }
    row
}

/// `record_confirmed(rt, r, addressee)`: the record-level `confirmed` of a commitment (CB-6). Unconfirmed when the owner is a surface the
/// glossary does not know; with a known party (the owner, or an addressee) an unresolved subject unconfirms only when it is a likely
/// variant of a known entity; with no known party every surface must resolve.
pub fn record_confirmed(rt: &Retriever<'_>, r: &Row, addressee: Option<&str>) -> bool {
    record_confirmed_by(rt, r, || addressee.map(str::to_string))
}

/// [`record_confirmed`] with the row's addressee (`Retriever.addressees`) looked up only when the answer depends on it (an unresolved
/// subject and no owner entity): the addressee rules read the record's document.
pub fn confirmed_of(rt: &Retriever<'_>, r: &Row) -> bool {
    record_confirmed_by(rt, r, || {
        if rt.addressees().active() {
            rt.addressees().of(r)
        } else {
            None
        }
    })
}

/// [`confirmed_of`] of row `i` of the commitment table.
pub fn confirmed_at(rt: &Retriever<'_>, ct: &crate::ctable::Commitments, i: usize) -> bool {
    confirmed_by(
        rt,
        [
            ct.t(i, Col::OwnerSurface),
            ct.t(i, Col::OwnerEntityId),
            ct.t(i, Col::SubjectSurface),
            ct.t(i, Col::SubjectEntityId),
        ],
        || {
            if rt.addressees().active() {
                rt.addressees().of(ct.row(i))
            } else {
                None
            }
        },
    )
}

fn record_confirmed_by(rt: &Retriever<'_>, r: &Row, addressee: impl FnOnce() -> Option<String>) -> bool {
    let t = |k: &str| row_str(r, k).filter(|s| !s.is_empty());
    confirmed_by(
        rt,
        [
            t("owner_surface"),
            t("owner_entity_id"),
            t("subject_surface"),
            t("subject_entity_id"),
        ],
        addressee,
    )
}

/// The rule of [`record_confirmed`] over the non-empty owner surface, owner entity, subject surface and subject entity.
fn confirmed_by(
    rt: &Retriever<'_>,
    ends: [Option<&str>; 4],
    addressee: impl FnOnce() -> Option<String>,
) -> bool {
    let [osurf, oe, ssurf, se] = ends;
    if osurf.is_some() && oe.is_none() {
        return false;
    }
    let Some(ssurf) = ssurf.filter(|_| se.is_none()) else {
        return true;
    };
    if oe.is_none() && addressee().as_deref().is_none_or(str::is_empty) {
        return false;
    }
    rt.suggestion(ssurf)
        .is_none_or(|sg| sg["band"].as_str() != Some("likely_variant"))
}

/// `root_of(side, rid)` (`tks.commitment_fix`): the canonical record a hidden duplicate stands for, following `canonical` to a record that is
/// not itself a hidden duplicate (`None` on a cycle).
fn correction_root(side: &Map<String, Value>, rid: &str) -> Option<String> {
    let canon = |x: &str| {
        side.get(x)
            .and_then(|c| c.get("canonical"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let hidden_dup =
        |x: &str| side.get(x).and_then(|c| c.get("hide")).and_then(Value::as_str) == Some("duplicate");
    let mut seen: BTreeSet<String> = std::iter::once(rid.to_string()).collect();
    let mut x = canon(rid)?.to_string();
    while hidden_dup(&x) {
        let Some(next) = canon(&x) else { break };
        if !seen.insert(x.clone()) {
            return None;
        }
        x = next.to_string();
    }
    Some(x)
}

/// `_correction_fields`: `hidden` (duplicate | stale | noise) and `duplicate_of` on a hidden row, `corrected_by` (the rules) on a repaired
/// one, `also_in` (the hidden copies: `rec_id`, document, date) on a canonical one (`tks.commitment_fix`).
fn correction_fields(rt: &Retriever<'_>, r: &Row, row: &mut Map<String, Value>) {
    let corr = rt.corrections();
    let rid = row_str(r, "rec_id").unwrap_or_default();
    let c = corr.by_id().get(rid).cloned().unwrap_or(Value::Null);
    if let Some(why) = corr.hidden_reason(r) {
        row.insert("hidden".into(), json!(why));
        if let Some(canon) = c
            .get("canonical")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            let root = correction_root(corr.by_id(), rid).unwrap_or_else(|| canon.to_string());
            row.insert("duplicate_of".into(), json!(root));
        }
    }
    if let Some(rules) = c.get("rules").and_then(Value::as_array).filter(|a| !a.is_empty()) {
        row.insert("corrected_by".into(), Value::Array(rules.clone()));
    }
    if let Some(also) = corr.also_in().get(rid).filter(|a| !a.is_empty()) {
        let marks = vec!["?"; also.len()].join(",");
        let params: Vec<Value> = also.iter().map(|x| json!(x)).collect();
        let got: BTreeMap<String, Row> = rt
            .store
            .query(&format!("SELECT rec_id, source_doc, observed_at FROM commitments WHERE rec_id IN ({marks}) ORDER BY rec_id"), &params)
            .unwrap_or_default()
            .into_iter()
            .map(|x| (row_str(&x, "rec_id").unwrap_or_default().to_string(), x))
            .collect_btree();
        let list: Vec<Value> = also
            .iter()
            .filter_map(|k| {
                got.get(k).map(|g| {
                    json!({"rec_id": k, "doc_id": val(g, "source_doc"),
                           "date": date10(row_str(g, "observed_at")).unwrap_or_default()})
                })
            })
            .collect();
        let mut list = Value::Array(list);
        mark_doc_flags(rt, &mut list); // RAS-4: a copy in a flagged document says so
        row.insert("also_in".into(), list);
    }
}

/// `_attach_suggestions`: the matcher's suggestion for every unresolved surface of the rows; removes `_unresolved_surfaces`.
pub(crate) fn attach_suggestions(rt: &Retriever<'_>, rows: &mut [Map<String, Value>]) {
    for row in rows {
        if let Some(Value::Object(surfaces)) = row.shift_remove("_unresolved_surfaces") {
            for (side, surf) in surfaces {
                let sg = surf.as_str().and_then(|s| rt.suggestion(s));
                row.insert(format!("{side}_suggestion"), sg.unwrap_or(Value::Null));
            }
        }
    }
}

/// The endpoints of a fact row as `fact_row` shows them.
struct Ends {
    subject_entity: Option<String>,
    object_entity: Option<String>,
    subject_surface: Option<String>,
    object_surface: Option<String>,
    status: Value,
    reason: Value,
    flags: Vec<String>,
    unresolved: Vec<&'static str>,
}

/// `fact_row`: the common result shape of a `facts` (`confirmed`) or `staged_facts` row.
#[allow(clippy::too_many_lines)]
pub fn fact_row(rt: &Retriever<'_>, r: &Row, confirmed: bool) -> Result<Map<String, Value>> {
    let quotes = quotes_of(r);
    let subject = opt(r, "subject");
    let ends = if confirmed {
        Ends {
            subject_entity: subject.clone(),
            object_entity: text(r, "object_entity_id"),
            subject_surface: None,
            object_surface: None,
            status: Value::Null,
            reason: Value::Null,
            flags: Vec::new(),
            unresolved: Vec::new(),
        }
    } else {
        let se = text(r, "subject_entity_id");
        let oe = text(r, "object_entity_id");
        let ssurf = text(r, "subject_surface").or_else(|| if se.is_some() { None } else { subject.clone() });
        let osurf = opt(r, "object_surface");
        let mut unresolved = Vec::new();
        if se.is_none() {
            unresolved.push("subject");
        }
        if osurf.as_deref().is_some_and(|s| !s.is_empty()) && oe.is_none() {
            unresolved.push("object");
        }
        let flags: Vec<String> = text(r, "flags")
            .map(|f| {
                f.split(',')
                    .filter(|x| !x.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        Ends {
            subject_entity: se,
            object_entity: oe,
            subject_surface: ssurf,
            object_surface: osurf,
            status: val(r, "status"),
            reason: json!(text(r, "reject_reason").unwrap_or_else(|| "unresolved_endpoint".into())),
            flags,
            unresolved,
        }
    };
    let Ends {
        subject_entity,
        object_entity,
        subject_surface,
        object_surface,
        status,
        reason,
        flags,
        unresolved,
    } = ends;
    let date_basis = json_obj(row_str(r, "date_basis"));
    let mut row = Map::new();
    row.insert("confirmed".into(), json!(confirmed));
    row.insert("fact_id".into(), val(r, "fact_id"));
    row.insert("claim_key".into(), val(r, "claim_key"));
    row.insert("subject".into(), val(r, "subject"));
    row.insert("subject_entity_id".into(), or_null(subject_entity.as_deref()));
    row.insert("subject_name".into(), rt.name_of(subject_entity.as_deref()));
    row.insert("subject_surface".into(), or_null(subject_surface.as_deref()));
    row.insert("predicate".into(), val(r, "predicate"));
    row.insert(
        "qualifiers".into(),
        Value::Array(json_list(row_str(r, "qualifiers_json"))),
    );
    row.insert("object".into(), val(r, "object"));
    row.insert("object_entity_id".into(), or_null(object_entity.as_deref()));
    row.insert("object_name".into(), rt.name_of(object_entity.as_deref()));
    row.insert("object_surface".into(), or_null(object_surface.as_deref()));
    for k in [
        "valid_from",
        "valid_to",
        "observed_at",
        "assertion_mode",
        "source_fidelity",
        "source_doc",
    ] {
        row.insert(k.to_string(), val(r, k));
    }
    row.insert("quote".into(), quotes.first().map_or(Value::Null, |q| json!(q)));
    row.insert(
        "quote_truncated".into(),
        json!(crate::quotes::quote_truncated(quotes.first().map(String::as_str))),
    );
    row.insert("quotes".into(), json!(quotes));
    row.insert("date_basis".into(), date_basis.clone());
    row.insert("date_confidence".into(), val(r, "date_confidence"));
    row.insert("supersedes".into(), val(r, "supersedes"));
    row.insert("staged_status".into(), status);
    row.insert("reason".into(), reason);
    row.insert("flags".into(), json!(flags));
    row.insert("unresolved_endpoints".into(), json!(unresolved));
    if row_str(r, "predicate") == Some("target_date") {
        let info = date_basis.get("object").cloned().unwrap_or(Value::Null);
        row.insert(
            "object_display".into(),
            tks_dates::display(&val(r, "object"), &info),
        );
        if let Some(why) = text(r, "date_other_clause") {
            // folded as evidence: the date belongs to another clause of the quote (`tks.date_clause`)
            let mut fl: BTreeSet<String> = row["flags"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect();
            fl.insert("date_other_clause".into());
            row.insert("flags".into(), json!(fl));
            row.insert("date_other_clause".into(), json!(why));
        }
    }
    let fid = text(r, "fact_id");
    let prov = fid
        .as_ref()
        .and_then(|f| rt.prov.facts.get(f))
        .or_else(|| text(r, "promoted_fact_id").and_then(|f| rt.prov.facts.get(&f)))
        .or_else(|| subject_entity.as_ref().and_then(|e| rt.prov.entities.get(e)))
        .or_else(|| object_entity.as_ref().and_then(|e| rt.prov.entities.get(e)));
    if let Some(p) = prov {
        row.insert("provenance".into(), json!(p));
    }
    if confirmed {
        let soft = rt.store.soft_links_for(row_str(r, "fact_id").unwrap_or(""))?;
        if !soft.is_empty() {
            row.insert(
                "loose_match".into(),
                Value::Array(
                    soft.iter()
                        .map(|s| json!({"surface": val(s, "surface"), "confidence": val(s, "confidence")}))
                        .collect(),
                ),
            );
        }
    }
    // revision / older_revision / withdrawn_in_revision: only for a revised document
    rt.rev.decorate(
        if confirmed { "fact" } else { "staged" },
        &mut row,
        row_str(r, "source_doc"),
        row_str(r, "fact_id").unwrap_or_default(),
    );
    Ok(row)
}

// ---------------------------------------------------------------------------------------------------------------------
// the search index
// ---------------------------------------------------------------------------------------------------------------------

/// One indexed row with the columns `search()` filters and prints.
#[derive(Debug, Clone)]
pub struct IndexRow {
    pub kind: &'static str,
    pub id: String,
    pub doc: String,
    pub date: Option<String>,
    pub confirmed: Option<bool>,
    pub predicate: Option<String>,
    pub subject_entity: Option<String>,
    pub subject_surface: Option<String>,
    pub summary: String,
    pub text: String,
    pub quote: Option<String>,
    pub flags: Vec<String>,
    pub src: Src,
    pub subject: Option<String>,
    pub object: Option<String>,
    pub status: Option<String>,
    pub record_kind: Option<String>,
    pub due: Value,
    pub owner_entity: Option<String>,
    pub owner_surface: Option<String>,
    pub stated_by: Option<String>,
    pub stated_at: Value,
    /// a commitment whose `confirmed` needs a variant suggestion of its subject: settled by [`SearchIndex::row_confirmed`]
    pub pending: bool,
    /// `loose_key(text)`, computed at the first collapse that needs it
    text_key: std::sync::OnceLock<String>,
}

/// The store row behind an index row: held as read, or (an index loaded from disk) as its JSON text, parsed at the first use.
#[derive(Debug, Default, Clone)]
pub struct Src {
    json: Option<String>,
    row: std::sync::OnceLock<Option<Row>>,
}

impl Src {
    #[must_use]
    pub fn of(r: Row) -> Self {
        Self {
            json: None,
            row: std::sync::OnceLock::from(Some(r)),
        }
    }

    fn lazy(json: String) -> Self {
        Self {
            json: Some(json),
            row: std::sync::OnceLock::new(),
        }
    }

    /// The row, if there is one.
    #[must_use]
    pub fn get(&self) -> Option<&Row> {
        self.row
            .get_or_init(|| self.json.as_deref().and_then(|j| serde_json::from_str(j).ok()))
            .as_ref()
    }

    fn json(&self) -> Option<String> {
        if let Some(j) = &self.json {
            return Some(j.clone());
        }
        self.row
            .get()
            .and_then(Option::as_ref)
            .and_then(|r| serde_json::to_string(r).ok())
    }
}

impl IndexRow {
    fn new(kind: &'static str, id: String, doc: String) -> Self {
        Self {
            kind,
            id,
            doc,
            date: None,
            confirmed: None,
            predicate: None,
            subject_entity: None,
            subject_surface: None,
            summary: String::new(),
            text: String::new(),
            quote: None,
            flags: Vec::new(),
            src: Src::default(),
            subject: None,
            object: None,
            status: None,
            record_kind: None,
            due: Value::Null,
            owner_entity: None,
            owner_surface: None,
            stated_by: None,
            stated_at: Value::Null,
            pending: false,
            text_key: std::sync::OnceLock::new(),
        }
    }
}

/// The inverted index over the rows of one database snapshot: built in memory, or read in place from the cache file (a query reads
/// the posting lists of its terms and the rows it scores and shows; nothing else is decoded).
pub struct SearchIndex {
    corpus: Corpus,
    rows: IndexRows,
    /// the validity key (ST-1, [`stamp`]): `<reference stamp>:<content digest>`; [`SearchIndex::stamp`] shows the first part
    stamp: String,
    /// the settled `confirmed` of pending commitment rows (`Index._settled`), once per index
    settled: std::sync::Mutex<HashMap<String, bool>>,
    /// what an incremental build reads of an earlier index (SX-1)
    aux: Aux,
    /// rows reused from the earlier index (`Index.reused`)
    pub reused: usize,
}

/// The rows of an index: built, or in the cache file (each read at its first use).
enum IndexRows {
    Mem(Vec<IndexRow>),
    Disk {
        sec: std::sync::Arc<tks_search::bin::Sections>,
        offs: Vec<u64>,
        cells: Vec<std::sync::OnceLock<Box<IndexRow>>>,
    },
}

/// SX-1 inputs of an index: per source row (`f<fact>`, `s<staged>`, `c<record>`, `d<document>`) its signature, dependency tokens and
/// row position (`units`), the global inputs of the rows (`Index._snap`) and the live fact ids (`Index._facts`).
#[derive(Default)]
struct AuxData {
    units: HashMap<String, Unit>,
    snap: Snap,
    facts: BTreeSet<String>,
}

/// [`AuxData`] built, or in the cache file (decoded when an incremental build first reads it).
enum Aux {
    Mem(AuxData),
    Disk {
        sec: std::sync::Arc<tks_search::bin::Sections>,
        cell: std::sync::OnceLock<AuxData>,
    },
}

/// The sections of the index file: the header (stamp, the corpus header), the corpus's postings, row offsets and rows, the index
/// rows' offsets and rows, the SX-1 inputs.
const S_HEAD: usize = 0;
const S_POST: usize = 1;
const S_COFFS: usize = 2;
const S_CROWS: usize = 3;
const S_ROFFS: usize = 4;
const S_ROWS: usize = 5;
const S_AUX: usize = 6;

/// One source row of the index: its signature, what it depends on, its row (none when it yields no row).
#[derive(Debug, Clone)]
struct Unit {
    sig: String,
    deps: Vec<String>,
    pos: Option<usize>,
}

/// A document's catalogue entry as the rows read it: title, date, age `old`.
#[derive(Debug, Clone, PartialEq)]
struct DocInfo {
    title: Option<String>,
    date: Value,
    old: bool,
}

/// `Index._snapshot`: the global inputs of the rows, as plain data.
#[derive(Debug, Clone, Default)]
struct Snap {
    forms: BTreeMap<String, Vec<String>>,
    prov_f: BTreeMap<String, String>,
    prov_r: BTreeMap<String, String>,
    held: BTreeSet<String>,
    dismissed: BTreeSet<String>,
    docs: BTreeMap<String, DocInfo>,
    docsig: BTreeMap<String, String>,
}

impl SearchIndex {
    /// Row `i` of the index (`idx.rows[i]`; read from the cache file at its first use: a row that does not read is an empty document
    /// row, which no filter keeps).
    #[must_use]
    pub fn row(&self, i: usize) -> &IndexRow {
        match &self.rows {
            IndexRows::Mem(v) => &v[i],
            IndexRows::Disk { sec, offs, cells } => cells[i].get_or_init(|| {
                let (a, b) = (offs[i], offs[i + 1]);
                Box::new(
                    usize::try_from(b - a)
                        .ok()
                        .and_then(|len| sec.read(S_ROWS, a, len))
                        .and_then(|buf| IndexRow::decode(&buf))
                        .unwrap_or_else(|| IndexRow::new("document", String::new(), String::new())),
                )
            }),
        }
    }

    fn aux(&self) -> &AuxData {
        match &self.aux {
            Aux::Mem(a) => a,
            Aux::Disk { sec, cell } => cell.get_or_init(|| {
                sec.read_all(S_AUX)
                    .and_then(|buf| {
                        let mut r = tks_search::bin::Reader::open(&buf, &index_key())?;
                        let a = decode_aux(&mut r)?;
                        r.done().then_some(a)
                    })
                    .unwrap_or_default()
            }),
        }
    }

    /// The BM25 corpus of the index (postings, `part`).
    #[must_use]
    pub fn corpus(&self) -> &Corpus {
        &self.corpus
    }

    /// `Index.row_confirmed`: the row's `confirmed`, settling a pending commitment (`record_confirmed`) once per index.
    pub fn row_confirmed(&self, rt: &Retriever<'_>, row: &IndexRow) -> Option<bool> {
        if !row.pending {
            return row.confirmed;
        }
        if let Ok(m) = self.settled.lock()
            && let Some(v) = m.get(&row.id)
        {
            return Some(*v);
        }
        let r = row.src.get()?;
        let adr = if rt.addressees().active() {
            rt.addressees().of(r)
        } else {
            None
        };
        let v = record_confirmed(rt, r, adr.as_deref());
        if let Ok(mut m) = self.settled.lock() {
            m.insert(row.id.clone(), v);
        }
        Some(v)
    }

    /// `Index.row_flags`: the row's flags, `unconfirmed` added when a pending commitment settles unconfirmed.
    pub fn row_flags(&self, rt: &Retriever<'_>, row: &IndexRow) -> Vec<String> {
        if row.pending && self.row_confirmed(rt, row) == Some(false) {
            let mut f: BTreeSet<String> = row.flags.iter().cloned().collect();
            f.insert("unconfirmed".into());
            return f.into_iter().collect();
        }
        row.flags.clone()
    }
}

/// `cheap_confirmed(r)`: `record_confirmed` of a commitment when it needs no variant suggestion; `None` when it does.
fn cheap_confirmed(r: &Row) -> Option<bool> {
    let (osurf, oe) = (text(r, "owner_surface"), text(r, "owner_entity_id"));
    let (ssurf, se) = (text(r, "subject_surface"), text(r, "subject_entity_id"));
    if osurf.is_some() && oe.is_none() {
        return Some(false);
    }
    if ssurf.is_none() || se.is_some() {
        return Some(true);
    }
    None
}

impl std::fmt::Debug for SearchIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchIndex")
            .field("rows", &self.len())
            .field("stamp", &self.stamp())
            .finish_non_exhaustive()
    }
}

impl SearchIndex {
    #[must_use]
    pub fn stamp(&self) -> &str {
        self.stamp.split_once(':').map_or(self.stamp.as_str(), |(s, _)| s)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        match &self.rows {
            IndexRows::Mem(v) => v.len(),
            IndexRows::Disk { cells, .. } => cells.len(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The D13 test hook's function.
#[cfg(test)]
pub(crate) type BuildHook = Box<dyn FnMut(&str)>;

#[cfg(test)]
thread_local! {
    /// D13 test hook: called at the steps of a search-index build on this thread (`index:stamped` once the stamp is read,
    /// `index:built` once the rows are read); the class test writes and undoes a row there from another connection.
    pub(crate) static BUILD_HOOK: RefCell<Option<BuildHook>> = RefCell::new(None);
}

#[cfg(test)]
fn build_step(point: &str) {
    BUILD_HOOK.with(|h| {
        if let Some(f) = h.borrow_mut().as_mut() {
            f(point);
        }
    });
}

#[cfg(not(test))]
fn build_step(_: &str) {}

/// The validity key of the index (ST-1): `<stamp>:<content>`. `<stamp>` is the reference's revision stamp ([`py_stamp`], shown as
/// `index.stamp`); `<content>` is a digest of every column of every row of [`CONTENT_TABLES`]. The reference's stamp hashes only
/// identifying columns (row ids, owner and subject entities), so an in-place UPDATE of a commitment's text, date, status or `stated_by`
/// kept it and a persisted or in-memory index of the old values was served; the content part makes any change to an indexed value a
/// new key, while a write that changes no indexed value (a no-op UPDATE, a write to a table the index does not read) keeps it, so it
/// rebuilds nothing.
///
/// Both parts are kept with the LV-2 change counters of [`CONTENT_TABLES`] (in this process, and in `search_index.content` beside the
/// index for the next one): the key is computed again only after a write to one of those tables or to the manifest, and then only the
/// tables whose counter moved are read for the content part. A counter only grows within an epoch, so a value kept under counters read
/// before a concurrent write is at worst computed again. Without the counters, and after a write inside an open unit of work, both
/// parts are computed every time.
fn stamp(store: &dyn Store, cat: &DocCatalog<'_>) -> Result<String> {
    // after a write inside a unit of work the counters may hold uncommitted bumps a rollback takes back: nothing is kept or reused
    let tv = if store.unit_written() {
        None
    } else {
        table_versions(store)
    };
    let head = tv.as_ref().map(|v| {
        format!(
            "{}|{}",
            tks_search::bin::code_key(),
            v.get("").map_or("", String::as_str)
        )
    });
    let gate = tv.as_ref().map(|v| {
        let ctrs: Vec<&str> = CONTENT_TABLES
            .iter()
            .map(|(t, _)| v.get(*t).map_or("-", String::as_str))
            .collect();
        let mf = cat
            .manifest
            .as_deref()
            .and_then(tks_core::fsio::stat_sig)
            .unwrap_or_else(|| "-".to_string());
        format!("{}|{mf}", ctrs.join(","))
    });
    let file = index_file(store).map(|p| p.with_extension("content"));
    let db = store.path().to_string();
    let mut memo = ContentMemo::default();
    if let Some(hd) = &head {
        let mem = CONTENT_MEMO
            .lock()
            .ok()
            .and_then(|m| m.get(&db).filter(|x| &x.head == hd).cloned());
        memo = mem
            .or_else(|| file.as_deref().and_then(|f| ContentMemo::read(f, hd)))
            .unwrap_or_default();
    }
    if let (Some(g), Some((mg, key))) = (&gate, &memo.key)
        && g == mg
    {
        return Ok(key.clone());
    }
    let py = py_stamp(store, cat)?;
    let mut h = Sha256::new();
    for (table, sql) in CONTENT_TABLES {
        h.update(table.as_bytes());
        h.update([0]);
        if !store.has_table(table)? {
            continue;
        }
        let ctr = tv.as_ref().and_then(|v| v.get(table)).cloned();
        let kept = ctr
            .as_ref()
            .and_then(|c| memo.tables.get(table).filter(|(mc, _)| mc == c))
            .map(|(_, d)| d.clone());
        let d = if let Some(d) = kept {
            d
        } else {
            let d = store.rows_digest(sql)?;
            if let Some(c) = ctr {
                memo.tables.insert(table.to_string(), (c, d.clone()));
            }
            d
        };
        h.update(d.as_bytes());
    }
    let key = format!("{py}:{}", &tks_store::hex(&h.finalize())[..16]);
    // D13: a digest read after a write that landed while the stamp was computed is not kept under the counters read before it
    let unmoved = tv.is_some() && table_versions(store) == tv;
    if let (Some(hd), Some(g), true) = (head, gate, unmoved) {
        memo.head = hd;
        memo.key = Some((g, key.clone()));
        if let Some(f) = &file {
            tks_search::bin::write_file(f, memo.text().as_bytes());
        }
        if let Ok(mut m) = CONTENT_MEMO.lock() {
            m.insert(db, memo);
        }
    }
    Ok(key)
}

/// ST-1: the tables the index reads (its rows, and what they are built from: registry forms, provenance, held surfaces, dismissed
/// claims), each with the rows whose every column the content part of [`stamp`] hashes ([`Store::rows_digest`], in any row order).
/// They are also every table [`py_stamp`] reads.
const CONTENT_TABLES: [(&str, &str); 8] = [
    ("facts", "SELECT * FROM facts"),
    (
        "staged_facts",
        "SELECT * FROM staged_facts WHERE status IN ('open','promoted')",
    ),
    ("commitments", "SELECT * FROM commitments"),
    ("row_revisions", "SELECT * FROM row_revisions"),
    ("entities", "SELECT * FROM entities"),
    ("entity_aliases", "SELECT * FROM entity_aliases"),
    ("events", "SELECT * FROM events"),
    ("auto_decisions", "SELECT * FROM auto_decisions"),
];

/// What [`stamp`] keeps per database: the code key and counter epoch it is valid under, each table's `(counter, digest)`, and the
/// key last computed with the counters and manifest signature it was computed under.
#[derive(Clone, Default)]
struct ContentMemo {
    head: String,
    tables: BTreeMap<String, (String, String)>,
    key: Option<(String, String)>,
}

static CONTENT_MEMO: std::sync::Mutex<BTreeMap<String, ContentMemo>> = std::sync::Mutex::new(BTreeMap::new());

impl ContentMemo {
    fn text(&self) -> String {
        let mut t = format!("{}\n", self.head);
        if let Some((g, k)) = &self.key {
            let _ = writeln!(t, "key {g} {k}");
        }
        for (n, (c, d)) in &self.tables {
            let _ = writeln!(t, "table {n} {c} {d}");
        }
        t
    }

    /// `search_index.content` when it was written under `head` (this code, this counter epoch).
    fn read(path: &Path, head: &str) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        let mut lines = text.lines();
        if lines.next()? != head {
            return None;
        }
        let mut out = Self {
            head: head.to_string(),
            ..Self::default()
        };
        for l in lines {
            let f: Vec<&str> = l.split(' ').collect();
            match f.as_slice() {
                ["key", g, k] => out.key = Some(((*g).to_string(), (*k).to_string())),
                ["table", n, c, d] => {
                    out.tables
                        .insert((*n).to_string(), ((*c).to_string(), (*d).to_string()));
                }
                _ => return None,
            }
        }
        Some(out)
    }
}

/// The reference's revision stamp of everything the index reads (`search._stamp`; shown as `index.stamp`): the identifying columns of
/// every source table, the document keys and the manifest's mtime and size. Not a complete validity key on its own (see [`stamp`]).
fn py_stamp(store: &dyn Store, cat: &DocCatalog<'_>) -> Result<String> {
    let mut h = Sha256::new();
    let mut feed = |tag: &str, sql: &str, cols: &[&str]| -> Result<()> {
        h.update(tag.as_bytes());
        let table = tag
            .split(':')
            .next()
            .unwrap_or(tag)
            .split('.')
            .next()
            .unwrap_or(tag);
        if table != "entities" && !store.has_table(table)? {
            return Ok(());
        }
        // `repr(cursor.execute(sql).fetchall())`: one repr of the list of row tuples per table
        let mut text = String::from("[");
        for (k, r) in store.query(sql, &[])?.iter().enumerate() {
            if k > 0 {
                text.push_str(", ");
            }
            let vals: Vec<String> = cols
                .iter()
                .map(|c| tks_core::pyval::py_repr(&val(r, c)))
                .collect();
            text.push('(');
            text.push_str(&vals.join(", "));
            if vals.len() == 1 {
                text.push(',');
            }
            text.push(')');
        }
        text.push(']');
        h.update(text.as_bytes());
        Ok(())
    };
    feed(
        "facts",
        "SELECT fact_id FROM facts ORDER BY fact_id",
        &["fact_id"],
    )?;
    if store.has_table("staged_facts")? {
        feed(
            "staged_facts",
            "SELECT fact_id, status, promoted_fact_id FROM staged_facts ORDER BY fact_id",
            &["fact_id", "status", "promoted_fact_id"],
        )?;
    }
    if store.has_table("commitments")? {
        feed(
            "commitments",
            "SELECT rec_id, owner_entity_id, subject_entity_id FROM commitments ORDER BY rec_id",
            &["rec_id", "owner_entity_id", "subject_entity_id"],
        )?;
    }
    // only for a database with revised documents: the stamp of every other one is unchanged
    if store.has_table("row_revisions")?
        && !store
            .query("SELECT 1 FROM row_revisions ORDER BY row_id LIMIT 1", &[])?
            .is_empty()
    {
        feed(
            "row_revisions",
            "SELECT row_kind, row_id, revision, withdrawn_in_revision FROM row_revisions ORDER BY row_kind, row_id",
            &["row_kind", "row_id", "revision", "withdrawn_in_revision"],
        )?;
    }
    feed(
        "entities",
        "SELECT entity_id, name FROM entities ORDER BY entity_id",
        &["entity_id", "name"],
    )?;
    feed(
        "entity_aliases",
        "SELECT entity_id, alias FROM entity_aliases ORDER BY entity_id, alias",
        &["entity_id", "alias"],
    )?;
    if store.has_table("events")? {
        feed(
            "events",
            "SELECT event_id FROM events ORDER BY event_id",
            &["event_id"],
        )?;
    }
    if store.has_table("auto_decisions")? {
        feed(
            "auto_decisions",
            "SELECT decision_id, state FROM auto_decisions ORDER BY decision_id",
            &["decision_id", "state"],
        )?;
    }
    let keys: Vec<Value> = cat.entries.keys().map(|k| json!(k)).collect();
    h.update(tks_core::pyval::py_json_dumps(&Value::Array(keys)).as_bytes());
    if let Some(mf) = cat.manifest.as_ref().filter(|m| m.is_file())
        && let Ok(md) = std::fs::metadata(mf)
    {
        use std::os::unix::fs::MetadataExt;
        let ns = i128::from(md.mtime()) * 1_000_000_000 + i128::from(md.mtime_nsec());
        h.update(format!("{ns}:{}", md.len()).as_bytes());
    }
    Ok(tks_store::hex(&h.finalize())[..16].to_string())
}

struct Builder<'r, 'a> {
    rt: &'r Retriever<'a>,
    held: HashSet<String>,
    ctx: HashMap<String, Vec<Vec<String>>>,
    corpus: Corpus,
    rows: Vec<IndexRow>,
    /// `_stems_memo`: the stems of registry forms and surfaces, which repeat on many rows
    stem_memo: RefCell<HashMap<String, Vec<String>>>,
    /// the entities a surface names exactly (`exact_entities`), per surface
    exact_memo: RefCell<HashMap<String, Vec<String>>>,
    /// the global inputs of this build (`_snap`)
    snap: Snap,
    /// the dependency tokens of the row being built
    deps: RefCell<BTreeSet<String>>,
    /// the units of this build
    units: HashMap<String, Unit>,
    reused: usize,
}

impl Builder<'_, '_> {
    fn stems_m(&self, t: &str) -> Vec<String> {
        if let Some(v) = self.stem_memo.borrow().get(t) {
            return v.clone();
        }
        let v = stems(t);
        self.stem_memo.borrow_mut().insert(t.to_string(), v.clone());
        v
    }

    /// Entity-weight fields: one stem list per surface / registry form.
    fn entity_tokens(&self, eids: &[Option<&str>], surfaces: &[Option<&str>]) -> Vec<Vec<String>> {
        let mut fields: Vec<Vec<String>> = Vec::new();
        let mut ids: Vec<String> = eids
            .iter()
            .flatten()
            .filter(|e| !e.is_empty())
            .map(|e| (*e).to_string())
            .collect();
        for s in surfaces.iter().flatten().filter(|s| !s.is_empty()) {
            fields.push(self.stems_m(s));
            {
                let f = make_form(self.rt.catalog.memo.as_deref(), s);
                let mut d = self.deps.borrow_mut();
                for k in [&f.key, &f.compact] {
                    if !k.is_empty() {
                        d.insert(format!("k:{k}"));
                    }
                }
            }
            let hit = self.exact_memo.borrow().get(*s).cloned();
            let found = hit.unwrap_or_else(|| {
                let v: Vec<String> = self.rt.exact(s).into_iter().map(|(e, _)| e).collect();
                self.exact_memo.borrow_mut().insert((*s).to_string(), v.clone());
                v
            });
            ids.extend(found);
        }
        let mut seen_forms: HashSet<&str> = HashSet::new();
        let uniq: BTreeSet<String> = ids.into_iter().collect();
        for eid in &uniq {
            self.deps.borrow_mut().insert(format!("e:{eid}"));
            for raw in self.rt.registry_forms.get(eid).into_iter().flatten() {
                if seen_forms.insert(raw.as_str()) {
                    fields.push(self.stems_m(raw));
                }
            }
        }
        fields.into_iter().filter(|f| !f.is_empty()).collect()
    }

    fn flags(&self, confirmed: bool, doc: &str, surfaces: &[Option<&str>], extra: &[&str]) -> Vec<String> {
        let mut flags: BTreeSet<String> = extra.iter().map(|s| (*s).to_string()).collect();
        if !confirmed {
            flags.insert("unconfirmed".into());
        }
        if !doc.is_empty() {
            self.deps.borrow_mut().insert(format!("d:{doc}"));
            let info = self.doc(doc);
            if info.old {
                flags.insert("stale".into());
            }
        }
        for s in surfaces.iter().flatten().filter(|s| !s.is_empty()) {
            let k = loose_key(s, false);
            let held = self.held.contains(&k);
            self.deps.borrow_mut().insert(format!("h:{k}"));
            if held {
                flags.insert("held".into());
            }
        }
        flags.into_iter().collect()
    }

    fn context(&mut self, doc: &str) -> Vec<Vec<String>> {
        if let Some(c) = self.ctx.get(doc) {
            return c.clone();
        }
        let t = self.doc(doc).title;
        let c = match t.map(|t| stems(&t)) {
            Some(s) if !s.is_empty() => vec![s],
            _ => Vec::new(),
        };
        self.ctx.insert(doc.to_string(), c.clone());
        c
    }

    /// Add a row. `body_texts` / `title_texts`: the texts the body and title stems came from, for their compound candidates (TF-1).
    fn add(
        &mut self,
        row: IndexRow,
        body: &[Vec<String>],
        entity: &[Vec<String>],
        title: &[Vec<String>],
        body_texts: &[&str],
        title_texts: &[&str],
    ) {
        let context = if row.kind == "document" {
            Vec::new()
        } else {
            self.context(&row.doc)
        };
        let folds = Folds::of(body_texts, title_texts);
        self.corpus
            .add_row_folds(row.kind, &row.id, body, entity, title, &context, &folds);
        self.rows.push(row);
    }

    /// `_doc`: the snapshot's entry of a document, else its catalogue entry now.
    fn doc(&self, doc: &str) -> DocInfo {
        self.snap
            .docs
            .get(doc)
            .cloned()
            .unwrap_or_else(|| doc_info(self.rt, doc))
    }

    fn auto_extra(&self, id: Option<&str>, map: &BTreeMap<String, String>) -> Vec<&'static str> {
        if let Some(i) = id {
            self.deps.borrow_mut().insert(format!("p:{i}"));
        }
        let mut fx = Vec::new();
        if let Some(p) = id.and_then(|i| map.get(i)).filter(|p| !p.is_empty()) {
            fx.push("auto");
            if p.contains("CONTRADICTED") {
                fx.push("stale");
            }
        }
        fx
    }

    /// `unit(key, src, ...)` of the reference, first half: the unit of an earlier index when its source row is identical and nothing
    /// it depends on changed (its row, if any, is appended again); `false` when it must be built.
    fn reuse(&mut self, key: &str, sig: &str, prev: Option<(&SearchIndex, &HashSet<String>)>) -> bool {
        let Some((p, changed)) = prev else {
            return false;
        };
        let Some(old) = p.aux().units.get(key) else {
            return false;
        };
        if old.sig != sig || old.deps.iter().any(|d| changed.contains(d)) {
            return false;
        }
        let pos = old.pos.map(|i| {
            self.rows.push(p.row(i).clone());
            self.corpus.push_row(p.corpus.row(i).clone());
            self.rows.len() - 1
        });
        self.units.insert(
            key.to_string(),
            Unit {
                sig: sig.to_string(),
                deps: old.deps.clone(),
                pos,
            },
        );
        self.reused += 1;
        true
    }

    /// Second half: record the unit just built (its row, when `added`, is the last one).
    fn record(&mut self, key: String, sig: String, added: bool) {
        let deps: Vec<String> = std::mem::take(&mut *self.deps.borrow_mut()).into_iter().collect();
        let pos = added.then(|| self.rows.len() - 1);
        self.units.insert(key, Unit { sig, deps, pos });
    }

    #[allow(clippy::too_many_lines)]
    fn build(mut self, prev: Option<&SearchIndex>) -> Result<Built> {
        let rt = self.rt;
        let st = rt.store;
        let facts = st.query("SELECT * FROM facts ORDER BY fact_id", &[])?;
        let fact_ids: BTreeSet<String> = facts
            .iter()
            .filter(|r| !rt.dismissed.contains(row_str(r, "claim_key").unwrap_or("")))
            .filter_map(|r| opt(r, "fact_id"))
            .collect();
        let changed: Option<HashSet<String>> = prev.filter(|p| !p.aux().units.is_empty()).map(|p| {
            changes(
                &p.aux().snap,
                &self.snap,
                &p.aux().facts,
                &fact_ids,
                rt.catalog.memo.as_deref(),
            )
        });
        let pv = prev.zip(changed.as_ref());
        for r in facts {
            let fid = opt(&r, "fact_id").unwrap_or_default();
            let (key, sig) = (format!("f{fid}"), row_sig(&r));
            if self.reuse(&key, &sig, pv) {
                continue;
            }
            self.deps
                .borrow_mut()
                .insert(format!("c:{}", row_str(&r, "claim_key").unwrap_or("")));
            if rt.dismissed.contains(row_str(&r, "claim_key").unwrap_or("")) {
                self.record(key, sig, false);
                continue;
            }
            let quotes = quotes_of(&r);
            let object = opt(&r, "object");
            let mut body: Vec<Vec<String>> = quotes.iter().map(|q| stems(q)).collect();
            let mut btexts: Vec<String> = quotes.clone();
            if text(&r, "object_entity_id").is_none() {
                body.push(stems(object.as_deref().unwrap_or("")));
                btexts.push(object.clone().unwrap_or_default());
            }
            let subject = opt(&r, "subject");
            let ent = self.entity_tokens(&[subject.as_deref(), row_str(&r, "object_entity_id")], &[]);
            let mut fx: Vec<&'static str> = Vec::new();
            if row_str(&r, "source_fidelity") == Some("DERIVED") {
                fx.push("derived");
            }
            fx.extend(self.auto_extra(Some(&fid), &rt.prov.facts));
            let doc = doccat::row_doc(row_str(&r, "doc_id"), row_str(&r, "source_doc"));
            let mut row = IndexRow::new("fact", fid, doc.clone());
            row.date = date10(row_str(&r, "observed_at"));
            row.confirmed = Some(true);
            row.predicate = opt(&r, "predicate");
            row.subject_entity.clone_from(&subject);
            row.summary = format!(
                "{} {} {}",
                py_opt(subject.as_deref()),
                py_opt(row.predicate.as_deref()),
                py_opt(object.as_deref())
            );
            row.text = quotes
                .first()
                .cloned()
                .or_else(|| object.clone())
                .unwrap_or_default();
            row.quote = quotes.first().cloned();
            row.flags = self.flags(true, &doc, &[], &fx);
            row.subject = subject;
            row.object = object;
            row.src = Src::of(r);
            let bt: Vec<&str> = btexts.iter().map(String::as_str).collect();
            self.add(row, &body, &ent, &[], &bt, &[]);
            self.record(key, sig, true);
        }
        if st.has_table("staged_facts")? {
            for r in st.query(
                "SELECT * FROM staged_facts WHERE status IN ('open','promoted') ORDER BY fact_id",
                &[],
            )? {
                let fid = opt(&r, "fact_id").unwrap_or_default();
                let (key, sig) = (format!("s{fid}"), row_sig(&r));
                if self.reuse(&key, &sig, pv) {
                    continue;
                }
                self.deps
                    .borrow_mut()
                    .insert(format!("c:{}", row_str(&r, "claim_key").unwrap_or("")));
                if rt.dismissed.contains(row_str(&r, "claim_key").unwrap_or("")) {
                    self.record(key, sig, false);
                    continue;
                }
                if row_str(&r, "status") == Some("promoted") {
                    let pf = val(&r, "promoted_fact_id");
                    self.deps
                        .borrow_mut()
                        .insert(format!("f:{}", tks_core::pyval::py_str(&pf)));
                    if text(&r, "promoted_fact_id").is_some_and(|p| fact_ids.contains(&p)) {
                        self.record(key, sig, false);
                        continue;
                    }
                }
                let quotes = quotes_of(&r);
                let object = opt(&r, "object");
                let mut body: Vec<Vec<String>> = quotes.iter().map(|q| stems(q)).collect();
                let mut btexts: Vec<String> = quotes.clone();
                if text(&r, "object_entity_id").is_none() && text(&r, "object_surface").is_none() {
                    body.push(stems(object.as_deref().unwrap_or("")));
                    btexts.push(object.clone().unwrap_or_default());
                }
                let (se, oe) = (text(&r, "subject_entity_id"), text(&r, "object_entity_id"));
                let ssurf = text(&r, "subject_surface")
                    .or_else(|| if se.is_some() { None } else { opt(&r, "subject") });
                let osurf = text(&r, "object_surface");
                let ent = self.entity_tokens(
                    &[se.as_deref(), oe.as_deref()],
                    &[
                        if se.is_some() { None } else { ssurf.as_deref() },
                        if oe.is_some() { None } else { osurf.as_deref() },
                    ],
                );
                let mut fx: Vec<&'static str> = Vec::new();
                if text(&r, "flags").is_some_and(|f| f.split(',').any(|x| x == "derived")) {
                    fx.push("derived");
                }
                fx.extend(self.auto_extra(Some(&fid), &rt.prov.facts));
                let doc = doccat::row_doc(row_str(&r, "doc_id"), row_str(&r, "source_doc"));
                let mut row = IndexRow::new("staged", fid, doc.clone());
                row.date = date10(row_str(&r, "observed_at"));
                row.confirmed = Some(false);
                row.predicate = opt(&r, "predicate");
                row.subject_entity.clone_from(&se);
                row.subject_surface.clone_from(&ssurf);
                row.summary = format!(
                    "{} {} {}",
                    py_opt(se.as_deref().or(ssurf.as_deref())),
                    py_opt(row.predicate.as_deref()),
                    py_opt(oe.as_deref().or(osurf.as_deref()).or(object.as_deref()))
                );
                row.text = quotes
                    .first()
                    .cloned()
                    .or_else(|| object.clone())
                    .unwrap_or_default();
                row.quote = quotes.first().cloned();
                row.flags = self.flags(false, &doc, &[ssurf.as_deref(), osurf.as_deref()], &fx);
                row.subject = se.or(ssurf);
                row.object = object;
                row.src = Src::of(r);
                let bt: Vec<&str> = btexts.iter().map(String::as_str).collect();
                self.add(row, &body, &ent, &[], &bt, &[]);
                self.record(key, sig, true);
            }
        }
        if st.has_table("commitments")? {
            for r in st.query("SELECT * FROM commitments ORDER BY rec_id", &[])? {
                let rec = opt(&r, "rec_id").unwrap_or_default();
                let (key, sig) = (format!("c{rec}"), row_sig(&r));
                if self.reuse(&key, &sig, pv) {
                    continue;
                }
                let btexts: Vec<String> = ["text", "quote", "due_raw"]
                    .iter()
                    .filter_map(|k| text(&r, k))
                    .collect();
                let body: Vec<Vec<String>> = btexts.iter().map(|t| stems(t)).collect();
                let (oe, se) = (text(&r, "owner_entity_id"), text(&r, "subject_entity_id"));
                let (osurf, ssurf) = (text(&r, "owner_surface"), text(&r, "subject_surface"));
                let mut ent = self.entity_tokens(
                    &[oe.as_deref(), se.as_deref()],
                    &[
                        if oe.is_some() { None } else { osurf.as_deref() },
                        if se.is_some() { None } else { ssurf.as_deref() },
                    ],
                );
                ent.extend(
                    [osurf.as_deref(), ssurf.as_deref()]
                        .into_iter()
                        .flatten()
                        .map(|x| self.stems_m(x)),
                );
                let cheap = cheap_confirmed(&r);
                let confirmed = cheap.unwrap_or(true);
                let mut fx: Vec<&'static str> = text(&r, "flags")
                    .map(|f| {
                        f.split(',')
                            .filter_map(|x| ROW_OWNER_FLAGS.iter().find(|k| **k == x).copied())
                            .collect()
                    })
                    .unwrap_or_default();
                fx.extend(self.auto_extra(Some(&rec), &rt.prov.records));
                let doc = doccat::row_doc(row_str(&r, "doc_id"), row_str(&r, "source_doc"));
                let mut row = IndexRow::new("commitment", rec, doc.clone());
                // RX-11: a record's date is the date of the message its sentence sits in (`stated_at`, from the correspondence
                // block header) when it has one, else its document's date; `since` / `until` filter on it and the lean row shows it
                // as `event_date`
                row.date = tks_dates::record_day(row_str(&r, "stated_at"), row_str(&r, "observed_at"));
                row.confirmed = Some(confirmed);
                row.pending = cheap.is_none();
                row.status = opt(&r, "status");
                row.record_kind = opt(&r, "kind");
                row.due = val(&r, "due");
                row.owner_entity.clone_from(&oe);
                row.owner_surface.clone_from(&osurf);
                row.stated_by = text(&r, "stated_by");
                row.stated_at = val(&r, "stated_at");
                row.subject_entity = se;
                row.subject_surface.clone_from(&ssurf);
                row.summary = opt(&r, "text").unwrap_or_default();
                row.text.clone_from(&row.summary);
                row.quote = opt(&r, "quote");
                row.flags = self.flags(confirmed, &doc, &[osurf.as_deref(), ssurf.as_deref()], &fx);
                row.src = Src::of(r);
                let bt: Vec<&str> = btexts.iter().map(String::as_str).collect();
                self.add(row, &body, &ent, &[], &bt, &[]);
                self.record(key, sig, true);
            }
        }
        for key in rt.catalog.keys() {
            let ukey = format!("d{key}");
            if self.reuse(&ukey, &ukey, pv) {
                continue;
            }
            self.deps.borrow_mut().insert(format!("d:{key}"));
            let it = self.doc(&key);
            let Some(title) = it.title.filter(|t| !t.is_empty()) else {
                self.record(ukey.clone(), ukey, false);
                continue;
            };
            let mut row = IndexRow::new("document", key.clone(), key.clone());
            row.date = it.date.as_str().map(str::to_string);
            row.summary.clone_from(&title);
            row.text.clone_from(&title);
            // the reference's `_flags(True, key, [], [])` has no dependency set here: only d:<key> (above)
            let keep = std::mem::take(&mut *self.deps.borrow_mut());
            row.flags = self.flags(true, &key, &[], &[]);
            *self.deps.borrow_mut() = keep;
            self.add(row, &[], &[], &[stems(&title)], &[], &[title.as_str()]);
            self.record(ukey.clone(), ukey, true);
        }
        self.corpus.finish();
        Ok((self.corpus, self.rows, self.units, fact_ids, self.reused))
    }
}

/// What a [`Builder`] makes: corpus, rows, units, live fact ids, reused rows.
type Built = (
    Corpus,
    Vec<IndexRow>,
    HashMap<String, Unit>,
    BTreeSet<String>,
    usize,
);

/// The built indexes of this process: store path -> (change key of [`retriever_key`] when the store has one, revision stamp, index).
type CachedIndex = (Option<String>, String, std::sync::Arc<SearchIndex>);
static INDEX_CACHE: std::sync::Mutex<BTreeMap<String, CachedIndex>> = std::sync::Mutex::new(BTreeMap::new());

thread_local! {
    /// `candidates.FORM_MEMO`: the forms this thread computed (`make_form` is a pure function of its argument), per workspace (MW-1):
    /// each workspace's memo is primed from that workspace's forms file (`readcache.prime_forms`) and written back there when it grew
    /// (`_save_forms`), never into another's.
    static FORMS: ExitLeak<RefCell<WsMemos<FormMemo>>> = const { ExitLeak(RefCell::new(Vec::new())) };
}

/// MW-1: the memos of a thread, one per workspace, keyed by the workspace's memo directory ([`memo_dir`]; `None`: a store without a
/// cache directory, whose memo is never written), the newest first.
type WsMemos<M> = Vec<(Option<PathBuf>, M)>;

/// MW-1: at most this many workspaces' memos per thread. An older one is dropped unwritten: each retriever writes its workspace's
/// memo when it drops, so a dropped memo only lacks what a still-living retriever of a ninth workspace computed.
const MEMO_WORKSPACES: usize = 8;

/// The memo of the workspace whose memo directory is `dir` (created empty, unprimed, when the thread has none), moved to the front.
fn ws_memo<'s, M: Default>(slots: &'s mut WsMemos<M>, dir: Option<&Path>) -> &'s mut M {
    match slots.iter().position(|(d, _)| same_dir(d.as_deref(), dir)) {
        Some(0) => {}
        Some(i) => {
            let s = slots.remove(i);
            slots.insert(0, s);
        }
        None => {
            slots.insert(0, (dir.map(Path::to_path_buf), M::default()));
            slots.truncate(MEMO_WORKSPACES);
        }
    }
    &mut slots[0].1
}

/// The same memo directory, compared as bytes (`Path`'s `==` parses both into components, which every memoised `make_form` would pay).
fn same_dir(a: Option<&Path>, b: Option<&Path>) -> bool {
    a.map(Path::as_os_str) == b.map(Path::as_os_str)
}

/// The directory of a store's read memos: `<cache dir>/<version tag>` ([`cache_file`] without the file name).
fn memo_dir(store: &dyn Store) -> Option<PathBuf> {
    cache_dir(store).map(|d| d.join(tks_search::bin::version_tag()))
}

fn memo_file(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.rs.bin"))
}

#[derive(Default)]
struct FormMemo {
    map: HashMap<String, std::rc::Rc<Form>>,
    primed: bool,
    added: usize,
}

const FORMS_MAX: usize = 50_000;

fn forms_key() -> String {
    format!("forms|{}", tks_search::bin::code_key())
}

/// `make_form(raw)`, memoised for the thread in the memo of the workspace whose memo directory is `memo` ([`DocCatalog`]'s).
pub(crate) fn make_form(memo: Option<&Path>, raw: &str) -> std::rc::Rc<Form> {
    FORMS.with(|m| {
        let mut slots = m.borrow_mut();
        let m = ws_memo(&mut slots, memo);
        if let Some(f) = m.map.get(raw) {
            return std::rc::Rc::clone(f);
        }
        if !m.primed {
            load_forms(m, memo);
            if let Some(f) = m.map.get(raw) {
                return std::rc::Rc::clone(f);
            }
        }
        let f = std::rc::Rc::new(tks_candidates::make_form(raw));
        if m.map.len() < FORMS_MAX {
            m.map.insert(raw.to_string(), std::rc::Rc::clone(&f));
            m.added += 1;
        }
        f
    })
}

fn load_forms(m: &mut FormMemo, memo: Option<&Path>) {
    m.primed = true;
    {
        let file = memo.map(|d| memo_file(d, "forms"));
        let mut loaded: Vec<(String, Form)> = Vec::new();
        if let Some(buf) = file.as_deref().and_then(|p| std::fs::read(p).ok()) {
            let key = forms_key();
            let read = || -> Option<Vec<(String, Form)>> {
                let mut r = tks_search::bin::Reader::open(&buf, &key)?;
                let n = r.usize()?;
                let mut v = Vec::with_capacity(n.min(FORMS_MAX));
                for _ in 0..n {
                    let raw = r.str()?;
                    let toks = r.strs()?;
                    let stoks = r.strs()?;
                    let key = r.str()?;
                    let compact = r.str()?;
                    let phon = r.str()?;
                    let has_digit = r.bool()?;
                    let ni = r.usize()?;
                    let mut idents = Vec::with_capacity(ni.min(64));
                    for _ in 0..ni {
                        idents.push(r.strs()?);
                    }
                    v.push((
                        raw.clone(),
                        Form {
                            raw,
                            toks,
                            stoks,
                            key,
                            compact,
                            phon,
                            has_digit,
                            idents,
                        },
                    ));
                }
                r.done().then_some(v)
            };
            loaded = read().unwrap_or_default();
        }
        for (k, f) in loaded {
            m.map.entry(k).or_insert_with(|| std::rc::Rc::new(f));
        }
    }
}

/// Write the memo of the workspace whose memo directory is `memo` to its forms file when this thread computed new forms for it since
/// it was primed (or last written); another workspace's memo is never written there (MW-1).
pub fn save_forms(memo: Option<&Path>) {
    let Some(dir) = memo else { return };
    let path = memo_file(dir, "forms");
    FORMS.with(|m| {
        let mut slots = m.borrow_mut();
        let Some((_, m)) = slots.iter_mut().find(|(d, _)| same_dir(d.as_deref(), Some(dir))) else {
            return;
        };
        if m.added == 0 {
            return;
        }
        m.added = 0;
        let mut keys: Vec<&String> = m.map.keys().collect();
        keys.sort_dyn();
        let mut w = tks_search::bin::Writer::new();
        w.usize(keys.len());
        for k in keys {
            let f = &m.map[k];
            w.str(&f.raw);
            w.strs(&f.toks);
            w.strs(&f.stoks);
            w.str(&f.key);
            w.str(&f.compact);
            w.str(&f.phon);
            w.bool(f.has_digit);
            w.usize(f.idents.len());
            for i in &f.idents {
                w.strs(i);
            }
        }
        tks_search::bin::write_file(&path, &w.finish(&forms_key()));
    });
}

/// The cache directory of a store's derived read data: `<directory of the database>/cache` (the workspace's out directory, mode 700, as
/// the reference's `<corpus_out>/cache`); `None` for a database that is not a file or when `TKS_INDEX_CACHE=0`.
#[must_use]
pub fn cache_dir(store: &dyn Store) -> Option<PathBuf> {
    if !tks_search::bin::enabled() {
        return None;
    }
    if let Some((_, d)) = workspace_of(store) {
        return Some(d);
    }
    let p = Path::new(store.path());
    if !p.is_file() {
        return None;
    }
    Some(p.parent()?.join("cache"))
}

/// The read-cache file `name` of `store` (`<cache_dir>/rs-<version>/<name>.rs.bin`): every disk cache of this binary is named this way
/// and keyed `<name>|<code key>|...` ([`tks_search::bin::code_key`]: the running executable is the version). MV-1: the files live in
/// a directory of their own version ([`tks_search::bin::version_tag`]), so a binary never reads, rebuilds or overwrites a file
/// another binary uses; [`sweep_versions`] removes the directories no binary has written for [`VERSION_KEEP_SECS`].
#[must_use]
pub fn cache_file(store: &dyn Store, name: &str) -> Option<PathBuf> {
    cache_dir(store).map(|d| {
        d.join(tks_search::bin::version_tag())
            .join(format!("{name}.rs.bin"))
    })
}

/// MV-1: a read-cache directory of another version that no process has written to for this long is removed (two days: a binary
/// still in use rewrites its caches after every write to the database, which the daily pipeline makes twice a day; one removed
/// too early costs that binary one rebuild, never a loop).
pub const VERSION_KEEP_SECS: u64 = 2 * 86_400;

/// The read caches binaries before MV-1 wrote directly into the cache directory: removed by [`sweep_versions`] once older than
/// [`VERSION_KEEP_SECS`] (other files there, such as the score caches and `refresh.json`, are not this module's).
const UNVERSIONED: [&str; 12] = [
    "search_index",
    "commitments",
    "heads",
    "forms",
    "suggestions",
    "addressees",
    "asks",
    "mentions",
    "mention_layer",
    "catalog_counts",
    "entity_row_docs",
    "decision_float",
];

/// MV-1: remove the read caches of other versions that have not been written for [`VERSION_KEEP_SECS`] (as of `now`): `rs-*`
/// directories other than this binary's, and the files binaries before MV-1 wrote into `dir` itself. Never touches this binary's
/// own directory, nor a version written to within the window. Errors are ignored (a cache is only a cache). Returns what it removed.
pub fn sweep_versions(dir: &Path, now: std::time::SystemTime) -> Vec<PathBuf> {
    let own = tks_search::bin::version_tag();
    let old = |m: &std::fs::Metadata| {
        m.modified()
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|d| d.as_secs() >= VERSION_KEEP_SECS)
    };
    let mut gone = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return gone;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Ok(m) = e.metadata() else { continue };
        let legacy = UNVERSIONED
            .iter()
            .any(|n| name == format!("{n}.rs.bin") || name == format!("{n}.rs.key"))
            || (name.starts_with("clarifications_queue-") && name.ends_with(".rs.bin"));
        let other = m.is_dir() && name.starts_with(tks_search::bin::VERSION_PREFIX) && name != own;
        if !(legacy && m.is_file() || other) || !old(&m) {
            continue;
        }
        let p = e.path();
        let ok = if other {
            std::fs::remove_dir_all(&p).is_ok()
        } else {
            std::fs::remove_file(&p).is_ok()
        };
        if ok {
            gone.push(p);
        }
    }
    gone
}

/// `{database path: (corpus directory, cache directory)}` of the workspaces this process opened (`Workspace.of(store)` of the
/// reference): the read caches live in `<corpus_out>/cache`, beside the refresh marker.
static WORKSPACES: std::sync::Mutex<BTreeMap<String, (PathBuf, PathBuf)>> =
    std::sync::Mutex::new(BTreeMap::new());

/// Record where a workspace's corpus and read caches are (called when a workspace is opened: `facade::Tks::open`).
pub fn register_workspace(db_path: &Path, corpus_dir: &Path, corpus_out: &Path) {
    if let Ok(mut m) = WORKSPACES.lock() {
        m.insert(
            db_path.to_string_lossy().to_string(),
            (corpus_dir.to_path_buf(), corpus_out.join("cache")),
        );
    }
}

/// `(corpus directory, cache directory)` of a store's workspace, when this process opened it.
#[must_use]
pub fn workspace_of(store: &dyn Store) -> Option<(PathBuf, PathBuf)> {
    WORKSPACES.lock().ok()?.get(store.path()).cloned()
}

/// Seconds after which a refresh marker is a crashed writer's (`readcache.REFRESH_MAX_AGE`).
const REFRESH_MAX_AGE: f64 = 300.0;

/// `readcache.refresh_in_progress(store)`: ANOTHER live process holds `<corpus_out>/cache/refresh.json` (it is bringing the read caches
/// up to date after its write), the marker is younger than 300 s and its process is alive.
#[must_use]
pub fn refresh_in_progress(store: &dyn Store) -> bool {
    let Some(dir) = cache_dir(store) else {
        return false;
    };
    let Some(v) = std::fs::read_to_string(dir.join("refresh.json"))
        .ok()
        .and_then(|t| tks_core::json::parse_str(&t).ok())
    else {
        return false;
    };
    let (Some(pid), Some(started)) = (
        v.get("pid").and_then(Value::as_u64),
        v.get("started").and_then(Value::as_f64),
    ) else {
        return false;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    pid != u64::from(std::process::id())
        && now - started <= REFRESH_MAX_AGE
        && Path::new(&format!("/proc/{pid}")).exists()
}

/// The search-index refresher of a writer (`tks_incremental::register_refresh`): build the index of the store's current content and
/// write it to disk, so the first read of every process after the write loads it instead of building it.
pub fn refresh_index(store: &dyn Store) {
    let Some((corpus, _)) = workspace_of(store) else {
        return;
    };
    let Ok(prov) = provenance_of(store) else {
        return;
    };
    if let Ok(rt) = Retriever::new(store, Some(&corpus), &prov) {
        let _ = rt.search_index();
    }
}

fn index_file(store: &dyn Store) -> Option<PathBuf> {
    cache_file(store, "search_index")
}

/// The state of the database a disk cache is keyed on, and the size and modification time of the manifest: equal keys mean no write
/// to what the read side reads since (a stamp computed then is still the stamp).
///
/// The database part is [`read_token`] when the per-table counters are installed (LV-2): a checkpoint, the `-wal` a reader creates or
/// a writer removes, a work-queue write (`tasks.next`, a heartbeat) and a no-op write leave it as it was, so what a writer's refresh
/// or the previous reader wrote stays valid. Without the counters it is the size and modification time of the database and its
/// write-ahead log (any write, checkpoint or `-wal` change is a new key).
fn file_key(store: &dyn Store, manifest: Option<&Path>) -> Option<String> {
    let db = Path::new(store.path());
    let stat = |p: &Path| tks_core::fsio::stat_sig(p).unwrap_or_else(|| "-".to_string());
    if !db.is_file() {
        return None;
    }
    // ST-1: not the counters after a write inside an open unit of work (see [`read_token`])
    let counted = if store.unit_written() {
        None
    } else {
        counters_token(store)
    };
    let state = counted.unwrap_or_else(|| {
        let wal = PathBuf::from(format!("{}-wal", db.display()));
        format!("{}|{}", stat(db), stat(&wal))
    });
    Some(format!(
        "{}|{state}|{}",
        tks_search::bin::code_key(),
        manifest.map_or_else(|| "-".to_string(), stat)
    ))
}

/// A value derived from the whole database, kept in the read-cache directory for the next process while the database files are
/// unchanged ([`file_key`]: size and mtime of the database and its write-ahead log, and this binary). `compute` runs on a miss and its
/// value is written; a file that does not decode is a miss. Without a cache directory, or inside a unit of work (whose reads may see
/// changes no file shows yet), the value is computed and nothing is read or written. A commit changes the key.
pub fn persisted<T>(
    store: &dyn Store,
    name: &str,
    compute: impl FnOnce() -> Result<T>,
    enc: impl Fn(&T, &mut tks_search::bin::Writer),
    dec: impl Fn(&mut tks_search::bin::Reader<'_>) -> Option<T>,
) -> Result<T> {
    if store.in_write_unit() {
        return compute();
    }
    let (Some(path), Some(fk)) = (cache_file(store, name), file_key(store, None)) else {
        return compute();
    };
    let key = format!("{name}|{fk}");
    if let Some(v) = std::fs::read(&path).ok().and_then(|buf| {
        let mut r = tks_search::bin::Reader::open(&buf, &key)?;
        let v = dec(&mut r)?;
        r.done().then_some(v)
    }) {
        return Ok(v);
    }
    let v = compute()?;
    // a write that landed while it was computed: the value may hold it, the key does not; the next reader computes it again
    if file_key(store, None).as_deref() == Some(fk.as_str()) {
        let mut w = tks_search::bin::Writer::new();
        enc(&v, &mut w);
        tks_search::bin::write_file(&path, &w.finish(&key));
    }
    Ok(v)
}

/// The key of a read cache derived from the database AND the documents of its workspace: [`file_key`] with the manifest, and the
/// signature of the documents directory (documents are written by a rename, which changes it). `None` without a database file or a
/// documents directory.
#[must_use]
pub fn docs_files_key(store: &dyn Store, manifest: Option<&Path>, docs_dir: Option<&Path>) -> Option<String> {
    let dir = tks_core::fsio::stat_sig(docs_dir?)?;
    Some(format!("{}|{dir}", file_key(store, manifest)?))
}

/// The key of [`persisted`]: the size and modification time of the database and its write-ahead log, and this binary.
#[must_use]
pub fn db_files_key(store: &dyn Store) -> Option<String> {
    file_key(store, None)
}

/// `i64` through the `u64` of the cache format.
#[must_use]
pub fn enc_i64(v: i64) -> u64 {
    u64::from_ne_bytes(v.to_ne_bytes())
}

/// The `i64` [`enc_i64`] wrote.
#[must_use]
pub fn dec_i64(v: u64) -> i64 {
    i64::from_ne_bytes(v.to_ne_bytes())
}

fn seen_differs(p: &Path, files: &str, stamp: &str) -> bool {
    std::fs::read_to_string(p).map_or(true, |t| t != format!("{files}\n{stamp}"))
}

fn index_key() -> String {
    format!("search_index|{}", tks_search::bin::code_key())
}

/// The index on disk (`readcache.load_index`): `None` unless it was written by this code for this content stamp. Only the header,
/// the term table and the row offsets are read here.
fn load_index(path: &Path, stamp: Option<&str>) -> Option<SearchIndex> {
    let sec = std::sync::Arc::new(tks_search::bin::Sections::open(path)?);
    let head = sec.read_all(S_HEAD)?;
    let mut r = tks_search::bin::Reader::open(&head, &index_key())?;
    let got = r.str()?;
    if stamp.is_some_and(|s| s != got) {
        return None;
    }
    let corpus = Corpus::open(&mut r, &sec, S_POST, S_COFFS, S_CROWS)?;
    let n = r.usize()?;
    if !r.done() {
        return None;
    }
    let raw = sec.read_all(S_ROFFS)?;
    if raw.len() != (n + 1) * 8 {
        return None;
    }
    let offs: Vec<u64> = raw
        .as_chunks::<8>()
        .0
        .iter()
        .map(|c| u64::from_le_bytes(*c))
        .collect();
    if offs.windows(2).any(|w| w[0] > w[1]) || offs.last().copied() != sec.len_of(S_ROWS) {
        return None;
    }
    Some(SearchIndex {
        corpus,
        rows: IndexRows::Disk {
            sec: std::sync::Arc::clone(&sec),
            offs,
            cells: (0..n).map(|_| std::sync::OnceLock::new()).collect(),
        },
        stamp: got,
        settled: std::sync::Mutex::new(HashMap::new()),
        aux: Aux::Disk {
            sec,
            cell: std::sync::OnceLock::new(),
        },
        reused: 0,
    })
}

fn decode_aux(rd: &mut tks_search::bin::Reader<'_>) -> Option<AuxData> {
    let count = rd.usize()?;
    let mut units = HashMap::with_capacity(count.min(1 << 22));
    for _ in 0..count {
        let key = rd.str()?;
        let sig = rd.str()?;
        let deps = rd.strs()?;
        let pos = match rd.u64()? {
            0 => None,
            x => Some(usize::try_from(x - 1).ok()?),
        };
        units.insert(key, Unit { sig, deps, pos });
    }
    let snap = decode_snap(rd)?;
    let facts = rd.strs()?.into_iter().collect();
    Some(AuxData { units, snap, facts })
}

fn decode_map(r: &mut tks_search::bin::Reader<'_>) -> Option<BTreeMap<String, String>> {
    let n = r.usize()?;
    let mut m = BTreeMap::new();
    for _ in 0..n {
        let k = r.str()?;
        m.insert(k, r.str()?);
    }
    Some(m)
}

fn decode_snap(r: &mut tks_search::bin::Reader<'_>) -> Option<Snap> {
    let n = r.usize()?;
    let mut forms = BTreeMap::new();
    for _ in 0..n {
        let k = r.str()?;
        forms.insert(k, r.strs()?);
    }
    let prov_f = decode_map(r)?;
    let prov_r = decode_map(r)?;
    let held = r.strs()?.into_iter().collect();
    let dismissed = r.strs()?.into_iter().collect();
    let n = r.usize()?;
    let mut docs = BTreeMap::new();
    for _ in 0..n {
        let k = r.str()?;
        let title = r.opt_str()?;
        let date = r.value()?;
        let old = r.bool()?;
        docs.insert(k, DocInfo { title, date, old });
    }
    let docsig = decode_map(r)?;
    Some(Snap {
        forms,
        prov_f,
        prov_r,
        held,
        dismissed,
        docs,
        docsig,
    })
}

fn encode_map(w: &mut tks_search::bin::Writer, m: &BTreeMap<String, String>) {
    w.usize(m.len());
    for (k, v) in m {
        w.str(k);
        w.str(v);
    }
}

/// The bytes of the index file ([`load_index`] reads them): equal indexes encode to equal bytes, whether their rows were built or
/// read from an earlier file.
fn encode_index(idx: &SearchIndex) -> Vec<u8> {
    let mut h = tks_search::bin::Writer::new();
    h.str(&idx.stamp);
    let cp = idx.corpus.encode(&mut h);
    h.usize(idx.len());
    let (mut offs, mut rows) = (Vec::with_capacity((idx.len() + 1) * 8), Vec::new());
    for i in 0..idx.len() {
        offs.extend_from_slice(&(rows.len() as u64).to_le_bytes());
        rows.extend_from_slice(&idx.row(i).encode());
    }
    offs.extend_from_slice(&(rows.len() as u64).to_le_bytes());
    let ax = idx.aux();
    let mut w = tks_search::bin::Writer::new();
    let mut keys: Vec<&String> = ax.units.keys().collect();
    keys.sort_dyn();
    w.usize(keys.len());
    for k in keys {
        let u = &ax.units[k];
        w.str(k);
        w.str(&u.sig);
        w.strs(&u.deps);
        w.u64(u.pos.map_or(0, |p| p as u64 + 1));
    }
    let sn = &ax.snap;
    w.usize(sn.forms.len());
    for (k, v) in &sn.forms {
        w.str(k);
        w.strs(v);
    }
    encode_map(&mut w, &sn.prov_f);
    encode_map(&mut w, &sn.prov_r);
    w.strs(&sn.held.iter().collect::<Vec<_>>());
    w.strs(&sn.dismissed.iter().collect::<Vec<_>>());
    w.usize(sn.docs.len());
    for (k, d) in &sn.docs {
        w.str(k);
        w.opt_str(d.title.as_deref());
        w.value(&d.date);
        w.bool(d.old);
    }
    encode_map(&mut w, &sn.docsig);
    w.strs(&ax.facts.iter().collect::<Vec<_>>());
    let (head, aux) = (h.finish(&index_key()), w.finish(&index_key()));
    tks_search::bin::Sections::build(&[&head, &cp.postings, &cp.offsets, &cp.rows, &offs, &rows, &aux])
}

/// `readcache.save_index`: the index for the next process (derived data; a failure caches nothing).
fn save_index(path: &Path, idx: &SearchIndex) {
    tks_search::bin::write_file(path, &encode_index(idx));
    // once per new state of the database and version: the place to drop what other versions left behind (MV-1)
    if let Some(dir) = path.parent().and_then(Path::parent) {
        sweep_versions(dir, std::time::SystemTime::now());
    }
}

/// A JSON value of an index row, written in place: null, a string, or (any other value) its JSON text.
fn enc_value(w: &mut tks_search::bin::Writer, v: &Value) {
    match v {
        Value::Null => w.u64(0),
        Value::String(s) => {
            w.u64(1);
            w.text(s);
        }
        other => {
            w.u64(2);
            w.text(&other.to_string());
        }
    }
}

fn dec_value(r: &mut tks_search::bin::Reader<'_>) -> Option<Value> {
    match r.u64()? {
        0 => Some(Value::Null),
        1 => Some(Value::String(r.text()?)),
        2 => tks_core::json::parse_str(r.text_ref()?).ok(),
        _ => None,
    }
}

impl IndexRow {
    /// The row as the cache file stores it (strings in place: a row is read on its own).
    fn encode(&self) -> Vec<u8> {
        let mut w = tks_search::bin::Writer::new();
        w.text(self.kind);
        w.text(&self.id);
        w.text(&self.doc);
        w.opt_text(self.date.as_deref());
        w.u64(match self.confirmed {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        });
        for o in [&self.predicate, &self.subject_entity, &self.subject_surface] {
            w.opt_text(o.as_deref());
        }
        w.text(&self.summary);
        w.text(&self.text);
        w.opt_text(self.quote.as_deref());
        w.texts(&self.flags);
        w.opt_text(self.src.json().as_deref());
        for o in [&self.subject, &self.object, &self.status, &self.record_kind] {
            w.opt_text(o.as_deref());
        }
        enc_value(&mut w, &self.due);
        for o in [&self.owner_entity, &self.owner_surface, &self.stated_by] {
            w.opt_text(o.as_deref());
        }
        enc_value(&mut w, &self.stated_at);
        w.bool(self.pending);
        w.into_raw()
    }

    fn decode(b: &[u8]) -> Option<Self> {
        let mut r = tks_search::bin::Reader::raw_of(b);
        let kind: &'static str = match r.text_ref()? {
            "fact" => "fact",
            "staged" => "staged",
            "commitment" => "commitment",
            "document" => "document",
            _ => return None,
        };
        let mut x = IndexRow::new(kind, r.text()?, r.text()?);
        x.date = r.opt_text()?;
        x.confirmed = match r.u64()? {
            0 => None,
            1 => Some(false),
            2 => Some(true),
            _ => return None,
        };
        x.predicate = r.opt_text()?;
        x.subject_entity = r.opt_text()?;
        x.subject_surface = r.opt_text()?;
        x.summary = r.text()?;
        x.text = r.text()?;
        x.quote = r.opt_text()?;
        x.flags = r.texts()?;
        x.src = r.opt_text()?.map_or_else(Src::default, Src::lazy);
        x.subject = r.opt_text()?;
        x.object = r.opt_text()?;
        x.status = r.opt_text()?;
        x.record_kind = r.opt_text()?;
        x.due = dec_value(&mut r)?;
        x.owner_entity = r.opt_text()?;
        x.owner_surface = r.opt_text()?;
        x.stated_by = r.opt_text()?;
        x.stated_at = dec_value(&mut r)?;
        x.pending = r.bool()?;
        r.done().then_some(x)
    }
}

/// Build the index of `rt`'s store.
pub fn build_index(rt: &Retriever<'_>) -> Result<SearchIndex> {
    build_index_from(rt, None)
}

/// `Index(rt, cat, stamp, prev)`: [`build_index`] reusing the rows of `prev` (an index of an earlier snapshot) whose source row and
/// inputs did not change (SX-1); the result equals a full build.
pub fn build_index_from(rt: &Retriever<'_>, prev: Option<&SearchIndex>) -> Result<SearchIndex> {
    build_index_stamped(rt, prev, None)
}

fn build_index_stamped(
    rt: &Retriever<'_>,
    prev: Option<&SearchIndex>,
    stamped: Option<String>,
) -> Result<SearchIndex> {
    let mut held = HashSet::new();
    if rt.store.has_table("auto_decisions")? {
        for r in rt.store.query(
            "SELECT surface FROM auto_decisions WHERE state='held' ORDER BY decision_id",
            &[],
        )? {
            held.insert(loose_key(row_str(&r, "surface").unwrap_or(""), false));
        }
    }
    let snap = snapshot(rt, &held, prev.map(|p| &p.aux().snap));
    let b = Builder {
        rt,
        held,
        ctx: HashMap::new(),
        corpus: Corpus::new(),
        rows: Vec::new(),
        stem_memo: RefCell::new(HashMap::new()),
        exact_memo: RefCell::new(HashMap::new()),
        snap: snap.clone(),
        deps: RefCell::new(BTreeSet::new()),
        units: HashMap::new(),
        reused: 0,
    };
    let (corpus, rows, units, facts, reused) = b.build(prev)?;
    Ok(SearchIndex {
        corpus,
        rows: IndexRows::Mem(rows),
        stamp: match stamped {
            Some(s) => s,
            None => stamp(rt.store, &rt.catalog)?,
        },
        settled: std::sync::Mutex::new(HashMap::new()),
        aux: Aux::Mem(AuxData { units, snap, facts }),
        reused,
    })
}

/// SX-1 check (a diagnostic, `tks-history`'s `hist_jsonl` `_sx1`): build the index from scratch and again from the index on disk, and
/// compare their encodings. -> `{equal, rows, reused, from_disk}`.
///
/// # Errors
/// A store error of either build.
pub fn sx1_check(rt: &Retriever<'_>) -> Result<Value> {
    let enc = encode_index;
    let t = std::time::Instant::now();
    let full = build_index(rt)?;
    let full_s = t.elapsed().as_secs_f64();
    let t = std::time::Instant::now();
    let prev = index_file(rt.store).and_then(|p| load_index(&p, None));
    let load_s = t.elapsed().as_secs_f64();
    let t = std::time::Instant::now();
    let inc = build_index_from(rt, prev.as_ref())?;
    let inc_s = t.elapsed().as_secs_f64();
    let (a, b) = (enc(&full), enc(&inc));
    // the save of an incremental index copies the rows still as read: written and read back, it is still the full build
    let tmp = std::env::temp_dir().join(format!("tks-sx1-{}.bin", std::process::id()));
    save_index(&tmp, &inc);
    let again = load_index(&tmp, None);
    let _ = std::fs::remove_file(&tmp);
    let reloaded_equal = again.as_ref().is_some_and(|x| enc(x) == a);
    let first = a.iter().zip(&b).position(|(x, y)| x != y);
    let (fu, iu) = (&full.aux().units, &inc.aux().units);
    let units_equal = fu.len() == iu.len()
        && fu.iter().all(|(k, u)| {
            iu.get(k)
                .is_some_and(|v| v.sig == u.sig && v.deps == u.deps && v.pos == u.pos)
        });
    Ok(
        json!({"equal": a == b, "reloaded_equal": reloaded_equal, "units_equal": units_equal, "first_difference": first, "rows": full.len(),
              "reused": inc.reused, "from_disk": prev.is_some(), "full_s": full_s, "load_s": load_s, "incremental_s": inc_s}),
    )
}

/// `Index._sig(r)`: a digest of the source row (its columns in order).
fn row_sig(r: &Row) -> String {
    tks_search::bin::map_sig(r)
}

fn doc_info(rt: &Retriever<'_>, doc: &str) -> DocInfo {
    let it = rt.catalog.item(doc, false);
    DocInfo {
        title: it["title"].as_str().map(str::to_string),
        date: it.get("date").cloned().unwrap_or(Value::Null),
        old: it["age"].as_str() == Some("old"),
    }
}

/// `Index._doc_sig(key)`: what a document's catalogue entry is read from when that is only its manifest entry and its file (the
/// entry and the file's stat); `None` (read again) for a document whose date may come from its rows.
fn doc_sig(rt: &Retriever<'_>, key: &str) -> Option<String> {
    let meta = rt.catalog.entries().get(key)?;
    let docs = rt.catalog.docs_dir()?;
    tks_dates::doc_anchor(&Value::Object(meta.clone()))?;
    let mut cands: Vec<String> = meta
        .get("file")
        .and_then(Value::as_str)
        .map(str::to_string)
        .into_iter()
        .collect();
    cands.push(format!("{key}.md"));
    let st = cands.iter().find_map(|c| {
        let m = std::fs::metadata(docs.join(c)).ok()?;
        let t = tks_core::fsio::mtime_ns(&m);
        #[cfg(unix)]
        let ino = std::os::unix::fs::MetadataExt::ino(&m);
        #[cfg(not(unix))]
        let ino = 0u64;
        Some(format!("{c}|{ino}|{t}|{}", m.len()))
    });
    Some(format!(
        "{}|{}",
        serde_json::to_string(meta).unwrap_or_default(),
        st.unwrap_or_default()
    ))
}

/// `Index._snapshot(prev)`: a document whose manifest entry and file did not change since `prev` keeps its entry from there.
fn snapshot(rt: &Retriever<'_>, held: &HashSet<String>, prev: Option<&Snap>) -> Snap {
    let mut snap = Snap {
        forms: rt
            .registry_forms
            .iter()
            .map(|(e, f)| {
                let mut v = f.clone();
                v.sort_dyn();
                (e.clone(), v)
            })
            .collect_btree(),
        prov_f: rt.prov.facts.clone(),
        prov_r: rt.prov.records.clone(),
        held: held.iter().cloned().collect(),
        dismissed: rt.dismissed.clone(),
        ..Snap::default()
    };
    for key in rt.catalog.keys() {
        let sg = doc_sig(rt, &key);
        let old = prev.and_then(|p| {
            (sg.is_some() && p.docsig.get(&key) == sg.as_ref())
                .then(|| p.docs.get(&key).cloned())
                .flatten()
        });
        let info = old.unwrap_or_else(|| doc_info(rt, &key));
        snap.docs.insert(key.clone(), info);
        if let Some(sg) = sg {
            snap.docsig.insert(key, sg);
        }
    }
    snap
}

/// `Index._changes(old, new, old_facts, new_facts)`: the dependency tokens whose input differs between two snapshots.
fn changes(
    old: &Snap,
    new: &Snap,
    old_facts: &BTreeSet<String>,
    new_facts: &BTreeSet<String>,
    memo: Option<&Path>,
) -> HashSet<String> {
    let mut out = HashSet::new();
    let ents: BTreeSet<&String> = old.forms.keys().chain(new.forms.keys()).collect();
    let none: Vec<String> = Vec::new();
    for e in ents {
        let (a, b) = (
            old.forms.get(e).unwrap_or(&none),
            new.forms.get(e).unwrap_or(&none),
        );
        if old.forms.get(e) != new.forms.get(e) {
            out.insert(format!("e:{e}"));
            for raw in a.iter().chain(b) {
                let f = make_form(memo, raw);
                for k in [&f.key, &f.compact] {
                    if !k.is_empty() {
                        out.insert(format!("k:{k}"));
                    }
                }
            }
        }
    }
    for (a, b) in [(&old.prov_f, &new.prov_f), (&old.prov_r, &new.prov_r)] {
        for i in a.keys().chain(b.keys()) {
            if a.get(i) != b.get(i) {
                out.insert(format!("p:{i}"));
            }
        }
    }
    out.extend(old.held.symmetric_difference(&new.held).map(|s| format!("h:{s}")));
    out.extend(
        old.dismissed
            .symmetric_difference(&new.dismissed)
            .map(|c| format!("c:{c}")),
    );
    for d in old.docs.keys().chain(new.docs.keys()) {
        if old.docs.get(d) != new.docs.get(d) {
            out.insert(format!("d:{d}"));
        }
    }
    out.extend(
        old_facts
            .symmetric_difference(new_facts)
            .map(|f| format!("f:{f}")),
    );
    out
}

/// `reindex`: the size of the index (nothing is stored). -> `{stamp, rows, by_kind, terms, avg_length}`.
pub fn reindex(rt: &Retriever<'_>) -> Result<Value> {
    let idx = build_index(rt)?;
    let mut kinds: BTreeMap<&str, i64> = BTreeMap::new();
    for r in (0..idx.len()).map(|i| idx.row(i)) {
        *kinds.entry(r.kind).or_insert(0) += 1;
    }
    let avg = quantise(idx.corpus.avgdl(), 4).map_err(Error::from)?;
    Ok(json!({
        "stamp": idx.stamp(), "rows": idx.len(), "by_kind": kinds, "terms": idx.corpus.terms(),
        "avg_length": score_json(avg),
    }))
}

// ---------------------------------------------------------------------------------------------------------------------
// search
// ---------------------------------------------------------------------------------------------------------------------

#[allow(clippy::cast_precision_loss)] // a score is at most a few hundred: exact in a double
fn score_json(q4: i128) -> Value {
    json!(q4 as f64 / 10_000.0)
}

fn row_out(
    rt: &Retriever<'_>,
    idx: &SearchIndex,
    f: &tks_search::Found,
    parsed: &Parsed,
    complete: bool,
    detail: bool,
) -> Result<Value> {
    let row = idx.row(f.row);
    let cat = &rt.catalog;
    let mut out = Map::new();
    out.insert("kind".into(), json!(row.kind));
    out.insert("id".into(), json!(row.id));
    out.insert("score".into(), score_json(f.score_q4));
    out.insert("doc_id".into(), json!(row.doc));
    out.extend(cat.info(Some(&row.doc)));
    out.insert("date".into(), or_null(row.date.as_deref()));
    out.insert("text".into(), json!(row.text));
    out.insert("quote".into(), or_null(row.quote.as_deref()));
    out.insert(
        "quote_truncated".into(),
        json!(crate::quotes::quote_truncated(row.quote.as_deref())),
    );
    out.insert("summary".into(), json!(row.summary));
    out.insert(
        "confirmed".into(),
        idx.row_confirmed(rt, row).map_or(Value::Null, |c| json!(c)),
    );
    out.insert("flags".into(), json!(idx.row_flags(rt, row)));
    let crow = idx.corpus.row(f.row);
    let units: Vec<&str> = f.hits.iter().map(|h| parsed.units[h.unit].raw.as_str()).collect();
    let via_registry: BTreeSet<&str> = f
        .hits
        .iter()
        .filter(|h| h.alt != 0 && parsed.units[h.unit].alts[h.alt] != parsed.units[h.unit].alts[0])
        .map(|h| parsed.units[h.unit].raw.as_str())
        .collect();
    let via_entity: BTreeSet<&str> = f
        .hits
        .iter()
        .filter(|h| {
            parsed.units[h.unit].alts[h.alt]
                .stems
                .iter()
                .all(|t| crow.via_entity().contains(t))
        })
        .map(|h| parsed.units[h.unit].raw.as_str())
        .collect();
    out.insert(
        "matched".into(),
        json!({"units": units, "via_registry": via_registry, "via_entity": via_entity}),
    );
    match row.kind {
        "fact" | "staged" => {
            out.insert("subject".into(), or_null(row.subject.as_deref()));
            out.insert("predicate".into(), or_null(row.predicate.as_deref()));
            out.insert("object".into(), or_null(row.object.as_deref()));
        }
        "commitment" => {
            out.insert("record_kind".into(), or_null(row.record_kind.as_deref()));
            out.insert("status".into(), or_null(row.status.as_deref()));
            out.insert("due".into(), row.due.clone());
            out.insert("owner_entity_id".into(), or_null(row.owner_entity.as_deref()));
            out.insert("owner_surface".into(), or_null(row.owner_surface.as_deref()));
            if let Some(sb) = &row.stated_by {
                out.insert("stated_by".into(), json!(sb));
                out.insert("stated_at".into(), row.stated_at.clone());
            }
        }
        _ => {
            let d = cat.item(&row.id, true);
            out.insert("doc_title".into(), d["title"].clone());
            out.insert("doc_date".into(), d["date"].clone());
            out.insert("doc_kind".into(), d["kind"].clone());
            out.insert("counts".into(), d["counts"].clone());
        }
    }
    if let Some(src) = row.src.get() {
        // additive: only rows of a revised document
        if let Some(inf) = rt.rev.info(row.kind, row_str(src, "source_doc"), &row.id) {
            out.extend(inf);
        }
    }
    if detail && let Some(src) = row.src.get() {
        if row.kind == "commitment" {
            let mut full = [commitment_row(rt, src)];
            attach_suggestions(rt, &mut full);
            let [full] = full;
            out.insert("commitment_row".into(), Value::Object(full));
        } else {
            out.insert(
                "fact_row".into(),
                Value::Object(fact_row(rt, src, row.kind == "fact")?),
            );
        }
    }
    out.insert("complete".into(), json!(complete));
    Ok(Value::Object(out))
}

fn parsed_json(p: &Parsed) -> Value {
    json!({
        "units": p.units.iter().map(|u| json!({"text": u.raw, "alternatives": u.alts.iter().map(|a| json!(a.stems)).collect::<Vec<_>>()})).collect::<Vec<_>>(),
        "excluded": p.excluded,
    })
}

const KIND_NAMES: [&str; 4] = KIND_ORDER;

fn allowed_of(names: &[&str]) -> Vec<String> {
    names.iter().map(|s| (*s).to_string()).collect()
}

/// `search`: ranked token search over facts, staged facts, commitments and document titles (`tks/search.py::search`).
/// Arguments: `kind, since, until, doc, owner, status, unconfirmed, predicate, possible_hr, match (auto|all|any), limit, offset,
/// detail, include_weak, stated_by`.
pub fn search(rt: &Retriever<'_>, text: &str, kw: &Value) -> Result<Value> {
    let i = rt.search_index()?;
    search_in(rt, i, text, kw)
}

/// [`search`] against a prebuilt index.
#[allow(clippy::too_many_lines)]
pub fn search_in(rt: &Retriever<'_>, idx: &SearchIndex, query_text: &str, kw: &Value) -> Result<Value> {
    let empty = Map::new();
    let a = kw.as_object().unwrap_or(&empty);
    known_args(
        a,
        &[
            "kind",
            "since",
            "until",
            "doc",
            "owner",
            "status",
            "unconfirmed",
            "predicate",
            "possible_hr",
            "match",
            "limit",
            "offset",
            "detail",
            "include_weak",
            "stated_by",
            "compact",
            "include_history",
            "_docs",
        ],
    )?;
    let compact = arg_truthy(a, "compact").unwrap_or(false);
    if arg_truthy(a, "include_history").unwrap_or(false) {
        rt.include_history.set(true);
    }
    let match_mode = arg_str(a, "match")?.unwrap_or_else(|| "auto".into());
    if !matches!(match_mode.as_str(), "auto" | "all" | "any") {
        return Err(bad("match must be auto, all or any"));
    }
    let kinds = args::as_set("kind", arg(a, "kind"), Some(&allowed_of(&KIND_NAMES)))?;
    let since = args::check_date("since", arg(a, "since"))?;
    let until = args::check_date("until", arg(a, "until"))?;
    let statuses = args::as_set("status", arg(a, "status"), Some(&allowed_of(&RECORD_STATUSES)))?;
    let lim = usize::try_from(args::check_limit(arg(a, "limit"), args::DEFAULT_LIMIT)?).unwrap_or(usize::MAX);
    let off = usize_of(args::check_offset(arg(a, "offset"))?);
    let weak = arg_truthy(a, "include_weak").unwrap_or(false);
    let detail = arg_truthy(a, "detail").unwrap_or(false);
    let unconfirmed = arg_truthy(a, "unconfirmed");
    // HR-0 / D30: `possible_hr` is a plain flag no row carries; it is accepted and ignored, as `documents.list` does
    let predicate = arg_str(a, "predicate")?.filter(|p| !p.is_empty());
    // `_docs`: an already resolved set of document keys (what `ask` passes to its related rows); an empty set is "no scope"
    let docs = match a.get("_docs") {
        // an already resolved set of document keys: an EMPTY set stays empty (it selects nothing, P7-50)
        Some(Value::Array(d)) => Some(
            d.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect::<BTreeSet<_>>(),
        ),
        _ => rt.catalog.resolve_spec(arg(a, "doc"))?,
    };
    let owner = arg_str(a, "owner")?.filter(|o| !o.is_empty());
    let owner_ok = owner.as_deref().map(|o| owner_matcher(rt, o, weak));
    let stated = arg_str(a, "stated_by")?.filter(|o| !o.is_empty());
    let stated_ok = stated.as_deref().map(|o| stated_by_matcher(rt, o, weak));
    let mut parsed = parse_query_folded(query_text, &|t| idx.corpus.live(t));
    expand_units(&mut parsed, rt);

    let keep = |row: &IndexRow| -> bool {
        if kinds.as_ref().is_some_and(|k| !k.contains(row.kind)) {
            return false;
        }
        if row.kind != "document" && row.src.get().is_some_and(|s| rt.hidden_row(row.kind, s, &row.id)) {
            return false;
        }
        if docs.as_ref().is_some_and(|d| !d.contains(&row.doc)) {
            return false;
        }
        if since.is_some() || until.is_some() {
            let Some(d) = row.date.as_deref() else {
                return false;
            };
            if since.as_deref().is_some_and(|s| d < s) || until.as_deref().is_some_and(|u| d > u) {
                return false;
            }
        }
        if let Some(u) = unconfirmed
            && (row.confirmed.is_none() || idx.row_confirmed(rt, row) == Some(u))
        {
            return false;
        }
        if predicate.is_some() && row.predicate != predicate {
            return false;
        }
        if statuses
            .as_ref()
            .is_some_and(|s| !row.status.as_deref().is_some_and(|x| s.contains(x)))
        {
            return false;
        }
        if let Some(ok) = &owner_ok {
            match row.kind {
                "commitment" => {
                    if !ok(row.owner_entity.as_deref(), row.owner_surface.as_deref()) {
                        return false;
                    }
                }
                "fact" | "staged" => {
                    if row.predicate.as_deref() != Some("owns")
                        || !ok(row.subject_entity.as_deref(), row.subject_surface.as_deref())
                    {
                        return false;
                    }
                }
                _ => return false,
            }
        }
        if let Some(ok) = &stated_ok
            && (row.kind != "commitment" || !ok(row.stated_by.as_deref()))
        {
            return false;
        }
        true
    };

    let n_units = parsed.units.len();
    let mut note: Option<&str> = None;
    let mut results: Vec<tks_search::Found> = Vec::new();
    if parsed.units.is_empty() {
        note = Some("no searchable terms (only stop words, exclusions or punctuation)");
    } else {
        for f in idx
            .corpus
            .run(&parsed, match_mode == "all")
            .map_err(Error::from)?
        {
            if keep(idx.row(f.row)) {
                results.push(f);
            }
        }
    }
    rt.check()?;
    let complete: Vec<bool> = results.iter().map(|f| f.hits.len() == n_units).collect();
    let tiered = match_mode == "auto";
    let mut order: Vec<usize> = (0..results.len()).collect();
    order.sort_by_cached_key_dyn(|&i| {
        let row = idx.row(results[i].row);
        order_key(
            complete[i],
            results[i].score_q4,
            kind_order(row.kind).unwrap_or(usize::MAX),
            &row.id,
            tiered,
        )
    });
    let distinct = collapse_order(
        &order,
        &results.iter().map(|f| idx.row(f.row)).collect::<Vec<_>>(),
    );
    let total = distinct.len();
    let total_complete = distinct.iter().filter(|(i, _)| complete[*i]).count();
    let relaxed = match_mode == "auto" && n_units >= 2 && !results.is_empty() && total_complete == 0;
    let mut rows = Vec::new();
    for (i, dups) in distinct.iter().skip(off).take(lim) {
        let mut row = row_out(rt, idx, &results[*i], &parsed, complete[*i], detail)?;
        if !dups.is_empty()
            && let Value::Object(m) = &mut row
        {
            let me = idx.row(results[*i].row);
            let others: Vec<&IndexRow> = dups.iter().map(|j| idx.row(results[*j].row)).collect();
            let mut also = Value::Array(
                others
                    .iter()
                    .take(ALSO_MAX)
                    .map(|o| json!({"kind": o.kind, "id": o.id, "doc_id": o.doc, "date": o.date, "summary": o.summary}))
                    .collect(),
            );
            mark_doc_flags(rt, &mut also); // RC-8: a copy in a flagged document says so
            m.insert("also".into(), also);
            m.insert("also_count".into(), json!(others.len()));
            let ds: BTreeSet<&str> = std::iter::once(me.doc.as_str())
                .chain(others.iter().map(|o| o.doc.as_str()))
                .collect();
            m.insert("doc_ids".into(), json!(ds));
        }
        rows.push(row);
    }
    let mut out = Map::new();
    out.insert("query".into(), json!(query_text));
    out.insert("parsed".into(), parsed_json(&parsed));
    out.insert("match".into(), json!(match_mode));
    out.insert("relaxed".into(), json!(relaxed));
    out.insert("total".into(), json!(total));
    out.insert("total_complete".into(), json!(total_complete));
    out.insert("limit_applied".into(), json!(lim));
    out.insert("offset".into(), json!(off));
    out.insert("truncated".into(), json!(total > off + rows.len()));
    out.insert("rows".into(), Value::Array(rows));
    out.insert("index".into(), json!({"stamp": idx.stamp(), "rows": idx.len()}));
    if results.len() > total {
        out.insert("collapsed".into(), json!(results.len() - total));
    }
    let hit_rows: Vec<Map<String, Value>> = distinct
        .iter()
        .skip(off)
        .take(lim)
        .map(|(i, _)| idx.row(results[*i].row))
        .filter(|r| matches!(r.kind, "fact" | "staged"))
        .map(|r| {
            let mut m = Map::new();
            m.insert("kind".into(), json!(r.kind));
            m.insert("predicate".into(), or_null(r.predicate.as_deref()));
            m.insert("subject_entity".into(), or_null(r.subject_entity.as_deref()));
            m.insert("subject_surface".into(), or_null(r.subject_surface.as_deref()));
            m.insert("subject".into(), or_null(r.subject.as_deref()));
            m.insert("confirmed".into(), r.confirmed.map_or(Value::Null, |c| json!(c)));
            m
        })
        .collect();
    let groups = crate::retrieve::slot_groups(rt, &hit_rows, true, None, docs.as_ref(), 20)?;
    if !groups.is_empty() {
        out.insert("slot_values".into(), Value::Array(groups));
    }
    if let Some(n) = note {
        out.insert("note".into(), json!(n));
    }
    let mut out = Value::Object(out);
    if compact {
        crate::quotes::compact_tree(&mut out);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------------------------------
// commitments with server-side filters
// ---------------------------------------------------------------------------------------------------------------------

/// `ALSO_MAX`: folded rows listed on the row that stands for them.
const ALSO_MAX: usize = 20;
/// `COLLAPSE_MIN_TOKENS`: a text of fewer words is never folded.
const COLLAPSE_MIN_TOKENS: usize = 3;

/// `collapse_order(order, rows)` (SX-2): `order` (indexes in result order) -> `[(index, indexes of the rows it stands for)]`: a row whose
/// normalised text (`loose_key`, at least `COLLAPSE_MIN_TOKENS` words; a commitment with its due date; never a document row) equals that of
/// an earlier row in the order is folded into that row.
fn collapse_order(order: &[usize], rows: &[&IndexRow]) -> Vec<(usize, Vec<usize>)> {
    let mut first: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<(usize, Vec<usize>)> = Vec::new();
    for &i in order {
        let r = rows[i];
        let mut k = if r.kind == "document" {
            String::new()
        } else {
            r.text_key.get_or_init(|| loose_key(&r.text, false)).clone()
        };
        if !k.is_empty() && k.split_whitespace().count() >= COLLAPSE_MIN_TOKENS {
            if r.kind == "commitment" {
                k = format!("{k}|{}", r.due.as_str().unwrap_or(""));
            }
            if let Some(&pos) = first.get(&k) {
                out[pos].1.push(i);
                continue;
            }
            first.insert(k, out.len());
        }
        out.push((i, Vec::new()));
    }
    out
}

/// `(key, label)` of the group a commitment row belongs to.
fn group_key(row: &Map<String, Value>, by: &str, rt: &Retriever<'_>, doc_key: &str) -> (String, String) {
    let s = |k: &str| {
        row.get(k)
            .and_then(Value::as_str)
            .filter(|x| !x.is_empty())
            .map(str::to_string)
    };
    if by == "doc" {
        let title = rt
            .catalog
            .info(Some(doc_key))
            .get("doc_title")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .map(str::to_string);
        return (doc_key.to_string(), title.unwrap_or_else(|| doc_key.to_string()));
    }
    let (oe, os) = (s("owner_entity_id"), s("owner_surface"));
    let (se, ss) = (s("subject_entity_id"), s("subject_surface"));
    let (eid, surf) = if by == "owner" {
        (oe, os)
    } else {
        let eid = oe.clone().or(se);
        let surf = if oe.is_some() || os.is_some() { os } else { ss };
        (eid, surf)
    };
    if let Some(e) = eid {
        let label = rt
            .names
            .get(&e)
            .filter(|n| !n.is_empty())
            .cloned()
            .unwrap_or_else(|| e.clone());
        return (e, label);
    }
    if let Some(sf) = surf {
        return (format!("~{}", loose_key(&sf, false)), sf);
    }
    ("(none)".to_string(), "(none)".to_string())
}

/// Commitment records with server-side filters (all AND, all optional; `tks/search.py::commitments_query`).
/// Arguments: `text, kind, status, owner, subject, unresolved_owner, has_owner, due_after, due_before, overdue, has_due, as_of,
/// since, until, doc, doc_id, include_unconfirmed, include_weak, order (observed|due|relevance), group_by (doc|owner|entity),
/// with_rows, limit, offset, suggest, cursor, stated_by`.
pub fn commitments_query(rt: &Retriever<'_>, kw: &Value) -> Result<Value> {
    commitments_query_in(rt, None, kw)
}

/// One matching row of [`commitments_query_in`] before its result object is built: the fields the counts and the order read.
struct Cand {
    rec: String,
    due: Option<String>,
    observed: String,
    confirmed: bool,
    /// its row of the commitment read model
    at: usize,
    key: String,
}

/// The `relevance` / `due` / `observed` order of the matching rows ([`commitments_query_in`]).
fn sort_cands(cands: &mut [Cand], order: &str, tier: &HashMap<String, u8>, scores: &HashMap<String, i128>) {
    match order {
        "relevance" => cands.sort_by_cached_key_dyn(|c| {
            (
                tier.get(&c.rec).copied().unwrap_or(0),
                std::cmp::Reverse(scores.get(&c.rec).copied().unwrap_or(0)),
                c.rec.clone(),
            )
        }),
        "due" => {
            cands.sort_by_cached_key_dyn(|c| {
                (c.due.is_none(), c.due.clone().unwrap_or_default(), c.rec.clone())
            });
        }
        _ => cands.sort_by_cached_key_dyn(|c| {
            let neg: Vec<u32> = c.observed.chars().map(|ch| 0x0010_FFFF - ch as u32).collect();
            (neg, c.rec.clone())
        }),
    }
}

/// `text` of [`commitments_query_in`]: the quantised score and the tier (0 when every unit matched) of each commitment row the
/// query finds in the search index.
fn text_scores(
    rt: &Retriever<'_>,
    prebuilt: Option<&SearchIndex>,
    text: &str,
) -> Result<(HashMap<String, i128>, HashMap<String, u8>)> {
    let (mut scores, mut tier) = (HashMap::new(), HashMap::new());
    let idx = if let Some(p) = prebuilt {
        p
    } else {
        rt.search_index()?
    };
    let mut parsed = parse_query_folded(text, &|t| idx.corpus.live(t));
    expand_units(&mut parsed, rt);
    if !parsed.units.is_empty() {
        let n_units = parsed.units.len();
        for f in idx.corpus.run(&parsed, false).map_err(Error::from)? {
            let row = idx.row(f.row);
            if row.kind == "commitment" {
                scores.insert(row.id.clone(), f.score_q4);
                tier.insert(row.id.clone(), u8::from(f.hits.len() != n_units));
            }
        }
    }
    Ok((scores, tier))
}

/// `group_by` of [`commitments_query_in`]: the groups of the matching rows (`full`: a row's result object), largest first.
fn group_cands(
    rt: &Retriever<'_>,
    by: &str,
    cands: &[Cand],
    full: &dyn Fn(&Cand) -> Map<String, Value>,
) -> Vec<Value> {
    struct G {
        label: String,
        count: usize,
        confirmed: usize,
        unconfirmed: usize,
        by_status: BTreeMap<String, usize>,
        by_kind: BTreeMap<String, usize>,
        due_min: Option<String>,
        due_max: Option<String>,
        rec_ids: Vec<String>,
    }
    let rec_of = |r: &Map<String, Value>| r["rec_id"].as_str().unwrap_or("").to_string();
    let mut acc: BTreeMap<String, G> = BTreeMap::new();
    for c in cands {
        let x = &full(c);
        let key = &c.key;
        let (k, label) = group_key(x, by, rt, key);
        let g = acc.entry(k).or_insert_with(|| G {
            label,
            count: 0,
            confirmed: 0,
            unconfirmed: 0,
            by_status: BTreeMap::new(),
            by_kind: BTreeMap::new(),
            due_min: None,
            due_max: None,
            rec_ids: Vec::new(),
        });
        g.count += 1;
        if x["confirmed"] == json!(true) {
            g.confirmed += 1;
        } else {
            g.unconfirmed += 1;
        }
        *g.by_status.entry(py_opt(x["status"].as_str())).or_insert(0) += 1;
        *g.by_kind.entry(py_opt(x["kind"].as_str())).or_insert(0) += 1;
        if let Some(d) = x["due"].as_str().filter(|d| !d.is_empty()) {
            if g.due_min.as_deref().is_none_or(|m| d < m) {
                g.due_min = Some(d.to_string());
            }
            if g.due_max.as_deref().is_none_or(|m| d > m) {
                g.due_max = Some(d.to_string());
            }
        }
        if g.rec_ids.len() < 20 {
            g.rec_ids.push(rec_of(x));
        }
    }
    let mut list: Vec<(String, G)> = acc.into_iter().collect();
    list.sort_by_dyn(|(ka, a), (kb, b)| b.count.cmp(&a.count).then_with(|| ka.cmp(kb)));
    list.into_iter()
            .take(MAX_LIMIT)
            .map(|(k, g)| {
                json!({
                    "key": k, "label": g.label, "count": g.count, "confirmed": g.confirmed, "unconfirmed": g.unconfirmed,
                    "by_status": g.by_status, "by_kind": g.by_kind, "due_min": g.due_min, "due_max": g.due_max, "rec_ids": g.rec_ids,
                })
            })
            .collect()
}

/// [`commitments_query`] against a prebuilt search index (used for `text`; built on demand when `None`).
#[allow(clippy::too_many_lines)]
pub fn commitments_query_in(rt: &Retriever<'_>, prebuilt: Option<&SearchIndex>, kw: &Value) -> Result<Value> {
    let empty = Map::new();
    let a = kw.as_object().unwrap_or(&empty);
    known_args(
        a,
        &[
            "text",
            "kind",
            "status",
            "owner",
            "subject",
            "unresolved_owner",
            "has_owner",
            "due_after",
            "due_before",
            "overdue",
            "has_due",
            "as_of",
            "since",
            "until",
            "doc",
            "doc_id",
            "include_unconfirmed",
            "include_weak",
            "order",
            "group_by",
            "with_rows",
            "limit",
            "offset",
            "suggest",
            "cursor",
            "stated_by",
            "compact",
            "include_history",
            "for_person",
            "_all_rows",
        ],
    )?;
    let compact = arg_bool(a, "compact")?.unwrap_or(false);
    if arg_bool(a, "include_history")?.unwrap_or(false) {
        rt.include_history.set(true);
    }
    // `doc = doc or doc_id`: the first truthy of the two (a string, or a list of ids / title words)
    let doc = [arg(a, "doc"), arg(a, "doc_id")]
        .into_iter()
        .find(|v| tks_core::pyval::truthy(v))
        .cloned()
        .unwrap_or(Value::Null);
    let cursor = cursor_offset(a)?;
    let offset_v = cursor.map_or_else(|| arg(a, "offset").clone(), |o| json!(o));
    let kinds = args::as_set(
        "kind",
        arg(a, "kind"),
        Some(&allowed_of(&[
            "action",
            "blocker",
            "decision",
            "event",
            "milestone",
            "risk",
        ])),
    )?;
    let statuses = args::as_set("status", arg(a, "status"), Some(&allowed_of(&RECORD_STATUSES)))?;
    let due_after = args::check_date("due_after", arg(a, "due_after"))?;
    let due_before = args::check_date("due_before", arg(a, "due_before"))?;
    let since = args::check_date("since", arg(a, "since"))?;
    let until = args::check_date("until", arg(a, "until"))?;
    let as_of = args::check_date("as_of", arg(a, "as_of"))?;
    let overdue = arg_bool(a, "overdue")?.unwrap_or(false);
    if overdue && as_of.is_none() {
        return Err(bad(
            "overdue needs as_of (the date to be late against; the clock is never read)",
        ));
    }
    let group_by = arg_str(a, "group_by")?;
    if group_by
        .as_deref()
        .is_some_and(|g| !matches!(g, "doc" | "owner" | "entity"))
    {
        return Err(bad("group_by must be one of ['doc', 'owner', 'entity']"));
    }
    let order = arg_str(a, "order")?;
    if order
        .as_deref()
        .is_some_and(|o| !matches!(o, "observed" | "due" | "relevance"))
    {
        return Err(bad("order must be observed, due or relevance"));
    }
    // `_all_rows` (in-process callers only; the dispatcher refuses unknown keys): every matching row on one page, the concatenation of
    // the 200-row pages `tks.my_asks` reads, computed once instead of once per page
    let all_rows = arg_bool(a, "_all_rows")?.unwrap_or(false);
    let lim = if all_rows {
        args::check_limit(arg(a, "limit"), 50)?;
        usize::MAX
    } else {
        usize::try_from(args::check_limit(arg(a, "limit"), 50)?).unwrap_or(usize::MAX)
    };
    let off = usize_of(args::check_offset(&offset_v)?);
    let with_rows = arg_bool(a, "with_rows")?.unwrap_or(group_by.is_none());
    let weak = arg_bool(a, "include_weak")?.unwrap_or(false);
    let include_unconfirmed = arg_bool(a, "include_unconfirmed")?.unwrap_or(true);
    let suggest = arg_bool(a, "suggest")?.unwrap_or(true);
    let has_owner = arg_bool(a, "has_owner")?;
    let unresolved_owner = arg_bool(a, "unresolved_owner")?;
    let has_due = arg_bool(a, "has_due")?;
    if !rt.store.has_table("commitments")? {
        // D30: the default order of the answer with rows (relevance for a text query)
        let default_order = if arg_str(a, "text")?.is_some_and(|t| !t.is_empty()) {
            "relevance"
        } else {
            "observed"
        };
        return Ok(json!({
            "commitments": [], "groups": if group_by.is_some() { json!([]) } else { Value::Null }, "total": 0,
            "limit_applied": lim, "offset": off, "truncated": false, "counts": {"confirmed": 0, "unconfirmed": 0},
            "next_cursor": Value::Null, "order": order.unwrap_or_else(|| default_order.into()),
        }));
    }
    let cat = &rt.catalog;
    let docs = cat.resolve_spec(&doc)?;
    let owner = arg_str(a, "owner")?.filter(|o| !o.is_empty());
    let owner_ok = owner.as_deref().map(|o| owner_matcher(rt, o, weak));
    let stated = arg_str(a, "stated_by")?.filter(|o| !o.is_empty());
    let stated_ok = stated.as_deref().map(|o| stated_by_matcher(rt, o, weak));
    // `for_` (JSON `for_person`): the records a person has to act on: `owner` matches, OR the record is an ask addressed to them as
    // the reader (`addressee`, tks.addressee: only the workspace owner is ever an addressee)
    let for_person = arg_str(a, "for_person")?.filter(|o| !o.is_empty());
    let for_owner = for_person.as_deref().map(|o| owner_matcher(rt, o, weak));
    let for_ids: BTreeSet<String> = for_person
        .as_deref()
        .map(|o| {
            rt.resolve(o, true, weak)
                .into_iter()
                .map(|t| t.entity_id)
                .collect()
        })
        .unwrap_or_default();
    let subject = arg_str(a, "subject")?.filter(|o| !o.is_empty());
    let subj_targets = subject.as_deref().map(|s| rt.resolve(s, true, weak));
    let query_text = arg_str(a, "text")?.filter(|t| !t.is_empty());
    let (scores, tier) = match &query_text {
        Some(t) => text_scores(rt, prebuilt, t)?,
        None => (HashMap::new(), HashMap::new()),
    };
    let mut cands: Vec<Cand> = Vec::new();
    // every row of the commitment read model, each filter checked on its typed cells; the map of a row is built only for a hook that
    // takes one (a correction's flags, an addressee) and for the rows the answer shows
    let ct = rt.commitments()?;
    for i in 0..ct.len() {
        let rec = ct.rec_id(i);
        if query_text.is_some() && !scores.contains_key(rec) {
            continue;
        }
        if kinds
            .as_ref()
            .is_some_and(|k| !k.contains(ct.s(i, Col::Kind).unwrap_or("")))
        {
            continue;
        }
        if statuses
            .as_ref()
            .is_some_and(|k| !k.contains(ct.s(i, Col::Status).unwrap_or("")))
        {
            continue;
        }
        let key = doccat::doc_key(ct.s(i, Col::SourceDoc));
        if docs.as_ref().is_some_and(|d| !d.contains(&key)) {
            continue;
        }
        if rt.hidden_commitment(&ct, i) {
            continue;
        }
        let obs = date10(ct.s(i, Col::ObservedAt)).unwrap_or_default();
        if as_of
            .as_deref()
            .is_some_and(|x| !obs.is_empty() && obs.as_str() > x)
        {
            continue;
        }
        // WP3-1: `since` / `until` on the record's day (as `facts.search`), `as_of` above on the observation
        if since.is_some() || until.is_some() {
            let day = tks_dates::record_day(ct.s(i, Col::StatedAt), Some(obs.as_str())).unwrap_or_default();
            if since
                .as_deref()
                .is_some_and(|s| day.is_empty() || day.as_str() < s)
                || until
                    .as_deref()
                    .is_some_and(|u| day.is_empty() || day.as_str() > u)
            {
                continue;
            }
        }
        let (osurf, oe) = (ct.t(i, Col::OwnerSurface), ct.t(i, Col::OwnerEntityId));
        if has_owner.is_some_and(|h| (osurf.is_some() || oe.is_some()) != h) {
            continue;
        }
        if unresolved_owner.is_some_and(|u| (osurf.is_some() && oe.is_none()) != u) {
            continue;
        }
        if owner_ok.as_ref().is_some_and(|ok| !ok(oe, osurf)) {
            continue;
        }
        if stated_ok.as_ref().is_some_and(|ok| !ok(ct.s(i, Col::StatedBy))) {
            continue;
        }
        if for_owner.as_ref().is_some_and(|ok| !ok(oe, osurf))
            && !rt
                .addressees()
                .of(ct.row(i))
                .is_some_and(|x| for_ids.contains(&x))
        {
            continue;
        }
        if let (Some(targets), Some(subj)) = (&subj_targets, &subject) {
            let (se, ss) = (ct.t(i, Col::SubjectEntityId), ct.t(i, Col::SubjectSurface));
            let project = ct.t(i, Col::ProjectEntityId);
            // the record's project counts as its subject (XF-1)
            if rt.match_endpoint(se, ss, None, targets, subj, weak).is_none()
                && !project.is_some_and(|p| {
                    rt.match_endpoint(Some(p), None, None, targets, subj, weak)
                        .is_some()
                })
            {
                continue;
            }
        }
        let due = ct.t(i, Col::Due);
        if has_due.is_some_and(|h| due.is_some() != h) {
            continue;
        }
        if (due_after.is_some() || due_before.is_some())
            && !args::overlaps_window(
                due,
                ct.s(i, Col::DueEnd),
                due_after.as_deref(),
                due_before.as_deref(),
            )
        {
            continue;
        }
        if overdue
            && !args::is_overdue(
                ct.s(i, Col::Status),
                due,
                ct.s(i, Col::DueEnd),
                as_of.as_deref().unwrap_or(""),
            )
        {
            continue;
        }
        // the full row object is built for the rows the answer shows (the page, or every row for the groups); the counts and the
        // order need only these fields, which are the values the full row carries
        let confirmed = confirmed_at(rt, &ct, i);
        if !confirmed && !include_unconfirmed {
            continue;
        }
        cands.push(Cand {
            rec: rec.to_string(),
            due: due.map(str::to_string),
            observed: ct.s(i, Col::ObservedAt).unwrap_or("").to_string(),
            confirmed,
            at: i,
            key,
        });
    }
    let full = |c: &Cand| -> Map<String, Value> {
        let mut row = commitment_row(rt, ct.row(c.at));
        row.extend(cat.info(Some(&c.key)));
        if query_text.is_some() {
            row.insert("score".into(), score_json(scores[&c.rec]));
        }
        if all_rows {
            // QF-5 (RB2-4): the in-process reader (`tks.my_asks`) gets the row's stored flags (`_flags`; `flags` are the document's, RAS-4), so its "every copy stale / duplicate"
            // test can fire; the wire answer never carries them
            row.insert(
                "_flags".into(),
                ct.t(c.at, Col::Flags).map_or(Value::Null, |f| json!(f)),
            );
            if let Some(b) = rt.addressees().said_by_reader(ct.row(c.at)) {
                row.insert("_by_reader".into(), json!(b));
            }
        }
        row
    };
    rt.check()?;
    let use_order = order.unwrap_or_else(|| {
        if query_text.is_some() {
            "relevance"
        } else {
            "observed"
        }
        .to_string()
    });
    sort_cands(&mut cands, &use_order, &tier, &scores);
    let total = cands.len();
    let confirmed = cands.iter().filter(|c| c.confirmed).count();
    let counts = json!({"confirmed": confirmed, "unconfirmed": total - confirmed});
    let groups = group_by.as_deref().map(|by| group_cands(rt, by, &cands, &full));
    let mut page: Vec<Map<String, Value>> = if with_rows {
        cands.iter().skip(off).take(lim).map(&full).collect()
    } else {
        Vec::new()
    };
    if suggest {
        attach_suggestions(rt, &mut page);
    }
    for x in &mut page {
        x.shift_remove("_unresolved_surfaces");
    }
    let more = with_rows && total > off + page.len();
    let mut out = json!({
        "commitments": page, "groups": groups, "total": total, "limit_applied": lim, "offset": off, "truncated": more,
        "next_cursor": if more { json!(format!("o{}", off + page.len())) } else { Value::Null }, "counts": counts, "order": use_order,
    });
    if compact {
        crate::quotes::compact_tree(&mut out);
    }
    Ok(out)
}

/// `OPEN_STATUSES` is re-exported for callers that print overdue marks.
pub const OPEN: [&str; 4] = OPEN_STATUSES;

#[cfg(test)]
mod tests {
    use super::*;
    use tks_store::{CommitmentRow, OpenMode, SqliteStore};

    /// A corpus of three documents, two entities, two facts, one staged fact and four commitments.
    struct Fixture {
        store: SqliteStore,
        dir: tempfile::TempDir,
    }

    fn fact(subject: &str, object: &str, quote: &str, doc: &str, at: &str) -> Value {
        json!({"subject": subject, "predicate": "owns", "object": object, "object_entity_id": object, "valid_from": at,
            "observed_at": at, "ingested_at": "2026-12-09T00:00:00Z", "assertion_mode": "FORWARD_DECISION",
            "time_resolution": "EXPLICIT_DATE", "source_fidelity": "STT_SUMMARY", "source_doc": doc, "source_spans": [quote],
            "extractor_ver": "t", "qualifiers": {}})
    }

    #[allow(clippy::too_many_arguments)]
    fn commitment(
        id: &str,
        text: &str,
        owner: (Option<&str>, Option<&str>),
        due: Option<&str>,
        status: &str,
        doc: &str,
        at: &str,
    ) -> CommitmentRow {
        CommitmentRow {
            rec_id: id.into(),
            kind: "action".into(),
            text: text.into(),
            owner_surface: owner.0.map(Into::into),
            owner_entity_id: owner.1.map(Into::into),
            subject_surface: None,
            subject_entity_id: None,
            due: due.map(Into::into),
            due_raw: due.map(Into::into),
            status: status.into(),
            source_doc: doc.into(),
            observed_at: json!(at),
            quote: text.into(),
            extractor_ver: "t".into(),
            due_basis: None,
            due_confidence: None,
            due_end: None,
        }
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let docs = dir.path().join("docs");
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::write(
            docs.join("d1.md"),
            "Subject: Sync Engine Kick Off\nSource: meeting-summary\n\nbody",
        )
        .unwrap();
        std::fs::write(docs.join("d2.md"), "# Budget review\n\ntext").unwrap();
        std::fs::write(docs.join("d3.md"), "Weekly status\n").unwrap();
        std::fs::write(
            dir.path().join("manifest.json"),
            r#"{"d1.md": {"file": "d1.md", "type": "STT_SUMMARY", "date": "2026-11-10", "age": "recent"},
                "d2": {"file": "d2.md", "type": "EMAIL", "date": "2026-11-20", "flags": ["possible_hr", "sensitive"]},
                "d3": {"file": "d3.md", "type": "STT_SUMMARY", "date": "2026-10-01", "age": "old"}}"#,
        )
        .unwrap();
        let store = SqliteStore::open(":memory:", OpenMode::ReadWrite, "2026-12-09T00:00:00Z").unwrap();
        store
            .add_entity("priya", "Person", "Priya Sharma", &["Priya".to_string()])
            .unwrap();
        store
            .add_entity("sync-engine", "Service", "Sync Engine", &["SyncEng".to_string()])
            .unwrap();
        store.ensure_commitments().unwrap();
        store
            .ingest_fact(&fact(
                "priya",
                "sync-engine",
                "Priya owns the sync engine.",
                "d1",
                "2026-11-10",
            ))
            .unwrap();
        store
            .ingest_fact(&fact(
                "priya",
                "sync-engine",
                "Budget approved by Priya.",
                "d2",
                "2026-11-20",
            ))
            .unwrap();
        for c in [
            commitment(
                "c1",
                "Priya ships the sync engine budget",
                (Some("Priya"), Some("priya")),
                Some("2026-11-30"),
                "open",
                "d1",
                "2026-11-10",
            ),
            commitment(
                "c2",
                "Write the status report",
                (Some("Zed Unknown"), None),
                Some("2026-10-15"),
                "open",
                "d3",
                "2026-10-01",
            ),
            commitment(
                "c3",
                "Close the budget review",
                (Some("Priya"), Some("priya")),
                None,
                "done",
                "d2",
                "2026-11-20",
            ),
            commitment(
                "c4",
                "Plan the launch",
                (None, None),
                Some("2027-01-15"),
                "planned",
                "d2",
                "2026-11-21",
            ),
        ] {
            store.insert_commitment(&c).unwrap();
        }
        store
            .execute(
                "UPDATE commitments SET stated_by='Priya Sharma', stated_at='2026-11-09' WHERE rec_id='c1'",
                &[],
            )
            .unwrap();
        Fixture { store, dir }
    }

    fn ids(v: &Value, key: &str, id: &str) -> Vec<String> {
        v[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r[id].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn documents_have_titles_dates_counts_and_page() {
        let f = fixture();
        let cat = DocCatalog::new(&f.store, Some(f.dir.path())).unwrap();
        let all = documents_list(&cat, &json!({})).unwrap();
        // newest first
        assert_eq!(ids(&all, "items", "doc_id"), ["d2", "d1", "d3"]);
        let d1 = &all["items"][1];
        assert_eq!(d1["title"], "Sync Engine Kick Off");
        assert_eq!(d1["source_type"], "meeting-summary");
        assert_eq!(d1["counts"], json!({"facts": 1, "staged": 0, "commitments": 1}));
        assert_eq!(d1["date_basis"], "date");
        assert_eq!(all["items"][0]["title"], "Budget review");
        // HR-0: the manifest's possible_hr is read and dropped; the other flag stays
        assert_eq!(all["items"][0]["possible_hr"], false);
        assert_eq!(all["items"][0]["flags"], json!(["sensitive"]));
        assert_eq!(all["items"][2]["title"], "Weekly status");
        let page = documents_list(&cat, &json!({"limit": 2})).unwrap();
        assert_eq!(page["truncated"], true);
        assert_eq!(page["next_cursor"], "o2");
        let next = documents_list(&cat, &json!({"limit": 2, "cursor": "o2"})).unwrap();
        assert_eq!(ids(&next, "items", "doc_id"), ["d3"]);
        assert_eq!(next["next_cursor"], Value::Null);
        let kick = documents_list(&cat, &json!({"title": "kickoff"})).unwrap();
        assert_eq!(ids(&kick, "items", "doc_id"), ["d1"]);
        let typed = documents_list(&cat, &json!({"kind": "email", "date_from": "2026-11-01"})).unwrap();
        assert_eq!(ids(&typed, "items", "doc_id"), ["d2"]);
        let hr = documents_list(&cat, &json!({"possible_hr": false})).unwrap();
        assert_eq!(ids(&hr, "items", "doc_id"), ["d2", "d1", "d3"]);
    }

    #[test]
    fn rows_of_a_flagged_document_carry_its_flags() {
        // RAS-4: every commitment row of the flagged document says so, other rows carry no `flags`; mark_doc_flags marks any row
        // of an answer that names the document, also one listed under a document entry. HR-0: its `possible_hr` is never shown
        let f = fixture();
        let prov = Provenance::default();
        let rt = Retriever::new(&f.store, Some(f.dir.path()), &prov).unwrap();
        let r = commitments_query(&rt, &json!({"limit": 50})).unwrap();
        let rows = r["commitments"].as_array().unwrap();
        assert!(rows.len() >= 4, "{r}");
        for row in rows {
            let hr = row["source_doc"] == "d2";
            assert_eq!(row.get("flags").is_some(), hr, "{row}");
            if hr {
                assert_eq!(row["flags"], json!(["sensitive"]));
            }
        }
        assert_eq!(doc_flags(&rt, Some("d2")), ["sensitive"]);
        assert!(doc_flags(&rt, Some("d1")).is_empty() && doc_flags(&rt, None).is_empty());
        let mut v = json!({"documents": [{"doc_id": "d2", "records": [{"rec_id": "x"}], "values": [{"fact_id": "f", "flags": ["unconfirmed"]}]},
                                         {"doc_id": "d1", "records": [{"rec_id": "y"}]}],
                           "values": [{"source_doc": "d2", "value": 1}]});
        mark_doc_flags(&rt, &mut v);
        assert_eq!(v["documents"][0]["flags"], json!(["sensitive"]));
        assert_eq!(v["documents"][0]["records"][0]["flags"], json!(["sensitive"]));
        assert_eq!(
            v["documents"][0]["values"][0]["flags"],
            json!(["sensitive", "unconfirmed"])
        );
        assert!(v["documents"][1]["records"][0].get("flags").is_none());
        assert_eq!(v["values"][0]["flags"], json!(["sensitive"]));
    }

    #[test]
    fn documents_refuse_a_bad_argument_with_invalid_request() {
        let f = fixture();
        let cat = DocCatalog::new(&f.store, Some(f.dir.path())).unwrap();
        for bad in [
            json!({"date_from": "2026-02-30"}),
            json!({"limit": 0}),
            json!({"cursor": "x1"}),
            json!({"bogus": 1}),
        ] {
            assert_eq!(
                documents_list(&cat, &bad).unwrap_err().code,
                ErrorCode::InvalidRequest,
                "{bad}"
            );
        }
    }

    #[test]
    fn search_ranks_complete_rows_first_and_expands_the_registry() {
        let f = fixture();
        let prov = Provenance::default();
        let rt = Retriever::new(&f.store, Some(f.dir.path()), &prov).unwrap();
        let r = search(&rt, "sync engine", &json!({})).unwrap();
        assert_eq!(r["parsed"]["units"][0]["text"], "sync engine");
        assert!(r["total"].as_u64().unwrap() >= 4, "{r}");
        // every row of the first page names the engine in a field or through the registry
        let kinds = ids(&r, "rows", "kind");
        assert!(kinds.contains(&"document".to_string()) && kinds.contains(&"fact".to_string()));
        assert!(
            r["rows"]
                .as_array()
                .unwrap()
                .iter()
                .all(|x| x["complete"] == true)
        );
        // an alias finds the same rows through the registry
        let alias = search(&rt, "SyncEng", &json!({"kind": "fact"})).unwrap();
        assert_eq!(alias["total"], 2);
        assert_eq!(alias["rows"][0]["matched"]["via_registry"], json!(["SyncEng"]));
        // an exclusion drops rows, a stop-word query has a note
        let ex = search(&rt, "budget -priya", &json!({})).unwrap();
        assert!(
            ex["rows"]
                .as_array()
                .unwrap()
                .iter()
                .all(|x| x["id"] != "c1" && x["id"] != "c3")
        );
        let none = search(&rt, "the of", &json!({})).unwrap();
        assert_eq!(none["total"], 0);
        assert!(none["note"].as_str().unwrap().starts_with("no searchable terms"));
    }

    #[test]
    fn search_filters_and_scores_are_stable() {
        let f = fixture();
        let prov = Provenance::default();
        let rt = Retriever::new(&f.store, Some(f.dir.path()), &prov).unwrap();
        let idx = build_index(&rt).unwrap();
        assert_eq!(idx.len(), 2 + 4 + 3);
        let a = search_in(&rt, &idx, "budget", &json!({"kind": ["commitment"]})).unwrap();
        let b = search_in(&rt, &idx, "budget", &json!({"kind": "commitment"})).unwrap();
        assert_eq!(a, b);
        // c4 has no `budget` of its own: the title of its document ("Budget review") is a context field
        assert_eq!(ids(&a, "rows", "id"), ["c3", "c4", "c1"]);
        assert!(a["rows"][0]["score"].as_f64().unwrap() >= a["rows"][1]["score"].as_f64().unwrap());
        let unconf = search_in(&rt, &idx, "status report", &json!({"unconfirmed": true})).unwrap();
        assert_eq!(ids(&unconf, "rows", "id"), ["c2"]);
        assert_eq!(unconf["rows"][0]["flags"], json!(["stale", "unconfirmed"]));
        let owner = search_in(&rt, &idx, "budget", &json!({"owner": "Priya Sharma"})).unwrap();
        assert!(
            ids(&owner, "rows", "kind")
                .iter()
                .all(|k| k == "commitment" || k == "fact")
        );
        let doc = search_in(&rt, &idx, "budget", &json!({"doc": "d2"})).unwrap();
        assert!(ids(&doc, "rows", "id").iter().all(|i| i != "c1"));
        // HR-0 / D30: `possible_hr` is a plain flag, accepted and ignored (the manifest of d2 still names it)
        let hr = search_in(&rt, &idx, "budget", &json!({"possible_hr": true})).unwrap();
        let plain = search_in(&rt, &idx, "budget", &json!({})).unwrap();
        assert_eq!(hr["rows"], plain["rows"], "{hr}");
        let stated = search_in(&rt, &idx, "budget", &json!({"stated_by": "Priya"})).unwrap();
        assert_eq!(ids(&stated, "rows", "id"), ["c1"]);
        let paged = search_in(&rt, &idx, "budget", &json!({"limit": 1, "offset": 1})).unwrap();
        assert_eq!(paged["truncated"], true);
        assert_eq!(paged["rows"].as_array().unwrap().len(), 1);
        for bad in [
            json!({"kind": "nope"}),
            json!({"match": "some"}),
            json!({"since": "x"}),
            json!({"limit": 0}),
        ] {
            assert_eq!(
                search_in(&rt, &idx, "budget", &bad).unwrap_err().code,
                ErrorCode::InvalidRequest,
                "{bad}"
            );
        }
    }

    #[test]
    fn commitments_filter_group_and_page() {
        let f = fixture();
        let prov = Provenance::default();
        let rt = Retriever::new(&f.store, Some(f.dir.path()), &prov).unwrap();
        let q = |kw: Value| commitments_query(&rt, &kw).unwrap();
        let all = q(json!({}));
        assert_eq!(all["total"], 4);
        // newest observed first, rec_id breaks ties
        assert_eq!(ids(&all, "commitments", "rec_id"), ["c4", "c3", "c1", "c2"]);
        assert_eq!(all["counts"], json!({"confirmed": 3, "unconfirmed": 1}));
        let c2 = &all["commitments"][3];
        assert_eq!(c2["owner_confirmed"], false);
        assert_eq!(c2["unresolved_endpoints"], json!(["owner"]));
        assert!(c2["owner_suggestion"].is_null() || c2["owner_suggestion"]["entity_id"].is_string());
        assert_eq!(c2["doc_title"], "Weekly status");
        assert_eq!(
            ids(&q(json!({"order": "due"})), "commitments", "rec_id"),
            ["c2", "c1", "c4", "c3"]
        );
        assert_eq!(
            ids(&q(json!({"owner": "priya"})), "commitments", "rec_id"),
            ["c3", "c1"]
        );
        assert_eq!(
            ids(
                &q(json!({"status": "open", "unresolved_owner": true})),
                "commitments",
                "rec_id"
            ),
            ["c2"]
        );
        assert_eq!(
            ids(
                &q(json!({"overdue": true, "as_of": "2026-12-01"})),
                "commitments",
                "rec_id"
            ),
            ["c1", "c2"]
        );
        assert_eq!(
            ids(
                &q(json!({"due_after": "2026-11-01", "due_before": "2026-12-31"})),
                "commitments",
                "rec_id"
            ),
            ["c1"]
        );
        assert_eq!(
            ids(
                &q(json!({"has_due": true, "include_unconfirmed": false})),
                "commitments",
                "rec_id"
            ),
            ["c4", "c1"]
        );
        assert_eq!(
            ids(&q(json!({"stated_by": "Priya Sharma"})), "commitments", "rec_id"),
            ["c1"]
        );
        assert_eq!(
            ids(&q(json!({"text": "budget"})), "commitments", "rec_id").len(),
            3
        );
        assert_eq!(q(json!({"text": "budget"}))["order"], "relevance");
        let g = q(json!({"group_by": "owner"}));
        assert_eq!(g["commitments"], json!([]));
        assert_eq!(g["groups"][0]["key"], "priya");
        assert_eq!(g["groups"][0]["label"], "Priya Sharma");
        assert_eq!(g["groups"][0]["count"], 2);
        assert_eq!(g["groups"][1]["key"], "(none)");
        assert!(
            g["groups"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| x["key"] == "~zed unknown")
        );
        let by_doc = q(json!({"group_by": "doc", "with_rows": true, "limit": 1}));
        assert_eq!(by_doc["groups"][0]["key"], "d2");
        assert_eq!(by_doc["truncated"], true);
        assert_eq!(by_doc["next_cursor"], "o1");
        let page = q(json!({"limit": 3, "cursor": "o3"}));
        assert_eq!(ids(&page, "commitments", "rec_id"), ["c2"]);
        for bad in [
            json!({"overdue": true}),
            json!({"kind": "x"}),
            json!({"group_by": "x"}),
            json!({"order": "x"}),
            json!({"cursor": "3"}),
        ] {
            assert_eq!(
                commitments_query(&rt, &bad).unwrap_err().code,
                ErrorCode::InvalidRequest,
                "{bad}"
            );
        }
    }

    #[test]
    fn table_versions_ignore_queue_writes_and_see_every_read_table_write() {
        let store = SqliteStore::open(":memory:", OpenMode::ReadWrite, "2026-12-09T00:00:00Z").unwrap();
        let user_tables = |s: &SqliteStore| {
            s.query(
                "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
                &[],
            )
            .unwrap()
            .len()
        };
        let n0 = user_tables(&store);
        assert!(
            table_versions(&store).is_none(),
            "no counters yet: the change token decides"
        );
        ensure_table_versions(&store).unwrap();
        ensure_table_versions(&store).unwrap();
        assert_eq!(user_tables(&store), n0, "the counters add no user table");
        let t0 = read_token(&store).unwrap();
        assert!(t0.starts_with("tv:"));
        store
            .execute(
                "INSERT INTO idempotency_keys(idempotency_key, operation, request_sha256, result, created_at) VALUES ('k1','op','x','{}','t')",
                &[],
            )
            .unwrap();
        assert_eq!(
            read_token(&store).unwrap(),
            t0,
            "a queue write invalidates nothing"
        );
        store
            .execute(
                "INSERT INTO events(kind, claim_key, reason, created_at) VALUES ('JUNK', 'c1', 'r', 't')",
                &[],
            )
            .unwrap();
        let t1 = read_token(&store).unwrap();
        assert_ne!(t1, t0);
        store
            .execute("UPDATE events SET reason='r2' WHERE claim_key='c1'", &[])
            .unwrap();
        let t2 = read_token(&store).unwrap();
        assert_ne!(t2, t1, "an in-place UPDATE moves the counter");
        store.execute("DELETE FROM events", &[]).unwrap();
        assert_ne!(read_token(&store).unwrap(), t2);
        // a table without its triggers: back to the change token
        store
            .execute_batch("CREATE TABLE extra_read_table (x TEXT)")
            .unwrap();
        assert!(table_versions(&store).is_none());
        ensure_table_versions(&store).unwrap();
        assert!(table_versions(&store).is_some());
        // a full ANALYZE drops the counter rows: back to the change token, then a new epoch
        let before = read_token(&store).unwrap();
        store.execute_batch("ANALYZE").unwrap();
        assert!(table_versions(&store).is_none());
        ensure_table_versions(&store).unwrap();
        let after = read_token(&store).unwrap();
        assert_ne!(after, before, "a reinstall is a new epoch");
    }

    #[test]
    fn a_store_without_a_commitments_table_gives_an_empty_answer() {
        let store = SqliteStore::open(":memory:", OpenMode::ReadWrite, "2026-12-09T00:00:00Z").unwrap();
        store.execute("DROP TABLE IF EXISTS commitments", &[]).unwrap();
        let prov = Provenance::default();
        let rt = Retriever::new(&store, None, &prov).unwrap();
        let r = commitments_query(&rt, &json!({"group_by": "doc"})).unwrap();
        assert_eq!(r["total"], 0);
        assert_eq!(r["groups"], json!([]));
        assert_eq!(r["order"], "observed");
        let s = search(&rt, "anything", &json!({})).unwrap();
        assert_eq!(s["total"], 0);
        assert_eq!(reindex(&rt).unwrap()["rows"], 0);
    }

    #[test]
    fn the_stamp_changes_with_the_rows_and_not_with_a_second_build() {
        let f = fixture();
        let prov = Provenance::default();
        let rt = Retriever::new(&f.store, Some(f.dir.path()), &prov).unwrap();
        let a = build_index(&rt).unwrap();
        let b = build_index(&rt).unwrap();
        assert_eq!(a.stamp(), b.stamp());
        assert_eq!(a.stamp().len(), 16);
        f.store
            .insert_commitment(&commitment(
                "c9",
                "new",
                (None, None),
                None,
                "open",
                "d1",
                "2026-11-10",
            ))
            .unwrap();
        let rt2 = Retriever::new(&f.store, Some(f.dir.path()), &prov).unwrap();
        assert_ne!(build_index(&rt2).unwrap().stamp(), a.stamp());
    }

    #[test]
    fn the_retriever_cache_follows_every_change() {
        let f = fixture();
        let prov = Provenance::default();
        let shared =
            |a: &Retriever<'_>, b: &Retriever<'_>| std::ptr::eq(&raw const *a.data, &raw const *b.data);
        let rt1 = Retriever::new(&f.store, Some(f.dir.path()), &prov).unwrap();
        let rt2 = Retriever::new(&f.store, Some(f.dir.path()), &prov).unwrap();
        assert!(shared(&rt1, &rt2), "an unchanged database reuses the data");
        assert!(rt1.resolve("Zed Unknown", false, false).is_empty());
        // a write through this connection
        f.store.add_entity("zed", "Person", "Zed Unknown", &[]).unwrap();
        let rt3 = Retriever::new(&f.store, Some(f.dir.path()), &prov).unwrap();
        assert!(!shared(&rt2, &rt3));
        assert_eq!(rt3.resolve("Zed Unknown", false, false)[0].entity_id, "zed");
        // the search index follows too
        let s = search(&rt3, "Zed", &json!({})).unwrap();
        let again = search(
            &Retriever::new(&f.store, Some(f.dir.path()), &prov).unwrap(),
            "Zed",
            &json!({}),
        )
        .unwrap();
        assert_eq!(s, again);
        f.store.add_alias("zed", "Zeddy").unwrap();
        let rt4 = Retriever::new(&f.store, Some(f.dir.path()), &prov).unwrap();
        assert_eq!(rt4.resolve("Zeddy", false, false)[0].entity_id, "zed");
        // the manifest is part of the key
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(f.dir.path().join("manifest.json"), "{}").unwrap();
        let rt5 = Retriever::new(&f.store, Some(f.dir.path()), &prov).unwrap();
        assert!(!shared(&rt4, &rt5));
        assert!(rt5.catalog.entries.is_empty(), "the new manifest is read");
        assert!(!rt4.catalog.entries.is_empty());
        // the include_history flag of one call never leaks into the next
        rt5.include_history.set(true);
        let rt6 = Retriever::new(&f.store, Some(f.dir.path()), &prov).unwrap();
        assert!(!rt6.include_history.get());
        // another database at the same path (":memory:") never matches: the token names the connection
        let other = SqliteStore::open(":memory:", OpenMode::ReadWrite, "2026-12-09T00:00:00Z").unwrap();
        let rt7 = Retriever::new(&other, Some(f.dir.path()), &prov).unwrap();
        assert!(rt7.names.is_empty());
    }

    #[test]
    fn a_commit_by_another_connection_changes_the_token() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        let a = SqliteStore::open(&path, OpenMode::ReadWrite, "2026-12-09T00:00:00Z").unwrap();
        let b = SqliteStore::open(&path, OpenMode::ReadWrite, "2026-12-09T00:00:00Z").unwrap();
        let t0 = a.change_token().unwrap();
        assert_eq!(a.change_token().unwrap(), t0);
        b.add_entity("x", "Person", "X", &[]).unwrap();
        assert_ne!(a.change_token().unwrap(), t0);
        let prov = Provenance::default();
        assert_eq!(Retriever::new(&a, None, &prov).unwrap().names.len(), 1);
    }
}

#[cfg(test)]
#[path = "read_memo_ws.rs"]
mod memo_ws;
