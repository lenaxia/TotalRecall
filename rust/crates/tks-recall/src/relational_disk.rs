//! GI-1 (g1-index): the relational index on disk for the next process, `<cache dir>/rs-<version>/relational_index.rs.bin`.
//!
//! A cold CLI process with `policies.recall.relational_block` on paid the whole index build (about 0.14 s of queries, regexes and
//! word hashing on 1,163 documents). The file holds everything [`Index::load_db`] derives from the store; the patterns of persons
//! are compiled again from the registry part, and the lazy parts (entity counts, entity patterns, login anchors) start empty as in
//! a fresh build. It is keyed as every read cache of this binary ([`tks_engine::read::db_files_key`]: the code key and the per-table
//! counters of [`tks_engine::read::read_token`], else the size and time of the database and its write-ahead log), so any write to a
//! table the index reads (a document, a revision, the registry: a split, an alias removal, an undo; the commitments) is a new key and
//! the file is ignored and rewritten. It lives in the versioned directory the backups leave out (CA-2) and is removed with it
//! (MV-1). Nothing calls this while the switch is off ([`super::relational`] answers `null` first).

use super::{ByDoc, Com, Doc, DocSets, Ent, Index, Part};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use tks_core::SortDyn;
use tks_sdk::{Tks, TksError};
use tks_search::bin::{Reader, Writer};
use tks_store::Store as _;

/// The cache name (`relational_index.rs.bin`).
pub const NAME: &str = "relational_index";
/// The format of the body; part of the key.
const FORMAT: &str = "g1ix1";

static DISK_HITS: AtomicUsize = AtomicUsize::new(0);
static DB_BUILDS: AtomicUsize = AtomicUsize::new(0);

/// `(indexes read from the file, indexes built from the store)` by this process (tests).
#[must_use]
pub fn stats() -> (usize, usize) {
    (DISK_HITS.load(Ordering::SeqCst), DB_BUILDS.load(Ordering::SeqCst))
}

/// The file and the key of the store now (`None`: no cache directory, `TKS_INDEX_CACHE=0`, no database file, or inside a unit of
/// work), and the corpus directory.
fn where_and_key(tks: &Tks) -> Result<(Option<(std::path::PathBuf, String)>, std::path::PathBuf), TksError> {
    tks.with_dispatcher(|x| {
        let st = &x.tks.store;
        let at = if st.in_write_unit() {
            None
        } else {
            tks_engine::read::cache_file(st, NAME).zip(tks_engine::read::db_files_key(st))
        };
        (at, x.tks.ws.corpus_dir.clone())
    })
}

/// The index of the store: the file when its key is the store's, else built from the store (and written when no write landed while
/// it was built).
pub(super) fn load(tks: &Tks) -> Result<Index, TksError> {
    let (at, corpus_dir) = where_and_key(tks)?;
    if let Some((path, fk)) = &at {
        let key = format!("{NAME}|{FORMAT}|{fk}");
        if let Some(ix) = std::fs::read(path)
            .ok()
            .and_then(|buf| decode(&buf, &key, &corpus_dir))
        {
            DISK_HITS.fetch_add(1, Ordering::SeqCst);
            return Ok(ix);
        }
    }
    let ix = Index::load_db(tks)?;
    DB_BUILDS.fetch_add(1, Ordering::SeqCst);
    if let Some((path, fk)) = at {
        // a write that landed while it was built: the index may hold it, the key does not; the next process builds it again
        if where_and_key(tks)?.0.is_some_and(|(_, k)| k == fk) {
            tks_search::bin::write_file(&path, &encode(&ix, &format!("{NAME}|{FORMAT}|{fk}")));
        }
    }
    Ok(ix)
}

fn put_u64s(w: &mut Writer, v: &[u64]) {
    let mut b = Vec::with_capacity(v.len() * 8);
    for x in v {
        b.extend_from_slice(&x.to_le_bytes());
    }
    w.bytes(&b);
}

fn get_u64s(r: &mut Reader<'_>) -> Option<Vec<u64>> {
    let b = r.bytes()?;
    if b.len() % 8 != 0 {
        return None;
    }
    Some(
        b.as_chunks::<8>()
            .0
            .iter()
            .map(|c| u64::from_le_bytes(*c))
            .collect(),
    )
}

fn put_usizes(w: &mut Writer, v: &[usize]) {
    w.usize(v.len());
    for x in v {
        w.usize(*x);
    }
}

fn get_usizes(r: &mut Reader<'_>) -> Option<Vec<usize>> {
    let n = r.usize()?;
    let mut v = Vec::with_capacity(n.min(1 << 24));
    for _ in 0..n {
        v.push(r.usize()?);
    }
    Some(v)
}

fn put_bydoc(w: &mut Writer, b: &ByDoc) {
    put_usizes(w, &b.order);
    for d in &b.order {
        put_usizes(w, b.get(*d));
    }
}

fn get_bydoc(r: &mut Reader<'_>, docs: usize) -> Option<ByDoc> {
    let order = get_usizes(r)?;
    let mut rows = HashMap::with_capacity(order.len());
    for d in &order {
        if *d >= docs || rows.insert(*d, get_usizes(r)?).is_some() {
            return None;
        }
    }
    Some(ByDoc { order, rows })
}

/// Keys in sorted order: the same index writes the same bytes.
fn sorted<K: Ord + Clone, V>(m: &HashMap<K, V>) -> Vec<K> {
    let mut k: Vec<K> = m.keys().cloned().collect();
    k.sort_dyn();
    k
}

#[allow(clippy::too_many_lines)] // one field after another
fn encode(ix: &Index, key: &str) -> Vec<u8> {
    let mut w = Writer::new();
    w.usize(ix.docs.len());
    for d in &ix.docs {
        w.text(&d.id);
        w.text(&d.text);
        w.str(&d.date);
        w.text(&d.title);
        w.str(&d.kind);
    }
    w.usize(ix.ents.len());
    for e in &ix.ents {
        w.str(&e.id);
        w.str(&e.type_id);
        w.str(&e.name);
        w.strs(&e.forms);
    }
    put_usizes(&mut w, &ix.persons);
    let first = sorted(&ix.first);
    w.usize(first.len());
    for k in first {
        w.str(&k);
        w.usize(ix.first[&k]);
    }
    let part = sorted(&ix.part);
    w.usize(part.len());
    for k in part {
        w.str(&k);
        let p = &ix.part[&k];
        w.usize(p.order.len());
        for (d, ev) in &p.order {
            w.usize(*d);
            w.text(ev);
        }
    }
    w.strs(&ix.surf_keys);
    w.usize(ix.coms.len());
    for c in &ix.coms {
        w.str(&c.kind);
        w.text(&c.text);
        w.str(&c.status);
        w.str(&c.stated_by);
    }
    for m in [&ix.own, &ix.stated] {
        let ks = sorted(m);
        w.usize(ks.len());
        for k in ks {
            w.usize(k);
            put_bydoc(&mut w, &m[&k]);
        }
    }
    let ks = sorted(&ix.subj);
    w.usize(ks.len());
    for k in ks {
        w.str(&k);
        put_bydoc(&mut w, &ix.subj[&k]);
    }
    for s in &ix.sets {
        put_u64s(&mut w, &s.toks);
        put_u64s(&mut w, &s.runs);
        w.usize(s.heads.len());
        for (a, b) in &s.heads {
            w.usize(*a);
            w.usize(*b);
        }
    }
    w.usize(ix.hub_df);
    for fs in &ix.ent_forms {
        w.usize(fs.len());
        for (f, h) in fs {
            w.str(f);
            w.bool(h.is_some());
            w.u64(h.unwrap_or(0));
        }
    }
    w.finish(key)
}

#[allow(clippy::too_many_lines, clippy::many_single_char_names)] // the mirror of `encode`; r reader, n count, d document, m map, k key
fn decode(buf: &[u8], key: &str, corpus_dir: &std::path::Path) -> Option<Index> {
    let mut r = Reader::open(buf, key)?;
    let n = r.usize()?;
    let mut docs = Vec::with_capacity(n.min(1 << 24));
    let mut doc_ix = HashMap::with_capacity(n.min(1 << 24));
    for i in 0..n {
        let d = Doc {
            id: r.text()?,
            text: r.text()?,
            date: r.str()?,
            title: r.text()?,
            kind: r.str()?,
        };
        doc_ix.insert(d.id.clone(), i);
        docs.push(d);
    }
    let n = r.usize()?;
    let mut ents = Vec::with_capacity(n.min(1 << 24));
    for _ in 0..n {
        ents.push(Ent {
            id: r.str()?,
            type_id: r.str()?,
            name: r.str()?,
            forms: r.strs()?,
        });
    }
    let persons = get_usizes(&mut r)?;
    if persons.iter().any(|p| *p >= ents.len()) {
        return None;
    }
    let n = r.usize()?;
    let mut first = HashMap::with_capacity(n.min(1 << 24));
    for _ in 0..n {
        let k = r.str()?;
        first.insert(k, r.usize()?);
    }
    let n = r.usize()?;
    let mut part = HashMap::with_capacity(n.min(1 << 24));
    for _ in 0..n {
        let k = r.str()?;
        let m = r.usize()?;
        let mut p = Part {
            order: Vec::with_capacity(m.min(1 << 24)),
            seen: HashSet::new(),
        };
        for _ in 0..m {
            let d = r.usize()?;
            let ev = r.text()?;
            if d >= docs.len() || !p.seen.insert(d) {
                return None;
            }
            p.order.push((d, ev));
        }
        part.insert(k, p);
    }
    let surf_keys = r.strs()?;
    let n = r.usize()?;
    let mut coms = Vec::with_capacity(n.min(1 << 24));
    for _ in 0..n {
        coms.push(Com {
            kind: r.str()?,
            text: r.text()?,
            status: r.str()?,
            stated_by: r.str()?,
        });
    }
    let mut by_ent = Vec::with_capacity(2);
    for _ in 0..2 {
        let n = r.usize()?;
        let mut m = HashMap::with_capacity(n.min(1 << 24));
        for _ in 0..n {
            let k = r.usize()?;
            m.insert(k, get_bydoc(&mut r, docs.len())?);
        }
        by_ent.push(m);
    }
    let stated = by_ent.pop()?;
    let own = by_ent.pop()?;
    let n = r.usize()?;
    let mut subj = HashMap::with_capacity(n.min(1 << 24));
    for _ in 0..n {
        let k = r.str()?;
        subj.insert(k, get_bydoc(&mut r, docs.len())?);
    }
    let mut sets = Vec::with_capacity(docs.len());
    for d in &docs {
        let toks = get_u64s(&mut r)?;
        let runs = get_u64s(&mut r)?;
        let m = r.usize()?;
        let mut heads = Vec::with_capacity(m.min(1 << 24));
        for _ in 0..m {
            let (a, b) = (r.usize()?, r.usize()?);
            if a > b || b > d.text.len() || !d.text.is_char_boundary(a) || !d.text.is_char_boundary(b) {
                return None;
            }
            heads.push((a, b));
        }
        sets.push(DocSets { toks, runs, heads });
    }
    let hub_df = r.usize()?;
    let mut ent_forms = Vec::with_capacity(ents.len());
    for _ in 0..ents.len() {
        let m = r.usize()?;
        let mut fs = Vec::with_capacity(m.min(1 << 24));
        for _ in 0..m {
            let f = r.str()?;
            let has = r.bool()?;
            let h = r.u64()?;
            fs.push((f, has.then_some(h)));
        }
        ent_forms.push(fs);
    }
    if !r.done() {
        return None;
    }
    let (p_full, p_short) = Index::person_forms(&ents, &persons);
    Some(Index {
        docs,
        doc_ix,
        ents,
        persons,
        first,
        p_full,
        p_short,
        part,
        surf_keys,
        coms,
        own,
        stated,
        subj,
        anchors_file: corpus_dir.join("anchors").join("docs.json"),
        login_anch: OnceLock::new(),
        sets,
        hub_df,
        edf: Mutex::new(HashMap::new()),
        ent_forms,
        ent_pats: Mutex::new(HashMap::new()),
    })
}
