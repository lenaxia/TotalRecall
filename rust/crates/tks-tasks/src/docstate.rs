//! What `tasks.status / plan / next` need from a document's multi-pass state, cached per document (port of `tks/docstate.py`, IS-2).
//!
//! A record holds the cursor steps of each scope (`steps`), the `tasks.status` counts (`status`) and the text digest (`sha`), under a
//! KEY made of stat calls only: the manifest entry, the document text file, the state directory `passes/<doc>/`, the revision's state
//! directory and its step directories. Every writer of the state writes by atomic rename or deletes files, which changes the mtime of
//! the directory, so a change of the inputs changes the key. A key with an mtime younger than 2 seconds is not trusted (computed every
//! time until it settles). The configuration is part of the cache header. A cached record is exactly what the uncached computation
//! returns for the same files, so results never depend on the cache.
//!
//! The cache is a SQLite file, `<passes base>/cache/docstate-rs.sqlite` (derived, safe to delete; separate from the reference's
//! `docstate.sqlite`, whose keys are computed by Python), loaded once per process and re-read when another connection committed.

use crate::session::{Result, Session};
use crate::tasks::Tasks;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tks_core::SortDyn;

const VERSION: &str = "ds2-rs";
const STEP_DIRS: [&str; 3] = ["pass2", "pass3", "relations"];
const RACY_NS: i128 = 2_000_000_000;
/// documents whose keys are prefetched together
const WINDOW: usize = 1024;

struct Mem {
    cfg: String,
    con: Option<rusqlite::Connection>,
    dv: Option<i64>,
    docs: HashMap<String, Arc<Value>>,
    new: HashMap<String, Arc<Value>>,
    /// manifest entry digests of the manifest object `meta_of` (its address)
    meta_of: usize,
    meta: HashMap<String, String>,
}

fn mems() -> &'static Mutex<HashMap<PathBuf, Mem>> {
    static CELL: std::sync::OnceLock<Mutex<HashMap<PathBuf, Mem>>> = std::sync::OnceLock::new();
    CELL.get_or_init(|| Mutex::new(HashMap::new()))
}

fn digest(v: &Value) -> String {
    tks_store::sha256_hex(tks_workspace::canon(v).as_bytes())[..16].to_string()
}

fn connect(path: &Path, cfg: &str, writable: bool) -> Option<rusqlite::Connection> {
    if writable {
        std::fs::create_dir_all(path.parent()?).ok()?;
        let con = rusqlite::Connection::open(path).ok()?;
        con.busy_timeout(std::time::Duration::from_secs(10)).ok()?;
        let _ = con.pragma_update(None, "journal_mode", "WAL");
        let _ = con.pragma_update(None, "synchronous", "OFF"); // a cache: a lost write costs a recomputation
        con.execute_batch(
            "CREATE TABLE IF NOT EXISTS meta (name TEXT PRIMARY KEY, value TEXT NOT NULL);\
             CREATE TABLE IF NOT EXISTS docstate (doc_id TEXT PRIMARY KEY, rec TEXT NOT NULL);",
        )
        .ok()?;
        let have: Option<String> = con
            .query_row("SELECT value FROM meta WHERE name='cfg'", [], |r| r.get(0))
            .ok();
        if have.as_deref() != Some(cfg) {
            con.execute("DELETE FROM docstate", []).ok()?;
            con.execute(
                "INSERT INTO meta (name, value) VALUES ('cfg', ?1) ON CONFLICT (name) DO UPDATE SET value = excluded.value",
                [cfg],
            )
            .ok()?;
        }
        return Some(con);
    }
    if !path.exists() {
        return None;
    }
    let con = rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    let have: Option<String> = con
        .query_row("SELECT value FROM meta WHERE name='cfg'", [], |r| r.get(0))
        .ok();
    (have.as_deref() == Some(cfg)).then_some(con)
}

/// How many threads parse records and stat documents (the work is a few thousand small independent items).
fn threads() -> usize {
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .clamp(1, 8)
}

fn parse_parallel(raw: Vec<(String, String)>) -> HashMap<String, Arc<Value>> {
    let n = threads();
    if n <= 1 || raw.len() < 256 {
        return raw
            .into_iter()
            .filter_map(|(d, r)| tks_core::json::parse_str(&r).ok().map(|v| (d, Arc::new(v))))
            .collect();
    }
    let size = raw.len().div_ceil(n);
    std::thread::scope(|sc| {
        let hs: Vec<_> = raw
            .chunks(size)
            .map(|part| {
                sc.spawn(move || {
                    part.iter()
                        .filter_map(|(d, r)| {
                            tks_core::json::parse_str(r)
                                .ok()
                                .map(|v| (d.clone(), Arc::new(v)))
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        hs.into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    })
}

/// `key(doc_id, meta)` -> `(key, settled)`: the manifest entry digest, then `[ino, mtime_ns, size]` (or null) of the text file, the
/// state directory, the revision directory and its step directories.
fn key_of(passes: &Path, texts: &Path, doc_id: &str, meta: &Value, meta_digest: &str) -> (Value, bool) {
    let rev = tks_engine::revisions::meta_revision(meta);
    let doc_dir = passes.join(doc_id);
    let sdir = if rev <= 1 {
        doc_dir.clone()
    } else {
        doc_dir.join(format!("r{rev}"))
    };
    let file = meta
        .get("file")
        .map_or_else(|| "None".to_string(), tks_core::pyval::py_str);
    let mut paths = vec![texts.join(file), doc_dir];
    if rev > 1 {
        paths.push(sdir.clone());
    }
    paths.extend(STEP_DIRS.iter().map(|x| sdir.join(x)));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i128::try_from(d.as_nanos()).unwrap_or(i128::MAX));
    let mut settled = true;
    // one string: the entry digest, then `ino:mtime_ns:size` or `-` per path (cheap to build and to compare)
    let mut out = String::with_capacity(160);
    out.push_str(meta_digest);
    // paths[1] is the state directory and the rest lie under it: when it is missing they are too (no stat needed)
    let mut gone = false;
    for (n, p) in paths.iter().enumerate() {
        out.push('|');
        if gone {
            out.push('-');
            continue;
        }
        match std::fs::metadata(p) {
            Err(_) => {
                gone = n == 1 || (rev > 1 && n == 2);
                out.push('-');
            }
            Ok(md) => {
                let mt = i128::from(md.mtime()) * 1_000_000_000 + i128::from(md.mtime_nsec());
                if mt > now - RACY_NS {
                    settled = false;
                }
                let _ = write!(out, "{}:{mt}:{}", md.ino(), md.len());
            }
        }
    }
    (Value::String(out), settled)
}

fn manifest_stamp(p: &Path) -> Option<String> {
    let md = std::fs::metadata(p).ok()?;
    let mt = i128::from(md.mtime()) * 1_000_000_000 + i128::from(md.mtime_nsec());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    (mt <= i128::try_from(now).ok()? - RACY_NS).then(|| format!("{}:{mt}:{}", md.ino(), md.len()))
}

/// The per-operation view of the cache (`DocStates(tasks)`).
pub struct DocStates<'t, 'a> {
    t: &'t Tasks<'a>,
    path: PathBuf,
    cfg: String,
    writable: bool,
    passes: PathBuf,
    docs_dir: PathBuf,
    pub manifest: Arc<Map<String, Value>>,
    /// keys computed ahead by [`DocStates::prefetch`] (doc id -> (key, settled))
    pre: std::cell::RefCell<HashMap<String, (Value, bool)>>,
    /// `ino:mtime_ns:size` of manifest.json when it is settled (older than the racy window), else `None`
    mstamp: Option<String>,
    /// the document order of the operation ([`DocStates::expect`]): keys are prefetched a window at a time along it
    order: std::cell::RefCell<(Vec<String>, HashMap<String, usize>)>,
}

impl std::fmt::Debug for DocStates<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocStates")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl<'t, 'a> DocStates<'t, 'a> {
    pub fn new(t: &'t Tasks<'a>) -> Result<Self> {
        let base = t.ws.passes_base();
        let path = base.join("cache").join("docstate-rs.sqlite");
        let writable = !t.store.is_read_only();
        let cfg = digest(&json!([
            VERSION,
            t.cfg.asdict(),
            t.ws.policies.lease.independent_review
        ]));
        let manifest = crate::session::Env { ws: t.ws }.manifest_shared()?;
        let me = Self {
            t,
            path,
            cfg,
            writable,
            passes: base.join("passes"),
            docs_dir: t.ws.corpus_dir.join("docs"),
            manifest,
            pre: std::cell::RefCell::new(HashMap::new()),
            mstamp: manifest_stamp(&t.ws.manifest_path()),
            order: std::cell::RefCell::new((Vec::new(), HashMap::new())),
        };
        me.load();
        Ok(me)
    }

    fn load(&self) {
        let Ok(mut g) = mems().lock() else { return };
        let stale = g.get(&self.path).is_none_or(|m| m.cfg != self.cfg);
        if stale {
            g.insert(
                self.path.clone(),
                Mem {
                    cfg: self.cfg.clone(),
                    con: connect(&self.path, &self.cfg, self.writable),
                    dv: None,
                    docs: HashMap::new(),
                    new: HashMap::new(),
                    meta_of: 0,
                    meta: HashMap::new(),
                },
            );
        }
        let Some(m) = g.get_mut(&self.path) else { return };
        let Some(con) = &m.con else { return };
        let dv: Option<i64> = con.query_row("PRAGMA data_version", [], |r| r.get(0)).ok();
        if dv.is_some() && dv != m.dv {
            let mut raw: Vec<(String, String)> = Vec::new();
            if let Ok(mut st) = con.prepare("SELECT doc_id, rec FROM docstate")
                && let Ok(rows) = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            {
                raw.extend(rows.flatten());
            }
            m.docs = parse_parallel(raw);

            m.dv = dv;
        }
    }

    /// Write the records computed since the last save.
    pub fn save(&self) {
        let Ok(mut g) = mems().lock() else { return };
        let Some(m) = g.get_mut(&self.path) else { return };
        let new = std::mem::take(&mut m.new);
        if new.is_empty() {
            return;
        }
        if self.writable
            && let Some(con) = &mut m.con
        {
            let mut committed = false;
            if let Ok(tx) = con.transaction() {
                let mut ok = true;
                let mut keys: Vec<&String> = new.keys().collect();
                keys.sort_dyn();
                for d in keys {
                    ok &= tx
                            .execute(
                                "INSERT INTO docstate (doc_id, rec) VALUES (?1, ?2) ON CONFLICT (doc_id) DO UPDATE SET rec = excluded.rec",
                                rusqlite::params![d, new[d].to_string()],
                            )
                            .is_ok();
                }
                committed = ok && tx.commit().is_ok();
            }
            if committed {
                // our own commit does not change data_version
                m.dv = con.query_row("PRAGMA data_version", [], |r| r.get(0)).ok();
            }
        }
        m.docs.extend(new);
    }

    /// The digest of a manifest entry, memoised per parsed manifest object (the shared parse).
    fn meta_digest(&self, doc_id: &str, meta: &Value) -> String {
        let addr = Arc::as_ptr(&self.manifest) as usize;
        if let Ok(mut g) = mems().lock()
            && let Some(m) = g.get_mut(&self.path)
        {
            if m.meta_of != addr {
                m.meta_of = addr;
                m.meta.clear();
                // the stored records were keyed under this very manifest file: their entry digests stand (no recomputation)
                // a stored record keyed under this very manifest file (its `ms`) carries the digest of its entry
                if let Some(ms) = &self.mstamp {
                    let seeded: Vec<(String, String)> = m
                        .docs
                        .iter()
                        .filter(|(_, r)| r.get("ms").and_then(Value::as_str) == Some(ms.as_str()))
                        .filter_map(|(d, r)| {
                            Some((d.clone(), r.get("k")?.as_str()?.split('|').next()?.to_string()))
                        })
                        .collect();
                    m.meta.extend(seeded);
                }
            }
            if let Some(d) = m.meta.get(doc_id) {
                return d.clone();
            }
            let d = digest(meta);
            m.meta.insert(doc_id.to_string(), d.clone());
            return d;
        }
        digest(meta)
    }

    fn key(&self, doc_id: &str, meta: &Value) -> (Value, bool) {
        key_of(
            &self.passes,
            &self.docs_dir,
            doc_id,
            meta,
            &self.meta_digest(doc_id, meta),
        )
    }

    /// The documents this operation will `get`, in order: their keys are then prefetched in parallel, `WINDOW` at a time.
    pub fn expect(&self, ids: &[String]) {
        let pos = ids.iter().enumerate().map(|(i, d)| (d.clone(), i)).collect();
        *self.order.borrow_mut() = (ids.to_vec(), pos);
    }

    /// The keys of `ids`, computed in parallel ahead of the `get` calls of one operation (stat calls only; the same key `get` would
    /// compute a moment later).
    pub fn prefetch(&self, ids: &[String]) {
        let n = threads();
        if n <= 1 || ids.len() < 256 {
            return;
        }
        let jobs: Vec<(&String, &Value, String)> = ids
            .iter()
            .filter_map(|d| self.manifest.get(d).map(|m| (d, m, self.meta_digest(d, m))))
            .collect();
        let size = jobs.len().div_ceil(n).max(1);
        let (passes, docs_dir) = (&self.passes, &self.docs_dir);
        let got: Vec<(String, (Value, bool))> = std::thread::scope(|sc| {
            let hs: Vec<_> = jobs
                .chunks(size)
                .map(|part| {
                    sc.spawn(move || {
                        part.iter()
                            .map(|(d, m, md)| ((*d).clone(), key_of(passes, docs_dir, d, m, md)))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            hs.into_iter()
                .flat_map(|h| h.join().unwrap_or_default())
                .collect()
        });
        self.pre.borrow_mut().extend(got);
    }

    /// `get(doc_id, want)` -> `(record, session)`: from the cache under an equal settled key (no session), else computed from a fresh
    /// session, which is returned so the caller need not build another.
    pub fn get(&self, doc_id: &str, want_steps: bool) -> Result<(Arc<Value>, Option<Session<'a>>)> {
        let Some(meta) = self.manifest.get(doc_id) else {
            self.t.session(doc_id)?; // raises NOT_FOUND
            return Err(crate::session::internal(
                "unreachable: the document is not in the manifest",
            ));
        };
        if !self.pre.borrow().contains_key(doc_id) {
            let window: Option<Vec<String>> = {
                let o = self.order.borrow();
                o.1.get(doc_id)
                    .map(|i| o.0[*i..(*i + WINDOW).min(o.0.len())].to_vec())
            };
            if let Some(w) = window {
                self.prefetch(&w);
            }
        }
        let (k, settled) = self
            .pre
            .borrow_mut()
            .remove(doc_id)
            .unwrap_or_else(|| self.key(doc_id, meta));
        let cached: Option<Arc<Value>> = mems().lock().ok().and_then(|g| {
            let m = g.get(&self.path)?;
            m.new.get(doc_id).or_else(|| m.docs.get(doc_id)).cloned()
        });
        let rec = cached.filter(|r| r.get("k") == Some(&k));
        if settled
            && let Some(r) = &rec
            && r.get("status").is_some()
            && (!want_steps || r.get("steps").is_some())
        {
            if let Some(ms) = self
                .mstamp
                .as_deref()
                .filter(|ms| r.get("ms").and_then(Value::as_str) != Some(ms))
            {
                // the key holds the digest of the current entry: note the manifest it is valid under (fresh processes reuse it)
                let mut r2 = (**r).clone();
                r2["ms"] = json!(ms);
                let r2 = Arc::new(r2);
                if let Ok(mut g) = mems().lock()
                    && let Some(m) = g.get_mut(&self.path)
                {
                    m.new.insert(doc_id.to_string(), Arc::clone(&r2));
                }
                return Ok((r2, None));
            }
            return Ok((Arc::clone(r), None));
        }
        let sess = self.t.session(doc_id)?;
        let mut out = Map::new();
        out.insert("sha".into(), json!(sess.sha));
        if settled && let Some(r) = rec.as_deref().and_then(Value::as_object) {
            for x in ["steps", "status"] {
                if let Some(v) = r.get(x) {
                    out.insert(x.into(), v.clone());
                }
            }
        }
        if !out.contains_key("status") {
            // cheap once the session exists; read before the steps (which may adopt a chunking)
            out.insert("status".into(), self.t.status_fields(&sess)?);
        }
        if want_steps && !out.contains_key("steps") {
            out.insert("steps".into(), Value::Object(self.t.steps_of(&sess)?));
        }
        let (k2, settled2) = self.key(doc_id, meta);
        out.insert("k".into(), k2.clone());
        if let Some(ms) = &self.mstamp {
            out.insert("ms".into(), json!(ms));
        }
        let out = Arc::new(Value::Object(out));
        if settled
            && settled2
            && k2 == k
            && let Ok(mut g) = mems().lock()
            && let Some(m) = g.get_mut(&self.path)
        {
            m.new.insert(doc_id.to_string(), Arc::clone(&out));
        }
        Ok((out, Some(sess)))
    }
}
