//! The store-backed side of the asks: [`Addressees`] (the reference's `tks.addressee.Addressees`: the workspace owner and each
//! document's header, blocks and sections, read once per call) and [`commitments_asks`] (`tks.my_asks.open_asks`, operation
//! `commitments.asks`).

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{OnceLock, RwLock};

use serde_json::{Map, Value, json};
use tks_chunker::correspondence::{Block, correspondence_blocks};
use tks_core::{Error, ErrorCode};

type Result<T> = std::result::Result<T, Error>;
use tks_engine::read::Retriever;
use tks_store::{Row, Store};

use crate::addressee::{self, BlockCtx, DocInfo, HEAD_LINES, Owner, TicketFields};
use crate::locate;
use crate::my_asks::{self, FROM, Opts};
use crate::py::{chars, cslice, strip};
use tks_core::SortDyn;

thread_local! {
    /// CO-3: the newest view of `commitments.asks` before paging, under its memo key ([`open_asks_memo`])
    static ASKS_VIEW: RefCell<Option<(String, Rc<my_asks::Listed>)>> = const { RefCell::new(None) };
    /// The addressee lookup the hook factory built for each store (database path), so `commitments.asks` can complete it in bulk.
    static LIVE: RefCell<HashMap<String, std::rc::Weak<Addressees>>> = RefCell::new(HashMap::new());
}

/// The hook object: the lookup is shared with [`LIVE`].
struct SharedLookup(Rc<Addressees>);

impl tks_engine::read::AddresseeLookup for SharedLookup {
    fn active(&self) -> bool {
        self.0.owner.is_some()
    }
    fn owner_id(&self) -> Option<&str> {
        self.0.owner.as_ref().map(|o| o.entity_id.as_str())
    }
    fn of(&self, row: &Row) -> Option<String> {
        self.0.of(row)
    }
    fn persist(&self) {
        self.0.persist();
    }
    fn closure(&self, row: &Row) -> Option<Value> {
        self.0.closure(row)
    }
    fn said_by_reader(&self, row: &Row) -> Option<bool> {
        self.0.said_by_reader(row)
    }
}

/// The owner policy of a workspace (`poc.owner`, `poc.owner_roles`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnerPolicy {
    pub owner: Option<String>,
    pub owner_roles: Vec<String>,
}

static POLICIES: OnceLock<RwLock<HashMap<String, OwnerPolicy>>> = OnceLock::new();

/// Record the owner policy of the workspace whose database is at `store_path` (the facade calls this when it opens a workspace:
/// `W.of(store).policies`). Without a registration the policy is read from `workspace.json` next to the corpus, then `TKS_OWNER`.
pub fn register_owner_policy(store_path: &str, policy: OwnerPolicy) {
    let m = POLICIES.get_or_init(|| RwLock::new(HashMap::new()));
    if let Ok(mut w) = m.write() {
        w.insert(store_path.to_string(), policy);
    }
}

/// The root of the workspace a store belongs to: the directory with `workspace.json` nearest the corpus (`corpus_dir` and two levels
/// up), else nearest the database file. `W.of(store)` of the reference, for code that only holds a store.
#[must_use]
pub fn workspace_root(store: &dyn Store, corpus_dir: Option<&Path>) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(c) = corpus_dir {
        dirs.extend(c.ancestors().take(3).map(Path::to_path_buf));
    }
    if let Some(p) = Path::new(store.path()).parent() {
        dirs.extend(p.ancestors().take(3).map(Path::to_path_buf));
    }
    dirs.into_iter().find(|d| d.join("workspace.json").is_file())
}

/// The owner policy that applies to a retriever's store: a registered one, else `workspace.json`'s `policies.poc`, else
/// `TKS_OWNER`.
#[must_use]
pub fn owner_policy(store: &dyn Store, corpus_dir: Option<&Path>) -> OwnerPolicy {
    if let Some(m) = POLICIES.get()
        && let Ok(r) = m.read()
        && let Some(p) = r.get(store.path())
    {
        return p.clone();
    }
    if let Some(root) = workspace_root(store, corpus_dir)
        && let Ok(t) = std::fs::read_to_string(root.join("workspace.json"))
        && let Ok(v) = tks_core::json::parse_str(&t)
        && let Ok(p) = tks_workspace::WorkspacePolicies::from_value(v.get("policies"))
    {
        // the typed reader of the policies (DECISIONS WP1-3): what `Workspace::open` reads from the same file
        return OwnerPolicy {
            owner: p.owner,
            owner_roles: p.owner_roles,
        };
    }
    OwnerPolicy {
        owner: std::env::var("TKS_OWNER")
            .ok()
            .map(|x| strip(&x).to_string())
            .filter(|x| !x.is_empty()),
        owner_roles: Vec::new(),
    }
}

/// `owner_of_workspace`: the configured owner with its registry forms (id, name, aliases); `None` when not configured or not an
/// entity.
pub fn owner_of_workspace(store: &dyn Store, policy: &OwnerPolicy) -> Result<Option<Owner>> {
    let Some(eid) = policy.owner.as_deref() else {
        return Ok(None);
    };
    if store.entity_type(eid)?.is_none() {
        return Ok(None);
    }
    let p = [json!(eid)];
    let mut forms = vec![eid.to_string()];
    for r in store.query("SELECT name FROM entities WHERE entity_id=? ORDER BY name", &p)? {
        forms.extend(r.get("name").and_then(Value::as_str).map(str::to_string));
    }
    for r in store.query(
        "SELECT alias FROM entity_aliases WHERE entity_id=? ORDER BY alias",
        &p,
    )? {
        forms.extend(r.get("alias").and_then(Value::as_str).map(str::to_string));
    }
    Ok(Some(Owner::new(eid, &forms, &policy.owner_roles)))
}

/// The first `n` lines of a file's bytes as Python's text mode reads them (universal newlines, `errors="replace"`).
fn head_lines_of(b: &[u8], n: usize) -> Vec<String> {
    // the bytes of the first `n` lines (a line break is ASCII, so the cut never splits a character)
    let (mut lines, mut cut) = (0usize, b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\n' || b[i] == b'\r' {
            if b[i] == b'\r' && b.get(i + 1) == Some(&b'\n') {
                i += 1;
            }
            lines += 1;
            if lines >= n {
                cut = i + 1;
                break;
            }
        }
        i += 1;
    }
    let t = String::from_utf8_lossy(&b[..cut])
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    t.split_inclusive('\n').take(n).map(str::to_string).collect()
}

/// [`head_lines_of`] of a file.
fn head_lines(p: &Path, n: usize) -> Option<Vec<String>> {
    Some(head_lines_of(&std::fs::read(p).ok()?, n))
}

/// The file of a document key: the manifest `file`, else `<key>.md`, under the corpus `docs/`.
fn doc_path(dir: Option<&Path>, file: Option<&str>, key: &str) -> Option<PathBuf> {
    let dir = dir?;
    let mut cands: Vec<String> = Vec::new();
    if let Some(f) = file {
        cands.push(f.to_string());
    }
    cands.push(format!("{key}.md"));
    cands.into_iter().map(|c| dir.join(c)).find(|p| p.is_file())
}

/// `DocCatalog.item(...)["source_type"]`: the `Source:` of a document file's head (its first 4096 bytes, `doccat.head_of`).
fn source_type_of(p: &Path) -> Option<String> {
    use std::io::Read;
    let file = std::fs::File::open(p).ok()?;
    let mut raw = Vec::with_capacity(4096);
    file.take(4096).read_to_end(&mut raw).ok()?;
    tks_search::doccat::head_of(&String::from_utf8_lossy(&raw)).1
}

/// One document as the rules read it; the body, blocks and sections are read on first use.
struct Doc {
    source_type: Option<String>,
    recipients: Option<Vec<String>>,
    path: Option<PathBuf>,
    ticket: Option<(TicketFields, bool)>,
    raw: RefCell<Option<Vec<u8>>>,
    body: OnceCell<String>,
    text: OnceCell<Vec<char>>,
    blocks: OnceCell<Vec<Block>>,
    mentions: OnceCell<bool>,
    messages: OnceCell<Vec<Msg>>,
}

impl Doc {
    /// `read_document(path)`.
    fn body(&self) -> &str {
        self.body.get_or_init(|| {
            let raw = self.raw.borrow_mut().take();
            raw.or_else(|| self.path.as_ref().and_then(|p| std::fs::read(p).ok()))
                .map_or_else(String::new, |b| tks_textnorm::decode_bytes(&b))
        })
    }
    fn text(&self) -> &[char] {
        self.text.get_or_init(|| chars(self.body()))
    }
    fn blocks(&self) -> &[Block] {
        self.blocks
            .get_or_init(|| correspondence_blocks(self.body(), &Value::Null))
    }
}

/// `(manifest file, source_type path)` of a document.
type DocMeta = (Option<String>, Option<PathBuf>);

/// Addressee lookup for many rows of one store: the owner and each document's header are read once (`tks.addressee.Addressees`).
/// Owns what it read (it is kept with the retriever data of one database state, `tks_engine::read::AddresseeLookup`).
pub struct Addressees {
    pub owner: Option<Owner>,
    docs_dir: Option<PathBuf>,
    /// document key -> (manifest `file`, `source_type` path) of the documents that have commitment rows, resolved on first use
    meta: RefCell<HashMap<String, DocMeta>>,
    /// document key -> (canonical key, its manifest `file`, the key's manifest `file`) of the documents not resolved yet: the
    /// `source_type` path costs a file test, paid only for a document a row of the answer reads
    meta_src: HashMap<String, (String, Option<String>, Option<String>)>,
    docs: RefCell<HashMap<String, Rc<Doc>>>,
    of: RefCell<HashMap<String, Option<String>>>,
    disk: Option<Disk>,
    /// the commitment read model (RAS-1 closure: the records of an ask's document), shared with the retriever
    records: Option<Rc<tks_engine::ctable::Commitments>>,
    /// document key -> the read-model rows of its records, built on the first closure
    by_doc: OnceCell<HashMap<String, Vec<usize>>>,
}

/// The addressees a previous process computed (`<database dir>/cache/addressees.rs.bin`): per row, a signature of every input of the
/// rules (the row's fields, the document files' size and time; the owner, its forms and roles and the code in the file key) and the
/// answer. A row whose signature still matches is answered from it; only changed rows and documents are computed again.
struct Disk {
    file: PathBuf,
    key: String,
    map: OnceCell<HashMap<String, (u64, Option<String>)>>,
    fresh: RefCell<HashMap<String, (u64, Option<String>)>>,
    doc_sigs: RefCell<HashMap<String, u64>>,
}

fn file_stat(p: Option<&Path>) -> String {
    p.and_then(tks_core::fsio::stat_sig)
        .unwrap_or_else(|| "-".to_string())
}

/// The key of the answers file (each entry also carries the hash of its inputs, the code key among them).
fn asks_magic() -> String {
    format!("asks|{}", tks_search::bin::code_key())
}

fn hash64(parts: &[&str]) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for p in parts {
        p.hash(&mut h);
    }
    h.finish()
}

impl Disk {
    fn open(store: &dyn Store, owner: &Owner, docs_dir: Option<&Path>) -> Option<Self> {
        let file = tks_engine::read::cache_file(store, "addressees")?;
        let mut parts: Vec<String> = vec![
            owner.entity_id.clone(),
            docs_dir.map(|d| d.display().to_string()).unwrap_or_default(),
        ];
        parts.extend(owner.forms.iter().map(|f| format!("f:{f}")));
        parts.extend(owner.roles.iter().map(|r| format!("r:{r}")));
        let refs: Vec<&str> = parts.iter().map(String::as_str).collect();
        let key = format!(
            "addressees|{}|{:016x}",
            tks_search::bin::code_key(),
            hash64(&refs)
        );
        Some(Self {
            file,
            key,
            map: OnceCell::new(),
            fresh: RefCell::new(HashMap::new()),
            doc_sigs: RefCell::new(HashMap::new()),
        })
    }

    fn map(&self) -> &HashMap<String, (u64, Option<String>)> {
        self.map.get_or_init(|| {
            let mut m = HashMap::new();
            let Ok(buf) = std::fs::read(&self.file) else {
                return m;
            };
            let Some(mut r) = tks_search::bin::Reader::open(&buf, &self.key) else {
                return m;
            };
            let Some(n) = r.usize() else { return m };
            for _ in 0..n {
                let (Some(id), Some(sig), Some(a)) = (r.str(), r.u64(), r.opt_str()) else {
                    return HashMap::new();
                };
                m.insert(id, (sig, a));
            }
            m
        })
    }

    /// Write the answers of `ids` (the current ask rows) for the next process; nothing when nothing was new.
    fn save(&self, ids: &[String]) {
        let fresh = self.fresh.borrow();
        if fresh.is_empty() {
            return;
        }
        let old = self.map();
        let mut w = tks_search::bin::Writer::new();
        let rows: Vec<(&String, &(u64, Option<String>))> = ids
            .iter()
            .filter_map(|id| fresh.get(id).or_else(|| old.get(id)).map(|v| (id, v)))
            .collect();
        w.usize(rows.len());
        for (id, (sig, a)) in rows {
            w.str(id);
            w.u64(*sig);
            w.opt_str(a.as_deref());
        }
        tks_search::bin::write_file(&self.file, &w.finish(&self.key));
    }
}

impl std::fmt::Debug for Addressees {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Addressees")
            .field("owner", &self.owner.as_ref().map(|o| &o.entity_id))
            .finish_non_exhaustive()
    }
}

/// `row_doc(row)` of a store row or a query row.
#[must_use]
pub fn row_doc(row: &Map<String, Value>) -> String {
    tks_search::doccat::row_doc(
        row.get("doc_id").and_then(Value::as_str),
        row.get("source_doc").and_then(Value::as_str),
    )
}

impl Addressees {
    /// The owner of the retriever's workspace and the catalogue facts of every document with a commitment row.
    pub fn new(rt: &Retriever<'_>, policy: &OwnerPolicy) -> Result<Self> {
        let owner = owner_of_workspace(rt.store, policy)?;
        // the documents of the commitment rows, from the read model the retriever shares
        let ct = rt.commitments()?;
        let pairs: std::collections::HashSet<(Option<&str>, Option<&str>)> = (0..ct.len())
            .map(|i| {
                (
                    ct.s(i, tks_engine::ctable::Col::DocId),
                    ct.s(i, tks_engine::ctable::Col::SourceDoc),
                )
            })
            .collect();
        let mut meta_src = HashMap::new();
        for (doc_id, source_doc) in pairs {
            let key = tks_search::doccat::row_doc(doc_id, source_doc);
            if meta_src.contains_key(&key) {
                continue;
            }
            // `cat.item(key)["source_type"]` comes from the head of the CANONICAL document's file; read when first needed
            let canon = rt.catalog.canonical(&key);
            let file_of = |k: &str| {
                rt.catalog
                    .entry(k)
                    .and_then(|m| m.get("file"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            };
            let (canon_file, file) = (file_of(&canon), file_of(&key));
            meta_src.insert(key, (canon, canon_file, file));
        }
        let docs_dir = rt.catalog.docs_dir().map(Path::to_path_buf);
        let disk = owner
            .as_ref()
            .and_then(|o| Disk::open(rt.store, o, docs_dir.as_deref()));
        Ok(Self {
            owner,
            docs_dir,
            meta: RefCell::new(HashMap::new()),
            meta_src,
            docs: RefCell::new(HashMap::new()),
            of: RefCell::new(HashMap::new()),
            disk,
            records: Some(ct),
            by_doc: OnceCell::new(),
        })
    }

    /// The hook factory of `tks_engine::read::set_commitment_hooks`.
    #[must_use]
    pub fn factory(rt: &Retriever<'_>) -> Box<dyn tks_engine::read::AddresseeLookup> {
        let pol = owner_policy(rt.store, rt.catalog.docs_dir().and_then(Path::parent));
        match Self::new(rt, &pol) {
            Ok(a) => {
                let a = Rc::new(a);
                LIVE.with(|l| {
                    l.borrow_mut()
                        .insert(rt.store.path().to_string(), Rc::downgrade(&a))
                });
                Box::new(SharedLookup(a))
            }
            Err(_) => Box::new(Self {
                owner: None,
                docs_dir: None,
                meta: RefCell::new(HashMap::new()),
                meta_src: HashMap::new(),
                docs: RefCell::new(HashMap::new()),
                of: RefCell::new(HashMap::new()),
                disk: None,
                records: None,
                by_doc: OnceCell::new(),
            }),
        }
    }

    #[must_use]
    pub fn active(&self) -> bool {
        self.owner.is_some()
    }

    /// What a worker thread of [`Addressees::prewarm`] rebuilds its own lookup from.
    #[allow(clippy::type_complexity)]
    fn seed(
        &self,
    ) -> (
        Option<(String, Vec<String>, Vec<String>)>,
        Option<PathBuf>,
        HashMap<String, (Option<String>, Option<PathBuf>)>,
    ) {
        (
            self.owner
                .as_ref()
                .map(|o| (o.entity_id.clone(), o.forms.clone(), o.roles.clone())),
            self.docs_dir.clone(),
            self.meta_all(),
        )
    }

    /// `(manifest file, source_type path)` of a document with commitment rows; `(None, None)` for any other key.
    fn meta_of(&self, key: &str) -> (Option<String>, Option<PathBuf>) {
        if let Some(m) = self.meta.borrow().get(key) {
            return m.clone();
        }
        let Some((canon, canon_file, file)) = self.meta_src.get(key) else {
            return (None, None);
        };
        let st_path = doc_path(self.docs_dir.as_deref(), canon_file.as_deref(), canon);
        let m = (file.clone(), st_path);
        self.meta.borrow_mut().insert(key.to_string(), m.clone());
        m
    }

    /// Every document's [`Addressees::meta_of`] (what a worker of [`Addressees::prewarm`] starts from).
    fn meta_all(&self) -> HashMap<String, (Option<String>, Option<PathBuf>)> {
        for k in self.meta_src.keys() {
            let _ = self.meta_of(k);
        }
        self.meta.borrow().clone()
    }

    /// Compute the addressee of every stored ask row (kind action / milestone) up front, the documents spread over a few threads.
    /// The rules are pure functions of (row, document, owner), so the answers are the ones [`Addressees::of`] gives row by row; a
    /// read that asks for them (every `commitments.query` row, `commitments.asks`) then finds them cached.
    pub fn prewarm(&self, store: &dyn Store) {
        if self.owner.is_none() {
            return;
        }
        let Ok(rows) = store.query(
            "SELECT * FROM commitments WHERE kind IN ('action', 'milestone') ORDER BY rec_id",
            &[],
        ) else {
            return;
        };
        let ids: Vec<String> = rows
            .iter()
            .map(|r| r.get("rec_id").and_then(Value::as_str).unwrap_or("").to_string())
            .collect();
        let mut by_doc: BTreeMap<String, Vec<Row>> = BTreeMap::new();
        for r in rows {
            let known = r
                .get("rec_id")
                .and_then(Value::as_str)
                .and_then(|id| self.of.borrow().get(id).cloned());
            if let Some(a) = known {
                self.remember(&r, a.as_ref()); // computed by an earlier read of this process: kept for the next one
                continue;
            }
            if let Some(a) = self.cached_answer(&r) {
                let rid = r.get("rec_id").and_then(Value::as_str).unwrap_or("").to_string();
                self.of.borrow_mut().insert(rid, a);
                continue;
            }
            by_doc.entry(row_doc(&r)).or_default().push(r);
        }
        let n = std::thread::available_parallelism()
            .map_or(1, std::num::NonZero::get)
            .clamp(1, 8);
        let mut parts: Vec<Vec<Vec<Row>>> = (0..n).map(|_| Vec::new()).collect();
        for (i, (_, g)) in by_doc.into_iter().enumerate() {
            parts[i % n].push(g);
        }
        let seeds: Vec<_> = (0..n).map(|_| self.seed()).collect();
        let site = tks_site::handle();
        let got: Vec<Vec<(String, Option<String>, Row)>> = std::thread::scope(|s| {
            let hs: Vec<_> = seeds
                .into_iter()
                .zip(parts)
                .map(|((owner, docs_dir, meta), part)| {
                    s.spawn(move || {
                        tks_site::enter(site);
                        let local = Self {
                            owner: owner.map(|(e, f, r)| Owner::new(&e, &f, &r)),
                            docs_dir,
                            meta: RefCell::new(meta),
                            meta_src: HashMap::new(),
                            docs: RefCell::new(HashMap::new()),
                            of: RefCell::new(HashMap::new()),
                            disk: None,
                            records: None,
                            by_doc: OnceCell::new(),
                        };
                        let mut out = Vec::new();
                        for g in part {
                            for r in &g {
                                let rid = r.get("rec_id").and_then(Value::as_str).unwrap_or("").to_string();
                                out.push((rid, local.of(r), r.clone()));
                            }
                            local.docs.borrow_mut().clear(); // one document at a time in memory
                        }
                        out
                    })
                })
                .collect();
            hs.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        for (rid, a, row) in got.into_iter().flatten() {
            self.remember(&row, a.as_ref());
            self.of.borrow_mut().insert(rid, a);
        }
        if let Some(d) = &self.disk {
            // merged into what the file holds: the answers `persist` kept for rows that are not asks stay for the next `commitments`
            let mut keep: Vec<String> = d.map().keys().cloned().collect();
            keep.extend(ids);
            keep.sort_dyn();
            keep.dedup();
            d.save(&keep);
        }
    }

    /// The signature of every input of the rules for one row (`None` without a disk cache).
    fn row_sig(&self, row: &Row) -> Option<u64> {
        use std::hash::{Hash as _, Hasher as _};
        let d = self.disk.as_ref()?;
        let key = row_doc(row);
        let ds = *d.doc_sigs.borrow_mut().entry(key.clone()).or_insert_with(|| {
            let (file, st_path) = self.meta_of(&key);
            let path = doc_path(self.docs_dir.as_deref(), file.as_deref(), &key);
            let a = format!(
                "{}={}",
                path.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
                file_stat(path.as_deref())
            );
            let b = format!(
                "{}={}",
                st_path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                file_stat(st_path.as_deref())
            );
            hash64(&[&key, &a, &b])
        });
        // the fields as they are, without a JSON copy of each (a string field hashes its text with a tag, any other value its JSON)
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for k in [
            "kind",
            "text",
            "quote",
            "owner_entity_id",
            "owner_surface",
            "stated_by",
            "source_doc",
            "doc_id",
        ] {
            match row.get(k) {
                Some(Value::String(x)) => {
                    1u8.hash(&mut h);
                    x.hash(&mut h);
                }
                Some(v) => {
                    2u8.hash(&mut h);
                    v.to_string().hash(&mut h);
                }
                None => 0u8.hash(&mut h),
            }
        }
        Some(h.finish() ^ ds.rotate_left(17))
    }

    /// The cached answer of a row (outer `None`: not cached or stale).
    #[allow(clippy::option_option)]
    fn cached_answer(&self, row: &Row) -> Option<Option<String>> {
        let d = self.disk.as_ref()?;
        let rid = row.get("rec_id").and_then(Value::as_str)?;
        let sig = self.row_sig(row)?;
        d.map()
            .get(rid)
            .filter(|(s, _)| *s == sig)
            .map(|(_, a)| a.clone())
    }

    fn remember(&self, row: &Row, a: Option<&String>) {
        let (Some(d), Some(sig), Some(rid)) = (
            self.disk.as_ref(),
            self.row_sig(row),
            row.get("rec_id").and_then(Value::as_str),
        ) else {
            return;
        };
        d.fresh.borrow_mut().insert(rid.to_string(), (sig, a.cloned()));
    }

    fn doc(&self, key: &str) -> Rc<Doc> {
        if let Some(d) = self.docs.borrow().get(key) {
            return Rc::clone(d);
        }
        let (file, st_path) = self.meta_of(key);
        let path = doc_path(self.docs_dir.as_deref(), file.as_deref(), key);
        let raw = path.as_ref().and_then(|p| std::fs::read(p).ok());
        let source_type = match (&st_path, &raw) {
            (Some(s), Some(r)) if Some(s) == path.as_ref() => {
                tks_search::doccat::head_of(&String::from_utf8_lossy(&r[..r.len().min(4096)])).1
            }
            (Some(s), _) => source_type_of(s),
            _ => None,
        };
        let mut d = Doc {
            source_type,
            recipients: None,
            path: None,
            ticket: None,
            raw: RefCell::new(None),
            body: OnceCell::new(),
            text: OnceCell::new(),
            blocks: OnceCell::new(),
            mentions: OnceCell::new(),
            messages: OnceCell::new(),
        };
        if let Some(p) = path {
            if let Some(raw) = raw {
                let head = head_lines_of(&raw, HEAD_LINES).concat();
                d.recipients = addressee::header_recipients(&head);
                if addressee::is_ticket(d.source_type.as_deref()) {
                    let tf = addressee::ticket_fields(&head);
                    let to = addressee::ticket_to(&tf, self.owner.as_ref());
                    d.ticket = Some((tf, to));
                }
                *d.raw.borrow_mut() = Some(raw); // decoded only when a rule reads the body
            }
            d.path = Some(p);
        }
        let d = Rc::new(d);
        self.docs.borrow_mut().insert(key.to_string(), Rc::clone(&d));
        d
    }

    /// A ticket's person fields (SJ-10), when the document is a ticket (`adr._doc(key).get("ticket_fields")`).
    #[must_use]
    pub fn ticket_fields(&self, key: &str) -> Option<TicketFields> {
        self.doc(key).ticket.as_ref().map(|t| t.0.clone())
    }

    /// Write the answers computed one by one ([`Addressees::of`]) to the disk cache, with the ones it already held.
    pub fn persist(&self) {
        let Some(d) = &self.disk else { return };
        if d.fresh.borrow().is_empty() {
            return;
        }
        let mut ids: Vec<String> = d.map().keys().cloned().collect();
        ids.extend(d.fresh.borrow().keys().cloned());
        ids.sort_dyn();
        ids.dedup();
        d.save(&ids);
        d.fresh.borrow_mut().clear();
    }

    /// The addressee of a row (`Addressees.of`).
    #[must_use]
    pub fn of(&self, row: &Row) -> Option<String> {
        let owner = self.owner.as_ref()?;
        let rid = row.get("rec_id").and_then(Value::as_str).map(str::to_string);
        if let Some(r) = &rid
            && let Some(v) = self.of.borrow().get(r)
        {
            return v.clone();
        }
        if let Some(a) = self.cached_answer(row) {
            if let Some(r) = rid {
                self.of.borrow_mut().insert(r, a.clone());
            }
            return a;
        }
        let got = self.compute(row, owner);
        self.remember(row, got.as_ref()); // kept for the next process: a commitments.query row that is no ask is not prewarmed
        if let Some(r) = rid {
            self.of.borrow_mut().insert(r, got.clone());
        }
        got
    }

    /// AW-2: is a blocker record an ask of the reader? The addressee rules read it as an action (an ask addressed to the reader, not
    /// one they own), or it is a chat message spoken to the reader ([`crate::direct::direct_to_reader`]: a direct message, or the
    /// answer to the reader's message) that asks them to act ([`crate::waiting::asks_reader`]: `you might have to give permissions`).
    /// Computed apart from [`Addressees::of`], whose answers are kept by record id: a blocker's own addressee stays `None`.
    #[must_use]
    pub fn blocker_to_reader(&self, row: &Row) -> bool {
        let Some(owner) = self.owner.as_ref() else {
            return false;
        };
        let g = |k: &str| row.get(k).and_then(Value::as_str);
        if owner.names(g("stated_by")) {
            return false; // the reader's own words
        }
        let mut r = row.clone();
        r.insert("kind".into(), json!("action"));
        if self.compute(&r, owner).is_some() {
            return true;
        }
        if owner.names(g("owner_surface")) || g("owner_entity_id") == Some(owner.entity_id.as_str()) {
            return false; // the reader's own obstacle (a status report naming them owner) unless the rules read it as an ask
        }
        let d = self.doc(&row_doc(row));
        if d.path.is_none() || !crate::chat::is_chat(d.source_type.as_deref()) {
            return false;
        }
        let q = g("quote").unwrap_or("");
        crate::waiting::asks_reader(q)
            && crate::direct::direct_to_reader(d.text(), d.body(), d.blocks(), q, owner).is_some()
    }

    /// PH-1: the newest question a direct message puts to the reader that no record holds (the extraction kept no row for it), when
    /// the reader wrote nothing after it in that document: a question in the source's words (`was I crazy?`, `did you get a chance?`,
    /// a link sent for their review), not small talk, a group or someone else @-mentioned ([`crate::direct::dm_request`]), the
    /// author's own short message. `quotes`: the quotes of the document's records. As a row of the view: an open action addressed to
    /// the reader, asked by the author, its text the author's words, its id `dmq-` and a digest of the document and the message.
    #[must_use]
    pub fn unrowed_question(
        &self,
        key: &str,
        quotes: &[String],
        item: &Map<String, Value>,
        today: i64,
    ) -> Option<Value> {
        let owner = self.owner.as_ref()?;
        let d = self.doc(key);
        d.path.as_ref()?;
        let st = d.source_type.clone().or_else(|| {
            item.get("source_type")
                .and_then(Value::as_str)
                .map(str::to_string)
        });
        if !crate::chat::is_chat(st.as_deref()) || !crate::direct::one_to_one(d.body()) {
            return None;
        }
        let text = d.text();
        let blocks = d.blocks();
        let top: Vec<&Block> = blocks
            .iter()
            .filter(|b| b.parent.is_none() && !b.quoted)
            .collect();
        let by_reader = |b: &Block| owner.names(b.author.as_deref());
        // the reader's last message: only a question after it is still unanswered
        let after = top.iter().rposition(|b| by_reader(b)).map_or(0, |i| i + 1);
        let held = |body: &str| {
            let flat: String = body.split_whitespace().collect::<Vec<_>>().join(" ");
            quotes.iter().any(|q| {
                let needle = locate::needle(q, locate::Form::Spaced);
                needle.chars().count() >= 8
                    && locate::locate_needle(&flat, &needle, locate::Policy::BodyFirst).is_some()
            })
        };
        for b in top[after..].iter().rev() {
            let author = b.author.as_deref().map(strip).filter(|a| !a.is_empty())?;
            // `Last, First <login@host>` as `First Last`
            let bare = author.split('<').next().unwrap_or("").trim();
            let shown = bare
                .split_once(',')
                .map_or_else(|| bare.to_string(), |(l, f)| format!("{} {}", f.trim(), l.trim()));
            if b.author_kind != "person" || by_reader(b) {
                continue;
            }
            let raw: String = text[b.body_start.min(text.len())..b.end.min(text.len())]
                .iter()
                .collect();
            // the author's own words: a line quoted from an earlier message (`> ...`) is not their question
            let own: Vec<&str> = raw.lines().filter(|l| !l.trim_start().starts_with('>')).collect();
            let body = own.join("\n");
            let body = body.trim();
            let lines = body.lines().filter(|l| !l.trim().is_empty()).count();
            if body.is_empty()
                || lines > crate::direct::MAX_LINES
                || held(body)
                || !crate::direct::dm_request(body)
            {
                continue;
            }
            let quote: String = body
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(300)
                .collect();
            // a question about a day (`you around this Friday?`, `free tomorrow?`) is moot once that day has passed
            if let Some(end) = b.block_date.as_deref().and_then(|d| named_day(&quote, d))
                && today - end > crate::chat::LAPSE_GRACE_DAYS
            {
                return None;
            }
            let digest = format!("{:016x}", fnv(&format!("{key}\u{1f}{}\u{1f}{quote}", b.start)));
            let day = b
                .block_date
                .clone()
                .or_else(|| item.get("date").and_then(Value::as_str).map(str::to_string));
            return Some(json!({
                "rec_id": format!("dmq-{digest}"), "kind": "action", "status": "open",
                "text": format!("{shown} asked: {quote}"), "quote": quote,
                "due": null, "due_end": null, "due_display": null, "due_confidence": null,
                "stated_by": author, "addressee": owner.entity_id, "owner_surface": null, "owner_entity_id": null,
                "source_doc": key, "doc_title": item.get("title").cloned().unwrap_or(Value::Null),
                "doc_date": item.get("date").cloned().unwrap_or(Value::Null), "observed_at": day,
                "flags": [], "_unrowed": true,
            }));
        }
        None
    }

    /// The addressee rules over one row (no memo, no disk cache).
    fn compute(&self, row: &Row, owner: &Owner) -> Option<String> {
        let d = self.doc(&row_doc(row));
        let ctx = |q: &str| -> Option<BlockCtx> { addressee::context_of(d.text(), d.body(), d.blocks(), q) };
        let mentions = || {
            *d.mentions
                .get_or_init(|| addressee::mentions_owner(d.body(), Some(owner)))
        };
        let section = |q: &str| -> Option<String> {
            let t = d.body();
            if t.is_empty() {
                None
            } else {
                tks_dates::items::section_label(Some(t), Some(q))
            }
        };
        let spoken = |q: &str| -> bool {
            crate::direct::direct_to_reader(d.text(), d.body(), d.blocks(), q, owner).is_some()
        };
        let info = DocInfo {
            source_type: d.source_type.clone(),
            recipients: d.recipients.clone(),
            context_of: d
                .path
                .is_some()
                .then_some(&ctx as &dyn Fn(&str) -> Option<BlockCtx>),
            mentions_owner: d.path.is_some().then_some(&mentions as &dyn Fn() -> bool),
            section_of: d
                .path
                .is_some()
                .then_some(&section as &dyn Fn(&str) -> Option<String>),
            ticket_fields: d.ticket.as_ref().map(|t| t.0.clone()),
            ticket_to_owner: d.ticket.as_ref().is_some_and(|t| t.1),
            spoken_to_reader: d.path.is_some().then_some(&spoken as &dyn Fn(&str) -> bool),
        };
        addressee::addressee_of(&Value::Object(row.clone()), &info, Some(owner))
    }

    /// RAS-1: what happened to an open ask later in its own thread. The ask's message is found by its quote; the later top-level
    /// messages by someone other than its author are read: the reader's last reply makes it `answered` (with the reply's first line and
    /// the records of the reply), otherwise done or blocked records of later messages make it `followed_up`. Nothing is inferred from
    /// words alone: the closure only reports later messages and their records, and the ask's own status is never changed.
    #[must_use]
    #[allow(clippy::too_many_lines)] // one pass over the thread's messages: the reply filters (CH-1, RX-4, RAS-2, RAS-7) and the records
    pub fn closure(&self, row: &Row) -> Option<Value> {
        let owner = self.owner.as_ref()?;
        if !row
            .get("kind")
            .and_then(Value::as_str)
            .is_some_and(|k| addressee::ASK_KINDS.contains(&k))
            || !addressee::is_open(row.get("status").and_then(Value::as_str))
        {
            return None;
        }
        // only an ask of the reader: addressed to them, or theirs to do
        let theirs = row.get("owner_entity_id").and_then(Value::as_str) == Some(owner.entity_id.as_str())
            || owner.names(row.get("owner_surface").and_then(Value::as_str));
        if !theirs && self.of(row).is_none() {
            return None;
        }
        let key = row_doc(row);
        let d = self.doc(&key);
        d.path.as_ref()?;
        let body = d.body();
        let msgs = d.messages.get_or_init(|| thread_messages(body, d.blocks()));
        if msgs.len() < 2 {
            return None;
        }
        let at = |quote: &str| message_at(body, msgs, quote);
        let quote = row.get("quote").and_then(Value::as_str).unwrap_or("");
        let ai = at(quote)?;
        let ask = &msgs[ai];
        let later: Vec<usize> = (0..msgs.len())
            .filter(|&i| msgs[i].ts > ask.ts && msgs[i].author != ask.author)
            .collect();
        if later.is_empty() {
            return None;
        }
        let mine = |i: &usize| {
            owner.names(Some(&msgs[*i].author)) || owner.in_recipients(&[msgs[*i].author.clone()])
        };
        // CH-1: a reply that only chases (`any update?`) answers nothing; RAS-7: nor any, when the reader's latest word defers
        let deferred = last_word_defers(body, msgs, &later, &mine);
        let replies: Vec<usize> = later
            .iter()
            .copied()
            .filter(|i| {
                let text = &body[msgs[*i].body..msgs[*i].end];
                !deferred
                    && mine(i)
                    && !crate::chase::chases(text)
                    && !crate::chase::reaction_only(text)
                    && about_ask(body, msgs, ai, *i, row, &owner.forms)
            })
            .collect();
        let rid = row.get("rec_id").and_then(Value::as_str).unwrap_or("");
        let ask_words = content_words(&format!(
            "{} {}",
            row.get("text").and_then(Value::as_str).unwrap_or(""),
            quote
        ));
        // the records written in the later messages: any record of a reply of the reader, done or blocked ones of the others that share
        // a content word with the ask (a listing, never a verdict)
        let mut recs: Vec<(String, usize, Value)> = Vec::new();
        for (id, kind, st, text, q) in self.doc_records(&key) {
            if id == rid {
                continue;
            }
            let Some(bi) = at(&q) else { continue };
            if !later.contains(&bi) {
                continue;
            }
            let related = matches!(st.as_str(), "done" | "blocked")
                && !content_words(&format!("{text} {q}")).is_disjoint(&ask_words);
            if !(replies.contains(&bi) || related) {
                continue;
            }
            recs.push((
                msgs[bi].ts.clone(),
                bi,
                json!({"rec_id": id, "kind": kind, "status": st, "text": cslice(&text, 0, 200)}),
            ));
        }
        recs.sort_by_dyn(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.2["rec_id"].as_str().cmp(&b.2["rec_id"].as_str()))
        });
        let (state, bi) = if let Some(&last) = replies.iter().max_by_key(|&&i| &msgs[i].ts) {
            ("answered", last)
        } else {
            ("followed_up", recs.first()?.1)
        };
        let m = &msgs[bi];
        let mut out = Map::new();
        out.insert("state".into(), json!(state));
        out.insert("date".into(), json!(cslice(&m.ts, 0, 10)));
        out.insert("at".into(), json!(m.ts));
        out.insert("doc_id".into(), json!(key));
        out.insert("by".into(), json!(m.author));
        if state == "answered"
            && let Some(l) = first_line(&body[m.body..m.end])
        {
            out.insert("reply".into(), json!(l));
        }
        // a10-resid TG-1: the asker's own later word says the item is still open, so the reply's report of it finished stands for nothing
        if state == "answered"
            && asker_says_open(
                body,
                msgs,
                ai,
                bi,
                &format!(
                    "{} {quote}",
                    row.get("text").and_then(Value::as_str).unwrap_or("")
                ),
            )
        {
            out.insert("asker_says_open".into(), json!(true));
        }
        let later_recs: Vec<Value> = recs.iter().take(3).map(|r| r.2.clone()).collect();
        if !later_recs.is_empty() {
            out.insert("later".into(), Value::Array(later_recs));
        }
        out.insert("later_messages".into(), json!(later.len()));
        Some(Value::Object(out))
    }

    /// Whether the message of a thread document that holds the row's quote was written by the reader (its author passes
    /// `Owner::names` or `Owner::in_recipients`); `None` without messages. The quote is placed after the header lines ([`crate::locate::Policy::AfterHeader`]).
    /// Not to be confused with [`crate::direct::said_by_reader_in_block`] (A6b-3), which reads correspondence blocks.
    #[must_use]
    pub fn said_by_reader(&self, row: &Row) -> Option<bool> {
        let owner = self.owner.as_ref()?;
        let d = self.doc(&row_doc(row));
        d.path.as_ref()?;
        let body = d.body();
        let msgs = d.messages.get_or_init(|| thread_messages(body, d.blocks()));
        if msgs.is_empty() {
            return None;
        }
        let quote = row.get("quote").and_then(Value::as_str).unwrap_or("");
        let b = locate::locate(body, quote, locate::Policy::AfterHeader)?.byte;
        let m = msgs.iter().find(|m| m.start <= b && b < m.end)?;
        Some(owner.names(Some(&m.author)) || owner.in_recipients(std::slice::from_ref(&m.author)))
    }

    /// `(rec_id, kind, status, text, quote)` of every record of a document, from the shared read model.
    fn doc_records(&self, key: &str) -> Vec<(String, String, String, String, String)> {
        use tks_engine::ctable::Col;
        let Some(ct) = &self.records else {
            return Vec::new();
        };
        let idx = self.by_doc.get_or_init(|| {
            let mut m: HashMap<String, Vec<usize>> = HashMap::new();
            for i in 0..ct.len() {
                let k = tks_search::doccat::row_doc(ct.s(i, Col::DocId), ct.s(i, Col::SourceDoc));
                m.entry(k).or_default().push(i);
            }
            m
        });
        let cell = |i: usize, c: Col| ct.s(i, c).unwrap_or("").to_string();
        idx.get(key)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .map(|&i| {
                (
                    ct.rec_id(i).to_string(),
                    cell(i, Col::Kind),
                    cell(i, Col::Status),
                    cell(i, Col::Text),
                    cell(i, Col::Quote),
                )
            })
            .collect()
    }

    /// `f(body)` of a document's file (`None` when the document has no file).
    pub(crate) fn with_body<R>(&self, key: &str, f: impl FnOnce(&str) -> R) -> Option<R> {
        let d = self.doc(key);
        d.path.as_ref()?;
        Some(f(d.body()))
    }

    /// The `Source:` type of a document's file.
    pub(crate) fn source_type(&self, key: &str) -> Option<String> {
        self.doc(key).source_type.clone()
    }

    /// The timestamp of the message of a thread document that holds the quote (its first 40 characters); `None` for a document
    /// without message headers or a quote not found.
    pub(crate) fn message_ts(&self, key: &str, quote: &str) -> Option<String> {
        let d = self.doc(key);
        d.path.as_ref()?;
        let body = d.body();
        let msgs = d.messages.get_or_init(|| thread_messages(body, d.blocks()));
        if msgs.is_empty() {
            return None;
        }
        let b = locate::locate(body, quote, locate::Policy::AfterHeader)?.byte;
        msgs.iter()
            .find(|m| m.start <= b && b < m.end)
            .map(|m| m.ts.clone())
    }

    /// D46: the author of the message of a thread document that holds the quote (`None` outside a thread or for a quote not found).
    pub(crate) fn message_author(&self, key: &str, quote: &str) -> Option<String> {
        let d = self.doc(key);
        d.path.as_ref()?;
        let body = d.body();
        let msgs = d.messages.get_or_init(|| thread_messages(body, d.blocks()));
        let b = locate::locate(body, quote, locate::Policy::AfterHeader)?.byte;
        msgs.iter()
            .find(|m| m.start <= b && b < m.end)
            .map(|m| m.author.trim().to_string())
            .filter(|a| !a.is_empty())
    }

    /// AC-8: the messages of a thread document as `(timestamp, author, own text)`, in text order (`[]` without message headers).
    pub(crate) fn messages(&self, key: &str) -> Vec<(String, String, String)> {
        let d = self.doc(key);
        if d.path.is_none() {
            return Vec::new();
        }
        let body = d.body();
        let msgs = d.messages.get_or_init(|| thread_messages(body, d.blocks()));
        msgs.iter()
            .map(|m| (m.ts.clone(), m.author.clone(), body[m.body..m.end].to_string()))
            .collect()
    }

    /// D49: the value of one `<name>:` line of a document's leading header (`None` when absent or empty).
    #[must_use]
    pub fn header_field(&self, key: &str, name: &str) -> Option<String> {
        let file = self.meta_of(key).0;
        let p = doc_path(self.docs_dir.as_deref(), file.as_deref(), key)?;
        for ln in head_lines(&p, 30)? {
            let ln = ln.trim_end_matches('\n');
            if strip(ln).is_empty() {
                break;
            }
            if let Some((k, v)) = ln.split_once(':')
                && k.trim().eq_ignore_ascii_case(name)
            {
                return Some(v.trim().to_string()).filter(|x| !x.is_empty());
            }
        }
        None
    }

    /// The `From:` of a document's leading header (`_Senders.of` of `tks.my_asks`).
    #[must_use]
    pub fn sender(&self, key: &str) -> Option<String> {
        let file = self.meta_of(key).0;
        let p = doc_path(self.docs_dir.as_deref(), file.as_deref(), key)?;
        for ln in head_lines(&p, 20)? {
            let ln = ln.trim_end_matches('\n');
            if strip(ln).is_empty() {
                break;
            }
            if let Some((t, m)) = FROM.match_at0(strip(ln)) {
                return Some(strip(&m.text(&t, 1).unwrap_or_default()).to_string()).filter(|x| !x.is_empty());
            }
        }
        None
    }
}

impl tks_engine::read::AddresseeLookup for Addressees {
    fn closure(&self, row: &Row) -> Option<Value> {
        Addressees::closure(self, row)
    }
    fn said_by_reader(&self, row: &Row) -> Option<bool> {
        Addressees::said_by_reader(self, row)
    }
    fn active(&self) -> bool {
        self.owner.is_some()
    }
    fn owner_id(&self) -> Option<&str> {
        self.owner.as_ref().map(|o| o.entity_id.as_str())
    }
    fn of(&self, row: &Row) -> Option<String> {
        Addressees::of(self, row)
    }
    fn persist(&self) {
        Addressees::persist(self);
    }
}

fn bad(msg: &str, field: &str) -> Error {
    let mut e = Error::new(ErrorCode::InvalidRequest, msg);
    e.details = Some(json!({"field": field}));
    e
}

fn fault(f: tks_core::Fault, field: &str) -> Error {
    let mut e: Error = f.into();
    e.details = Some(json!({"field": field}));
    e
}

/// Is `person` the workspace owner (the reader the addressee rules are about)?
fn owner_reader(adr: &Addressees, person: &str) -> bool {
    adr.owner
        .as_ref()
        .is_some_and(|o| o.entity_id == person || o.names(Some(person)))
}

/// FNV-1a 64 of a text (a stable id, no dependency).
fn fnv(t: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in t.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// PH-1: the day a question names (a day number, [`my_asks::day_number`]), from the day it was asked (`YYYY-MM-DD`): `today` /
/// `tonight` that day, `tomorrow` the next, a weekday the next such day on or after it (`next <weekday>` a week later), `this week`
/// its Sunday. `None` when it names no day.
fn named_day(quote: &str, asked: &str) -> Option<i64> {
    static DAY: crate::py::Rx = crate::py::Rx::new(
        r"\b(?:(?P<next>next)\s+)?(?P<wd>mon|tue|tues|wed|thu|thur|thurs|fri|sat|sun)(?:day|sday|nesday|rsday|urday)?\b|\b(?P<rel>today|tonight|tomorrow|tmrw|this\s+week)\b",
        true,
    );
    let d0 = my_asks::day_number(&cslice(asked, 0, 10))?;
    // Monday = 0: a day number that is 5 modulo 7 is a Monday
    let wd0 = (d0 - 5).rem_euclid(7);
    let t = chars(quote);
    let re = DAY.get();
    let m = re.search(&t)?;
    if let Some(r) = re.named(&t, &m, "rel").filter(|r| !r.is_empty()) {
        return Some(match r.to_lowercase().split_whitespace().next().unwrap_or("") {
            "tomorrow" | "tmrw" => d0 + 1,
            "this" => d0 + 6 - wd0,
            _ => d0,
        });
    }
    let wd = re.named(&t, &m, "wd")?.to_lowercase();
    let n: i64 = match wd.get(..3).unwrap_or("") {
        "mon" => 0,
        "tue" => 1,
        "wed" => 2,
        "thu" => 3,
        "fri" => 4,
        "sat" => 5,
        _ => 6,
    };
    let next = re.named(&t, &m, "next").is_some_and(|x| !x.is_empty());
    Some(d0 + (n - wd0).rem_euclid(7) + if next { 7 } else { 0 })
}

/// PH-1: how many days before `as_of` a direct message's unanswered question with no record is still listed.
const UNROWED_DAYS: i64 = 14;

/// PH-3: the words the events of a hand-off for review hold (each is one `commitments.query` text; [`crate::handoff::review_handoff`]
/// decides).
const HANDOFF_WORDS: [&str; 7] = [
    "review", "feedback", "approval", "sign-off", "comments", "look", "think",
];

/// The rows `commitments.query` returns for the asks of a person (every status, `order="due"`, 200 a page, no suggestions).
pub type QueryFn<'q> = &'q dyn Fn(&Value) -> Result<Value>;

/// The arguments of `commitments.asks` that choose a page of the view, not the view: a cursor, a page size and a byte budget.
const PAGE_ARGS: [&str; 3] = ["cursor", "limit", "max_bytes"];

/// `commitments.asks`'s view that keeps the view before paging ([`my_asks::Listed`]) under `memo` (the state of every input and the arguments
/// other than [`PAGE_ARGS`]) for the next call of this thread (CO-3): reading the pages of one view (`asks --limit 200`, which asks
/// page after page until it has 200; the digest, which reads every page) works the view out once instead of once per page.
#[allow(clippy::too_many_lines)]
fn open_asks_memo(
    rt: &Retriever<'_>,
    adr: &Addressees,
    query: QueryFn<'_>,
    today: &str,
    args: &Map<String, Value>,
    memo: Option<&str>,
) -> Result<Value> {
    let arg = |k: &str| args.get(k).cloned().unwrap_or(Value::Null);
    let flag = |k: &str| args.get(k).is_some_and(tks_core::pyval::truthy);
    let person = match arg("person") {
        Value::Null => {
            let Some(o) = adr.owner.as_ref() else {
                return Err(bad(
                    "person is required: the workspace has no owner. Pass person (`tks asks --person ID`), or set \
                     \"policies\": {\"poc\": {\"owner\": \"ID\"}} in the workspace's workspace.json, ID an entity of the registry \
                     (seed.json); a new workspace takes it from `tks --workspace DIR init --seed seed.json --owner ID`",
                    "person",
                ));
            };
            o.entity_id.clone()
        }
        Value::String(s) => s,
        v => v.to_string(),
    };
    let as_of = tks_search::args::check_date("as_of", &arg("as_of"))
        .map_err(|f| fault(f, "as_of"))?
        .unwrap_or_else(|| today.to_string());
    let lim =
        tks_search::args::check_limit(&arg("limit"), i64::try_from(my_asks::DEFAULT_LIMIT).unwrap_or(30))
            .map_err(|f| {
                let mut e = fault(f, "limit");
                e.details = Some(json!({"field": "limit",
                    "fix": "send an integer from 1 to 200 (larger values are lowered to 200), or leave limit out for the default"}));
                e
            })?;
    let budget = match arg("max_bytes") {
        Value::Null => my_asks::DEFAULT_MAX_BYTES,
        Value::Number(n) if !n.is_f64() && n.as_i64().is_some_and(|x| x >= 1) => {
            usize::try_from(n.as_i64().unwrap_or(1))
                .unwrap_or(usize::MAX)
                .min(my_asks::MAX_BYTES)
        }
        Value::Number(n) if !n.is_f64() && n.as_i64().is_none() && n.as_u64().is_some() => my_asks::MAX_BYTES,
        _ => return Err(bad("max_bytes must be an integer >= 1", "max_bytes")),
    };
    let mut off = 0usize;
    match arg("cursor") {
        Value::Null => {}
        Value::String(c) if c.is_empty() => {}
        Value::String(c)
            if c.starts_with('o') && c.len() > 1 && c[1..].bytes().all(|b| b.is_ascii_digit()) =>
        {
            off = c[1..].parse().unwrap_or(usize::MAX);
        }
        v if !tks_core::pyval::truthy(&v) => {}
        _ => return Err(bad("cursor must be a value returned as next_cursor", "cursor")),
    }
    let day = my_asks::day_number(&as_of).unwrap_or(0);
    let o = Opts {
        include_done: flag("include_done"),
        include_stale: flag("include_stale"),
        // RAS-3: the reader's own action items are listed unless the caller asks for others' asks only (measured: the better F1 on the
        // audit's new documents and on the holdout, the only view with precision >= 0.9 on the holdout)
        include_own: args
            .get("include_own")
            .filter(|v| !v.is_null())
            .is_none_or(tks_core::pyval::truthy),
        include_involved: flag("include_involved"),
        include_lapsed: flag("include_lapsed"),
        include_waiting: flag("include_waiting"),
        limit: usize::try_from(lim).unwrap_or(30),
        offset: off,
        budget,
    };
    let held = memo.and_then(|k| {
        ASKS_VIEW.with(|m| {
            m.borrow()
                .as_ref()
                .filter(|(key, _)| key == k)
                .map(|(_, l)| Rc::clone(l))
        })
    });
    let listed = if let Some(l) = held {
        l
    } else {
        let mut found: Vec<Value> = Vec::new();
        let res = query(
            &json!({"for_person": person, "kind": ["action", "milestone"], "text": arg("text"), "as_of": as_of,
                            "suggest": false, "order": "due", "_all_rows": true}),
        )?;
        let page = res["commitments"].as_array().cloned().unwrap_or_default();
        found.extend(page);
        // AW-2: a blocker addressed to the reader is an ask of theirs (`only @<reader> can resolve these`, `you might have to give
        // permissions`); never the reader's own obstacle
        if owner_reader(adr, &person) {
            let have: BTreeSet<String> = found
                .iter()
                .filter_map(|r| r.get("rec_id").and_then(Value::as_str).map(str::to_string))
                .collect();
            let res = query(
                &json!({"kind": ["blocker"], "status": ["open", "blocked"], "text": arg("text"), "as_of": as_of,
                                "suggest": false, "order": "due", "_all_rows": true}),
            )?;
            let page = res["commitments"].as_array().cloned().unwrap_or_default();
            for mut r in page {
                let rid = r.get("rec_id").and_then(Value::as_str).unwrap_or("").to_string();
                let Some(m) = r.as_object_mut() else { continue };
                if have.contains(&rid) || !adr.blocker_to_reader(m) {
                    continue;
                }
                if let Some(o) = &adr.owner {
                    m.insert("addressee".into(), json!(o.entity_id));
                }
                found.push(r);
            }
        }
        // PH-3: a hand-off for the reader's review that the extraction stored as an event (`X sent <reader> her summary for review`)
        // is an open ask of the reader
        if owner_reader(adr, &person)
            && let Some(o) = &adr.owner
        {
            let have: BTreeSet<String> = found
                .iter()
                .filter_map(|r| r.get("rec_id").and_then(Value::as_str).map(str::to_string))
                .collect();
            let mut seen: BTreeSet<String> = BTreeSet::new();
            for word in HANDOFF_WORDS {
                let res = query(
                    &json!({"kind": ["event"], "text": word, "as_of": as_of, "suggest": false,
                            "order": "due", "_all_rows": true}),
                )?;
                let page = res["commitments"].as_array().cloned().unwrap_or_default();
                for mut r in page {
                    let rid = r.get("rec_id").and_then(Value::as_str).unwrap_or("").to_string();
                    let Some(m) = r.as_object_mut() else { continue };
                    let g = |k: &str| m.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                    if have.contains(&rid)
                        || !seen.insert(rid.clone())
                        || g("stated_by").trim().is_empty()
                        || o.names(Some(&g("stated_by")))
                        || !crate::handoff::review_handoff(&g("text"), &g("quote"), &|w: &str| {
                            o.names(Some(w))
                        })
                    {
                        continue;
                    }
                    m.insert("kind".into(), json!("action"));
                    m.insert("status".into(), json!("open"));
                    m.insert("addressee".into(), json!(o.entity_id));
                    // the event's day is when it was sent, no day the review is due
                    for k in ["due", "due_end", "due_display", "due_confidence", "due_raw"] {
                        if m.contains_key(k) {
                            m.insert(k.into(), Value::Null);
                        }
                    }
                    found.push(r);
                }
            }
        }
        // AF3-4: a decision of the reader that is their own promise (`<reader> will create the goal`, quoted `let me create it`) is an
        // own action of theirs
        if owner_reader(adr, &person)
            && let Some(o) = &adr.owner
        {
            let have: BTreeSet<String> = found
                .iter()
                .filter_map(|r| r.get("rec_id").and_then(Value::as_str).map(str::to_string))
                .collect();
            let res = query(
                &json!({"for_person": person, "kind": ["decision"], "status": ["planned", "open"], "text": arg("text"),
                        "as_of": as_of, "suggest": false, "order": "due", "_all_rows": true}),
            )?;
            let page = res["commitments"].as_array().cloned().unwrap_or_default();
            for mut r in page {
                let rid = r.get("rec_id").and_then(Value::as_str).unwrap_or("").to_string();
                let Some(m) = r.as_object_mut() else { continue };
                let g = |k: &str| m.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                let reader = |w: &str| o.named_in(Some(w)) || o.names_in(w);
                if have.contains(&rid)
                    || !(crate::promise::reader_will(&g("text"), &reader)
                        || (crate::promise::first_person_promise(&g("quote"))
                            && adr.said_by_reader(m) == Some(true)))
                {
                    continue;
                }
                m.insert("kind".into(), json!("action"));
                found.push(r);
            }
        }
        // PH-1: the questions of the newest direct messages to the reader that no record holds
        if owner_reader(adr, &person) && adr.owner.is_some() {
            let today = my_asks::day_number(&as_of).unwrap_or(0);
            let keys: Vec<(String, Map<String, Value>)> = rt
                .catalog
                .keys()
                .into_iter()
                .filter_map(|k| {
                    let it = rt.catalog.item(&k, false);
                    let dn = it
                        .get("date")
                        .and_then(Value::as_str)
                        .and_then(|d| my_asks::day_number(&cslice(d, 0, 10)))?;
                    (dn <= today
                        && today - dn <= UNROWED_DAYS
                        && crate::chat::is_chat(it.get("source_type").and_then(Value::as_str)))
                    .then_some((k, it))
                })
                .collect();
            if !keys.is_empty() {
                let marks = vec!["?"; keys.len()].join(",");
                let params: Vec<Value> = keys.iter().map(|(k, _)| json!(k)).collect();
                let mut quotes: BTreeMap<String, Vec<String>> = BTreeMap::new();
                for r in rt.store.query(
                    &format!("SELECT source_doc, quote FROM commitments WHERE source_doc IN ({marks})"),
                    &params,
                )? {
                    let k = r
                        .get("source_doc")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let q = r.get("quote").and_then(Value::as_str).unwrap_or("").to_string();
                    quotes.entry(k).or_default().push(q);
                }
                for (k, it) in &keys {
                    if let Some(row) =
                        adr.unrowed_question(k, quotes.get(k).map_or(&[][..], Vec::as_slice), it, today)
                    {
                        found.push(row);
                    }
                }
            }
        }
        let me: BTreeSet<String> = rt
            .resolve(&person, true, false)
            .into_iter()
            .map(|t| t.entity_id)
            .collect();
        let owner = adr.owner.as_ref().filter(|o| me.contains(&o.entity_id));
        let me_memo: RefCell<HashMap<String, bool>> = RefCell::new(HashMap::new());
        let is_me_raw = |s: &str| -> bool {
            !s.is_empty()
                && (owner.is_some_and(|o| o.names(Some(s)))
                    || rt
                        .resolve(s, false, false)
                        .iter()
                        .any(|t| me.contains(&t.entity_id)))
        };
        let is_me = |s: &str| -> bool {
            if let Some(v) = me_memo.borrow().get(s) {
                return *v;
            }
            let v = is_me_raw(s);
            me_memo.borrow_mut().insert(s.to_string(), v);
            v
        };
        let asked_memo: RefCell<HashMap<String, Option<String>>> = RefCell::new(HashMap::new());
        let asker_of_doc = |key: &String, quote: &str| -> Option<String> {
            let key = key.clone();
            let st = rt
                .catalog
                .item(&key, false)
                .get("source_type")
                .and_then(Value::as_str)
                .map(str::to_string);
            // D49: the first readable candidate of the item (never a machine identity), else "an automated system"
            if addressee::is_mail(st.as_deref()) {
                // a message's sender; a meeting summary's `From:` is the tool that wrote it
                crate::requester::readable([adr.sender(&key)])
            } else if addressee::is_ticket(st.as_deref()) {
                // a ticket's requester asked for it (SJ-10); D46: a ticket a system opened without one, its `From:` (the system or
                // queue as written); D49: else the ticket's group or queue (never its assignee: a person it was routed to)
                crate::requester::readable([
                    adr.ticket_fields(&key).and_then(|t| t.requester),
                    adr.sender(&key),
                    adr.header_field(&key, "Group"),
                ])
            } else if crate::chat::is_chat(st.as_deref()) {
                // D46: a chat ask was put by the author of the message that holds it, else the conversation's `From:`
                crate::requester::readable([adr.message_author(&key, quote), adr.sender(&key)])
            } else {
                None
            }
        };
        let asker = |r: &Value| -> Option<String> {
            let m = r.as_object()?;
            let key = row_doc(m);
            let quote = m.get("quote").and_then(Value::as_str).unwrap_or("");
            let mk = format!("{key}\u{1f}{}", cslice(quote, 0, 60));
            if let Some(v) = asked_memo.borrow().get(&mk) {
                return v.clone();
            }
            let v = asker_of_doc(&key, quote);
            asked_memo.borrow_mut().insert(mk, v.clone());
            v
        };
        // QB-1: the rows the commitment corrections hid as duplicates, under the record they duplicate (the end of the `canonical` chain)
        let mut hidden_copies: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let side = rt.corrections().by_id();
        for (rid, c) in side {
            let mut cur = c
                .get("canonical")
                .and_then(Value::as_str)
                .filter(|x| !x.is_empty());
            let mut root = None;
            let mut steps = 0;
            while let Some(x) = cur {
                root = Some(x);
                steps += 1;
                if steps > 64 {
                    break;
                }
                cur = side
                    .get(x)
                    .and_then(|n| n.get("canonical"))
                    .and_then(Value::as_str)
                    .filter(|y| !y.is_empty() && *y != x);
            }
            if let Some(r) = root.filter(|r| *r != rid) {
                hidden_copies.entry(r.to_string()).or_default().push(rid.clone());
            }
        }
        // AC-1..AC-3: what later records, threads and meetings show about each ask (derived here, nothing stored)
        let mine = crate::evidence::rec_ids(&found);
        // AW-1: the open actions of other people that the reader requested (stated by the reader, a request in the record's words), only
        // when asked for; marked `_waiting`, never one ask with the reader's own rows
        if o.include_waiting {
            let res = query(
                &json!({"stated_by": person, "kind": ["action"], "status": ["open"], "text": arg("text"),
                                "as_of": as_of, "suggest": false, "order": "due",
                                "_all_rows": true}),
            )?;
            let page = res["commitments"].as_array().cloned().unwrap_or_default();
            for mut r in page {
                let g = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                let osurf = g("owner_surface");
                let oe = r
                    .get("owner_entity_id")
                    .and_then(Value::as_str)
                    .filter(|e| !e.is_empty());
                if osurf.trim().is_empty()
                    || oe.is_some_and(|e| me.contains(e))
                    || is_me(&osurf)
                    || !crate::waiting::is_request(&g("text"), &g("quote"), &is_me)
                {
                    continue;
                }
                if let Some(m) = r.as_object_mut() {
                    m.insert("_waiting".into(), json!(true));
                }
                found.push(r);
            }
        }
        let derive =
            owner.and_then(|ow| crate::evidence::StoreDerive::new(rt, adr, ow, me.clone(), mine, &as_of));
        let derive: &dyn my_asks::Derive = match &derive {
            Some(d) => d,
            None => &my_asks::NoDerive,
        };
        let l = Rc::new(my_asks::view_all(
            &found,
            &me,
            &is_me,
            &asker,
            day,
            &o,
            &hidden_copies,
            derive,
        ));
        if let Some(k) = memo {
            ASKS_VIEW.with(|m| *m.borrow_mut() = Some((k.to_string(), Rc::clone(&l))));
        }
        l
    };
    let body = my_asks::page(&listed, &o);
    let mut out = Map::new();
    out.insert("person".into(), json!(person));
    out.insert("as_of".into(), json!(as_of));
    for k in ["asks", "counts"] {
        out.insert(k.into(), body.get(k).cloned().unwrap_or(Value::Null));
    }
    if let Some(n) = body.get("overdue_older") {
        out.insert("overdue_older".into(), n.clone()); // ORD-1
    }
    for k in [
        "total",
        "collapsed",
        "truncated",
        "next_cursor",
        "offset",
        "own",
        "listed",
    ] {
        out.insert(k.into(), body.get(k).cloned().unwrap_or(Value::Null));
    }
    Ok(Value::Object(out))
}

/// Operation `commitments.asks` over a retriever: the owner policy of its workspace, `commitments.query` of `tks-engine`.
pub fn commitments_asks(rt: &Retriever<'_>, today: &str, args: &Map<String, Value>) -> Result<Value> {
    let pol = owner_policy(rt.store, rt.catalog.docs_dir().and_then(Path::parent));
    let cache = AnswerCache::open(rt, &pol, today, args);
    if let Some(v) = cache.as_ref().and_then(AnswerCache::get) {
        return Ok(v);
    }
    // the retriever's lookup answers every ask row at once: from the disk cache, the rest computed in parallel (and saved)
    let view: Map<String, Value> = args
        .iter()
        .filter(|(k, _)| !PAGE_ARGS.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    // the connection's own change counter (any write of this process or a commit of another), with the inputs of the answers file
    let memo = rt
        .store
        .change_token()
        .map(|t| format!("{t}|{}", AnswerCache::inputs_key(rt, &pol, today, &view)));
    // DG-R (debt5-fix D6F-6): a page of a view this thread holds needs no addressee answers, so the bulk lookup (about 90 ms on the
    // live copy, every page) runs only when the view is built
    let held = memo
        .as_deref()
        .is_some_and(|k| ASKS_VIEW.with(|m| m.borrow().as_ref().is_some_and(|(key, _)| key == k)));
    let _ = rt.addressees().active();
    let live = LIVE.with(|l| l.borrow().get(rt.store.path()).and_then(std::rc::Weak::upgrade));
    if let Some(a) = &live
        && !held
    {
        a.prewarm(rt.store);
    }
    let own;
    let adr: &Addressees = if let Some(a) = &live {
        a
    } else {
        own = Addressees::new(rt, &pol)?;
        &own
    };
    let q = |kw: &Value| tks_engine::read::commitments_query(rt, kw);
    let out = open_asks_memo(rt, adr, &q, today, args, memo.as_deref())?;
    if let Some(c) = &cache {
        c.put(&out);
    }
    Ok(out)
}

/// Whole answers of `commitments.asks` for the next process (`<database dir>/cache/asks.rs.bin`, the newest [`ANSWERS_KEPT`]): keyed by the
/// code, the size and time of the database, its write-ahead log, the manifest, `workspace.json` and the corrections sidecar, the owner
/// policy, the clock's day and the arguments. Any write, any new document or policy change makes a new key.
struct AnswerCache {
    file: PathBuf,
    key: String,
}

const ANSWERS_KEPT: usize = 16;

impl AnswerCache {
    fn open(rt: &Retriever<'_>, pol: &OwnerPolicy, today: &str, args: &Map<String, Value>) -> Option<Self> {
        let file = tks_engine::read::cache_file(rt.store, "asks")?;
        Some(Self {
            file,
            key: Self::inputs_key(rt, pol, today, args),
        })
    }

    /// The hash of every input of an answer: the code, the database state, the manifest, `workspace.json`, the corrections
    /// sidecar, the owner policy, the day and the arguments.
    fn inputs_key(rt: &Retriever<'_>, pol: &OwnerPolicy, today: &str, args: &Map<String, Value>) -> String {
        let db = Path::new(rt.store.path());
        let corpus = rt.catalog.docs_dir().and_then(Path::parent);
        let root = workspace_root(rt.store, corpus);
        let side = tks_engine::read::cache_dir(rt.store).map(|d| {
            d.parent()
                .map_or(d.clone(), Path::to_path_buf)
                .join("commitment_fixes.json")
        });
        let mut sorted: Vec<(&String, &Value)> = args.iter().collect();
        sorted.sort_by_dyn(|a, b| a.0.cmp(b.0));
        let parts = [
            tks_search::bin::code_key(),
            db.display().to_string(),
            // the database state (its per-table counters, else the database files: `read::db_files_key`, LV-2)
            tks_engine::read::db_files_key(rt.store).unwrap_or_else(|| "-".to_string()),
            file_stat(corpus.map(|c| c.join("manifest.json")).as_deref()),
            file_stat(root.map(|r| r.join("workspace.json")).as_deref()),
            file_stat(side.as_deref()),
            format!("{:?}|{:?}", pol.owner, pol.owner_roles),
            today.to_string(),
            serde_json::to_string(&sorted).unwrap_or_default(),
        ];
        let refs: Vec<&str> = parts.iter().map(String::as_str).collect();
        format!("{:016x}{:016x}", hash64(&refs), hash64(&refs[1..]))
    }

    fn entries(&self) -> Vec<(String, String)> {
        let Ok(buf) = std::fs::read(&self.file) else {
            return Vec::new();
        };
        let Some(mut r) = tks_search::bin::Reader::open(&buf, &asks_magic()) else {
            return Vec::new();
        };
        let Some(n) = r.usize() else { return Vec::new() };
        let mut out = Vec::new();
        for _ in 0..n.min(ANSWERS_KEPT) {
            let (Some(k), Some(v)) = (r.str(), r.str()) else {
                return Vec::new();
            };
            out.push((k, v));
        }
        out
    }

    fn get(&self) -> Option<Value> {
        self.entries()
            .into_iter()
            .find(|(k, _)| *k == self.key)
            .and_then(|(_, v)| tks_core::json::parse_str(&v).ok())
    }

    fn put(&self, v: &Value) {
        let mut all = self.entries();
        all.retain(|(k, _)| *k != self.key);
        all.insert(0, (self.key.clone(), v.to_string()));
        all.truncate(ANSWERS_KEPT);
        let mut w = tks_search::bin::Writer::new();
        w.usize(all.len());
        for (k, x) in &all {
            w.str(k);
            w.str(x);
        }
        tks_search::bin::write_file(&self.file, &w.finish(&asks_magic()));
    }
}

/// A message of a thread document as the closure reads it (WP3-3: from [`tks_dates::correspondence::top_messages`], the splitter
/// tks-threads reads too; RAS-1's own header regex is gone): byte offsets, the author (address removed) and a sortable time.
struct Msg {
    start: usize,
    body: usize,
    end: usize,
    author: String,
    ts: String,
}

/// The messages of a thread document in text order, the description and headers without an author or a time left out (`[]` for a
/// document with no message headers).
/// RAS-1: the message of a thread that holds a quote. RAS-1 keeps the first place in the whole body (AK-5: placing it after the
/// header moves 7 asks per copy to `answered`, one of them on an unrelated `Lol`: RAS-1 takes any later message of the reader as the
/// answer). RX-4: a chat's `Subject:` repeats the start of its first message, so that first place can be in the header, outside every
/// message: the quote is then read in its message (AK-5's place, the first one after the header lines).
fn message_at(body: &str, msgs: &[Msg], quote: &str) -> Option<usize> {
    let within = |b: usize| msgs.iter().position(|m| m.start <= b && b < m.end);
    within(locate::locate(body, quote, locate::Policy::BodyFirst)?.byte)
        .or_else(|| within(locate::locate(body, quote, locate::Policy::AfterHeader)?.byte))
}

fn thread_messages(body: &str, blocks: &[Block]) -> Vec<Msg> {
    tks_dates::correspondence::top_messages(body, blocks)
        .into_iter()
        .filter(|m| !m.description)
        .filter_map(|m| {
            Some(Msg {
                start: m.byte_start,
                body: m.byte_body,
                end: m.byte_end,
                author: m
                    .author
                    .map(|a| strip(&a).to_string())
                    .filter(|a| !a.is_empty())?,
                ts: m.ts?,
            })
        })
        .collect()
}

/// a10-resid TG-1: after the reader's reply `bi`, does the asker of message `ai` say the item is still open ([`crate::sid::still_open`],
/// in the message's own part, a question says nothing), with no later message of the asker reporting it finished? A sentence counts
/// when it is about the item: it shares an item word ([`crate::closure::item_words`]) with the ask, or its subject is the item itself
/// (`It`, `This`, `That`, `This one`).
fn asker_says_open(body: &str, msgs: &[Msg], ai: usize, bi: usize, ask_words: &str) -> bool {
    let ask = &msgs[ai];
    let skip = crate::closure::item_words(&ask.author, &|_| false);
    let words = crate::closure::item_words(ask_words, &|s| skip.contains(s));
    let mut after: Vec<&Msg> = msgs
        .iter()
        .filter(|m| m.author == ask.author && m.ts > msgs[bi].ts)
        .collect();
    after.sort_by_dyn(|a, b| a.ts.cmp(&b.ts));
    let mut open = false;
    for m in after {
        for sent in crate::chat::sentences(&crate::chat::own_part(&body[m.body..m.end])) {
            if sent.trim_end().ends_with('?') {
                continue;
            }
            let about = ITEM_SUBJECT.found(&sent)
                || !crate::closure::item_words(&sent, &|s| skip.contains(s)).is_disjoint(&words);
            if !about {
                continue;
            }
            if crate::sid::still_open(&sent) {
                open = true;
            } else if crate::closure::says_completed(&sent) || crate::closure::bare_completion(&sent) {
                open = false;
            }
        }
    }
    open
}

/// TG-1: a sentence whose subject is the item itself (`It is still open`, `hmm it's still open`, `This one is still pending`).
/// debt9-fix TG-SUBJ: the pronoun starts the sentence (after at most one interjection), so a pronoun of another clause (`The other
/// ticket, it is still open.`, `the part that is still waiting on ...`) is not the item.
static ITEM_SUBJECT: crate::py::Rx = crate::py::Rx::new(
    r"^\W*(?:(?:hmm+|ok|okay|well|ah|oh|so|yeah)[,.!]?\s+)?(?:it|this|that)(?:\s+one)?(?:\s+is|\s+was|'s|’s|s)?\s+still\b",
    true,
);

/// ax2 RAS-2: does the reader's reply `i` answer the ask of message `ai`? A QUESTION (a `?`, not a request form: `can you`, `please`,
/// `let me know`) is answered only by a reply that shares an item word with it (stems of the content words; the words of the asker's,
/// the replier's and the reader's names left out), or by an explicit answer form ([`crate::chase::answer_form`]) in the very next
/// message after it (not after the asker's own later messages, which may ask something else).
/// ax3 RAS-7: a reply that only agrees to a request or only puts an ask off ([`crate::chase::only_defers`]: `sure`, `will do`, `I
/// will look at it today`, `let me check`) answers nothing: agreeing to do it keeps it open (an agreement is an answer only to a
/// question, so it counts when the sentence that holds the quote ends in `?` and has no request form). And a REQUEST (a request
/// form, or no `?`) keeps RAS-1's reading (any later reply of the reader) only until the asker asks something else: a reply after
/// the asker's own later question or request (a `?` or a request form) answers that one, unless it shares an item word with this one.
fn about_ask(body: &str, msgs: &[Msg], ai: usize, i: usize, row: &Row, forms: &[String]) -> bool {
    let quote = row.get("quote").and_then(Value::as_str).unwrap_or("");
    let request = !quote.contains('?') || crate::closure::requests(quote);
    // debt8-fix RAS-Q: the reply's own words (chat::own_part, OWN-1's one reader), not the quoted question below it
    let reply = crate::chat::own_part(&body[msgs[i].body..msgs[i].end]);
    if crate::chase::only_defers(
        &reply,
        request && !asked_as_question(&body[msgs[ai].body..msgs[ai].end], quote),
    ) {
        return false;
    }
    let ask = &msgs[ai];
    let stems = |t: &str, drop: &[&str]| -> std::collections::HashSet<String> {
        let gone: std::collections::HashSet<String> = drop.iter().flat_map(|a| content_words(a)).collect();
        content_words(t)
            .into_iter()
            .filter(|w| !gone.contains(w))
            .map(|w| tks_search::tokens::stem(&w))
            .collect()
    };
    let mut drop: Vec<&str> = forms.iter().map(String::as_str).collect();
    drop.push(ask.author.as_str());
    let text = row.get("text").and_then(Value::as_str).unwrap_or("");
    let item_words = stems(&format!("{text} {quote}"), &drop);
    drop.push(msgs[i].author.as_str());
    if !stems(&reply, &drop).is_disjoint(&item_words) {
        return true;
    }
    if request {
        // RAS-7: the asker asked something else between this ask and the reply
        let asked_again = msgs.iter().any(|m| {
            m.author == ask.author && m.ts > ask.ts && m.ts < msgs[i].ts && {
                let own = crate::chat::own_part(&body[m.body..m.end]);
                own.contains('?') || crate::closure::requests(&own)
            }
        });
        return !asked_again;
    }
    let next = (0..msgs.len())
        .filter(|&k| msgs[k].ts > ask.ts)
        .min_by(|&a, &b| msgs[a].ts.cmp(&msgs[b].ts).then(a.cmp(&b)));
    next == Some(i) && crate::chase::answer_form(&reply)
}

/// ax3 RAS-7: the reader's latest message in the thread after the ask (no chase, no reaction) only puts it off (`OK will look at it
/// later`): the ask is still open, so no earlier reply answers it (an earlier `approved the other ticket` would otherwise be taken
/// for its answer).
fn last_word_defers(body: &str, msgs: &[Msg], later: &[usize], mine: &dyn Fn(&usize) -> bool) -> bool {
    later
        .iter()
        .filter(|i| {
            let text = &body[msgs[**i].body..msgs[**i].end];
            mine(i) && !crate::chase::chases(text) && !crate::chase::reaction_only(text)
        })
        .max_by_key(|&&i| &msgs[i].ts)
        .is_some_and(|&i| {
            crate::chase::only_defers(&crate::chat::own_part(&body[msgs[i].body..msgs[i].end]), false)
        })
}

/// ax3 RAS-7: does the sentence of the ask's message that holds the quote end in `?` with no request form (`Do you want to keep our
/// sync today? ...` when the quote stops before the `?`)? The quote itself when it is not found in the message.
fn asked_as_question(message: &str, quote: &str) -> bool {
    let span = message.find(quote).map_or_else(
        || quote.to_string(),
        |p| {
            let tail = &message[p + quote.len()..];
            let end = tail.find(['\n', '.', '!']).unwrap_or(tail.len());
            format!("{quote}{}", &tail[..end])
        },
    );
    span.contains('?') && !crate::closure::requests(&span)
}

/// The content words of a text for the "related record" test: lower-cased runs of letters and digits of four characters or more.
fn content_words(t: &str) -> std::collections::HashSet<String> {
    t.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 4)
        .map(str::to_lowercase)
        .filter(|w| !COMMON.split(' ').any(|c| c == w))
        .collect()
}

/// Words too common to relate two records.
const COMMON: &str = "that this with from have will been were they them their there what when where which would could should also into about after before more than then once team teams asked please today week need needs done update updated";

/// The first line of a message's own text that says something (no greeting, no quoted line, no empty line), at most 200 characters.
fn first_line(text: &str) -> Option<String> {
    for ln in text.lines() {
        let l = strip(ln);
        if l.chars().count() < 3 || l.starts_with('>') || addressee::salutation(l).is_some() {
            continue;
        }
        return Some(cslice(l, 0, 200));
    }
    None
}

/// `my_asks.render(result)`.
#[must_use]
pub fn format_asks(result: &Value) -> String {
    my_asks::render(result)
}

#[cfg(test)]
mod closure_tests {
    use super::*;

    const THREAD: &str = "Subject: Rollout\nFrom: Rask, Tomo <tomo@example.com>\n\n--- Varga, Ines <ivarga@example.com> @ 2026-03-04T10:00:00Z\nHi Tomo,\n\nWe are waiting on the vendor; I will approve once they answer.\n\n--- Rask, Tomo <tomo@example.com> @ 2026-03-02T09:00:00Z\nHi Ines,\nCan you approve the rollout plan by Friday?\n\n2026-03-05 08:00:00 PST (GMT-0800) lund commented:\nThe vendor answered.\n";

    #[test]
    fn thread_messages_split_separators() {
        let split = |t: &str| thread_messages(t, &correspondence_blocks(t, &Value::Null));
        let m = split(THREAD);
        let got: Vec<(&str, &str)> = m.iter().map(|x| (x.author.as_str(), x.ts.as_str())).collect();
        // WP3-3: the timestamp-first comment line is a message of the shared splitter (tks-dates `COMMENT_TS_FIRST`)
        assert_eq!(
            got,
            [
                ("Varga, Ines", "2026-03-04T10:00:00"),
                ("Rask, Tomo", "2026-03-02T09:00:00"),
                ("lund", "2026-03-05T08:00:00"),
            ]
        );
        assert!(THREAD[m[1].start..m[1].end].contains("Can you approve"));
        assert!(!THREAD[m[1].start..m[1].end].contains("lund commented"));
        assert_eq!(
            first_line(&THREAD[m[0].body..m[0].end]).as_deref(),
            Some("We are waiting on the vendor; I will approve once they answer.")
        );
        assert!(split("no headers here\n").is_empty());
        assert!(content_words("Approve the rollout plan").contains("rollout"));
        assert!(!content_words("please update the team").contains("team"));
    }
}
