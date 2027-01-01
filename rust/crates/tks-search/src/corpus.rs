//! Rows, the inverted index and the scoring (`tks/search.py` module docstring 4 to 7).
//!
//! BM25 with an exactly rounded idf: only `+ - * /` and `sqrt`, so every IEEE-754 implementation agrees. The score of a row is
//! the integer `quantise(score, 4)`; floats are never compared.

// the reference converts ints to floats with Python's `/` and `*`: the same IEEE operations, the values are small counts
#![allow(clippy::cast_precision_loss)]

use crate::compound::{PARTICLE_MARK, camel_stems, compound_stems, particle_folds};
use crate::query::{Alt, Parsed, Registry, RegistryView, Unit, expand_units, parse_query_folded};
use crate::tokens::stems;
use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::hash::{BuildHasherDefault, Hasher};

/// FNV-1a: the index's maps hash short stems; `SipHash` (the std default, built against hostile keys) costs more than the whole
/// rest of an index build on them. Iteration order of these maps is never observable (postings are row lists in row order).
#[derive(Debug, Default, Clone, Copy)]
pub struct Fnv(u64);

impl Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        let mut h = if self.0 == 0 {
            0xcbf2_9ce4_8422_2325
        } else {
            self.0
        };
        for b in bytes {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        self.0 = h;
    }
}

type HashMap<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<Fnv>>;
type HashSet<K> = std::collections::HashSet<K, BuildHasherDefault<Fnv>>;
use tks_core::SortDyn;
use tks_core::numeric::quantise;
use tks_core::{Fault, FaultKind};

pub const WEIGHT_BODY: u32 = 1;
pub const WEIGHT_ENTITY: u32 = 2;
pub const WEIGHT_TITLE: u32 = 3;
pub const WEIGHT_CONTEXT: u32 = 1;
/// Score factor of a registry alternative.
pub const EXPANSION_FACTOR: f64 = 0.8;

/// Rank of a row kind in the total order of a result list.
pub const KIND_ORDER: [&str; 4] = ["fact", "staged", "commitment", "document"];

#[must_use]
pub fn kind_order(kind: &str) -> Option<usize> {
    KIND_ORDER.iter().position(|k| *k == kind)
}

/// Mean row length; 1.0 for an empty index (nothing is scored then).
#[must_use]
pub fn avgdl_of(total_dl: i64, n_rows: i64) -> f64 {
    if n_rows != 0 && total_dl != 0 {
        total_dl as f64 / n_rows as f64
    } else {
        1.0
    }
}

/// `sqrt(sqrt((N + 1) / (df + 0.5)))`: a division and two exactly rounded square roots.
pub fn idf_of(n_rows: i64, df: i64) -> Result<f64, Fault> {
    let denominator = df as f64 + 0.5;
    if denominator == 0.0 {
        return Err(Fault::new(FaultKind::Other, "division by zero"));
    }
    let ratio = (n_rows + 1) as f64 / denominator;
    if ratio < 0.0 {
        return Err(Fault::invalid_value("math domain error"));
    }
    Ok(ratio.sqrt().sqrt())
}

/// BM25 part of one stem in one row (k1 = 1.2, b = 0.75, written out so no constant is derived at run time).
pub fn part_of(tf: i64, dl: i64, avgdl: f64, idf: f64) -> Result<f64, Fault> {
    if tf == 0 {
        return Ok(0.0);
    }
    if avgdl == 0.0 {
        return Err(Fault::new(FaultKind::Other, "float division by zero"));
    }
    let tf = tf as f64;
    Ok(idf * ((tf * 2.2) / (tf + 1.2 * (0.25 + 0.75 * (dl as f64 / avgdl)))))
}

/// One indexed row: its term frequencies, length and fields. `kind` and `id` are the reference's strings.
#[derive(Debug, Clone)]
pub struct Row {
    pub kind: String,
    pub id: String,
    dl: u64,
    /// the term frequencies, the fields and the stems that occur in the entity fields but in no body field: built, or decoded from a
    /// cache file when the row is first scored or checked
    extra: std::sync::OnceLock<Extra>,
    /// the encoded [`Extra`] of a row read from a cache file ([`Extra::encode`]), until it is decoded
    raw: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Default)]
struct Extra {
    tf: HashMap<String, u32>,
    /// TF-1: the closed stems of the row's compound candidates, by their [`cand_key`] (weighted counts, [`crate::compound`]);
    /// one counts only while its stem is a term of the corpus ([`Corpus::live`])
    cands: Vec<(u64, u32)>,
    /// TF-1: the [`cand_key`]s of the stems the row's texts write only as identifiers ([`crate::compound::camel_stems`])
    camel: Vec<u64>,
    fields: Vec<Vec<String>>,
    via_entity: HashSet<String>,
}

impl Extra {
    /// The canonical encoding (terms and entity-only stems sorted): equal rows encode to equal bytes.
    fn encode(&self, w: &mut crate::bin::Writer) {
        let mut tf: Vec<(&String, &u32)> = self.tf.iter().collect();
        tf.sort_dyn();
        w.usize(tf.len());
        for (k, v) in tf {
            w.text(k);
            w.u64(u64::from(*v));
        }
        w.usize(self.cands.len());
        for (k, v) in &self.cands {
            w.f64(f64::from_bits(*k));
            w.u64(u64::from(*v));
        }
        let mut camel = self.camel.clone();
        camel.sort_unstable();
        w.usize(camel.len());
        for k in camel {
            w.f64(f64::from_bits(k));
        }
        w.usize(self.fields.len());
        for f in &self.fields {
            w.texts(f);
        }
        let mut via: Vec<&String> = self.via_entity.iter().collect();
        via.sort_dyn();
        w.texts(&via);
    }

    fn decode(b: &[u8]) -> Option<Self> {
        let mut r = crate::bin::Reader::raw_of(b);
        let nt = r.usize()?;
        let mut tf: HashMap<String, u32> = HashMap::default();
        tf.reserve(nt.min(1 << 16));
        for _ in 0..nt {
            let k = r.text()?;
            tf.insert(k, u32::try_from(r.u64()?).ok()?);
        }
        let nc = r.usize()?;
        let mut cands: Vec<(u64, u32)> = Vec::with_capacity(nc.min(1 << 12));
        for _ in 0..nc {
            let k = r.f64()?.to_bits();
            cands.push((k, u32::try_from(r.u64()?).ok()?));
        }
        let nm = r.usize()?;
        let mut camel = Vec::with_capacity(nm.min(1 << 12));
        for _ in 0..nm {
            camel.push(r.f64()?.to_bits());
        }
        let nf = r.usize()?;
        let mut fields = Vec::with_capacity(nf.min(1 << 16));
        for _ in 0..nf {
            fields.push(r.texts()?);
        }
        let via_entity = r.texts()?.into_iter().collect();
        r.done().then_some(Self {
            tf,
            cands,
            camel,
            fields,
            via_entity,
        })
    }

    /// The stems of an encoded [`Extra`], without decoding the rest.
    fn stems_of(b: &[u8]) -> Vec<&str> {
        let mut r = crate::bin::Reader::raw_of(b);
        let n = r.usize().unwrap_or(0);
        let mut out = Vec::with_capacity(n.min(1 << 16));
        for _ in 0..n {
            let (Some(k), Some(_)) = (r.text_ref(), r.u64()) else {
                break;
            };
            out.push(k);
        }
        out
    }

    /// The candidate stems of an encoded [`Extra`] (they follow the term frequencies), without decoding the rest.
    fn cands_of(bytes: &[u8]) -> (Vec<u64>, Vec<u64>) {
        let mut rd = crate::bin::Reader::raw_of(bytes);
        let n_tf = rd.usize().unwrap_or(0);
        for _ in 0..n_tf {
            if rd.text_ref().is_none() || rd.u64().is_none() {
                return (Vec::new(), Vec::new());
            }
        }
        let n_cands = rd.usize().unwrap_or(0);
        let mut cands = Vec::with_capacity(n_cands.min(1 << 12));
        for _ in 0..n_cands {
            let (Some(key), Some(_)) = (rd.f64(), rd.u64()) else {
                return (cands, Vec::new());
            };
            cands.push(key.to_bits());
        }
        let n_camel = rd.usize().unwrap_or(0);
        let mut camel = Vec::with_capacity(n_camel.min(1 << 12));
        for _ in 0..n_camel {
            let Some(key) = rd.f64() else { break };
            camel.push(key.to_bits());
        }
        (cands, camel)
    }
}

impl Row {
    fn extra(&self) -> &Extra {
        self.extra
            .get_or_init(|| self.raw.as_deref().and_then(Extra::decode).unwrap_or_default())
    }

    /// Stems that occur in the entity fields but in no body field.
    #[must_use]
    pub fn via_entity(&self) -> &HashSet<String> {
        &self.extra().via_entity
    }

    #[must_use]
    pub fn dl(&self) -> u64 {
        self.dl
    }

    #[must_use]
    pub fn tf(&self, stem: &str) -> u32 {
        self.extra().tf.get(stem).copied().unwrap_or(0)
    }

    /// TF-1: the weighted count of a compound candidate whose closed stem is `stem` (whether it counts is the corpus's call).
    #[must_use]
    pub fn cand(&self, stem: &str) -> u32 {
        let cands = &self.extra().cands;
        let k = cand_key(stem);
        cands.binary_search_by_key(&k, |c| c.0).map_or(0, |i| cands[i].1)
    }

    /// Does the row satisfy this alternative (a phrase inside one field, or every stem anywhere for an `all_of` one)?
    #[must_use]
    pub fn has_alt(&self, alt: &Alt) -> bool {
        self.has_phrase(&alt.stems, alt.all_of, &|_| false)
    }

    /// Does the row hold a stem: as a term, or (TF-1) as the closed stem of a compound candidate that `live` keeps?
    fn holds(&self, t: &str, live: &dyn Fn(&str) -> bool) -> bool {
        self.extra().tf.contains_key(t)
            || (self
                .extra()
                .cands
                .binary_search_by_key(&cand_key(t), |c| c.0)
                .is_ok()
                && live(t))
    }

    fn has_phrase(&self, alt: &[String], all_of: bool, live: &dyn Fn(&str) -> bool) -> bool {
        if all_of {
            return alt.iter().all(|t| self.holds(t, live));
        }
        if alt.len() == 1 {
            return self.holds(&alt[0], live);
        }
        if alt.iter().any(|t| !self.extra().tf.contains_key(t)) {
            return false;
        }
        self.extra()
            .fields
            .iter()
            .any(|f| f.windows(alt.len()).any(|w| w == alt))
    }

    /// The row as a cache file stores it: kind, id, length and its encoded [`Extra`] (copied as read when it was never decoded).
    fn encode(&self) -> Vec<u8> {
        let mut w = crate::bin::Writer::new();
        w.text(&self.kind);
        w.text(&self.id);
        w.u64(self.dl);
        if let (None, Some(raw)) = (self.extra.get(), &self.raw) {
            w.bytes(raw);
        } else {
            let mut x = crate::bin::Writer::new();
            self.extra().encode(&mut x);
            w.bytes(&x.into_raw());
        }
        w.into_raw()
    }

    fn decode(b: &[u8]) -> Option<Self> {
        let mut r = crate::bin::Reader::raw_of(b);
        let kind = r.text()?;
        let id = r.text()?;
        let dl = r.u64()?;
        let raw = r.bytes()?.to_vec();
        r.done().then_some(Self {
            kind,
            id,
            dl,
            extra: std::sync::OnceLock::new(),
            raw: Some(raw),
        })
    }
}

/// A unit satisfied by a row: the unit and the index of its best alternative.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    pub unit: usize,
    pub alt: usize,
}

/// A row found by [`Corpus::run`]: `score_q4` is `quantise(score, 4)`; `hits` are in the order the units were scored (ascending
/// literal).
#[derive(Debug, Clone)]
pub struct Found {
    pub row: usize,
    pub score_q4: i128,
    pub hits: Vec<Hit>,
}

/// Rows plus the inverted index: built in memory, or read in place from a cache file ([`Corpus::open`]).
/// How many times `k` is in the sorted `v`.
fn count_sorted(v: &[u64], k: u64) -> usize {
    v.partition_point(|x| *x <= k) - v.partition_point(|x| *x < k)
}

/// TF-1: the key a row stores a compound candidate's closed stem by (64-bit FNV-1a of the stem; a row keeps no candidate's text,
/// most of them name no word of the corpus).
#[must_use]
pub fn cand_key(stem: &str) -> u64 {
    let mut h = Fnv::default();
    h.write(stem.as_bytes());
    h.finish()
}

/// TF-1: the compound candidates of a row's body and title texts ([`crate::compound::compound_stems`]), and the stems those texts
/// write only as identifiers ([`crate::compound::camel_stems`]). A document title's candidates count on the document's own row, not
/// on each row of the document (its context field), which would repeat them.
#[derive(Debug, Clone, Default)]
pub struct Folds {
    pub body: Vec<String>,
    pub title: Vec<String>,
    pub camel: Vec<String>,
}

impl Folds {
    /// The folds of a row whose body fields are `body` and whose title fields are `title`.
    #[must_use]
    #[inline(never)]
    pub fn of(body: &[&str], title: &[&str]) -> Self {
        let mut f = Self::default();
        for t in body {
            f.body.extend(compound_stems(t));
            f.camel.extend(camel_stems(t));
        }
        for t in title {
            f.title.extend(compound_stems(t));
            f.camel.extend(camel_stems(t));
        }
        f
    }
}

#[derive(Debug, Clone)]
pub struct Corpus {
    rows: Vec<Row>,
    postings: HashMap<String, Vec<usize>>,
    /// TF-1: (row, closed stem) of every compound candidate added since [`Corpus::new`]; [`Corpus::finish`] adds the row to the
    /// posting list of each stem that is a term of the corpus
    cand_rows: Vec<(usize, u64)>,
    /// TF-1: per [`cand_key`], how many rows write that stem only as an identifier (they are no witness of a closed form)
    camel_rows: Vec<u64>,
    /// TF-1: the [`cand_key`]s of the terms no row writes as a plain word, only as an identifier ([`Corpus::finish`]; read from a
    /// cache file): such a term is no closed compound
    name_keys: Vec<u64>,
    n: usize,
    avgdl: f64,
    disk: Option<std::sync::Arc<Disk>>,
}

/// A corpus read from a cache file: the term table at open, a posting list and a row when first needed.
#[derive(Debug)]
struct Disk {
    sec: std::sync::Arc<crate::bin::Sections>,
    /// the sections of the postings (row numbers, u32 little-endian), the row offsets (u64 little-endian, one past the last row too)
    /// and the rows
    s_post: usize,
    s_rows: usize,
    /// term -> (its position in `posts`, offset of its posting list in the postings section, length)
    terms: HashMap<String, (usize, u64, usize)>,
    posts: Vec<std::sync::OnceLock<Vec<usize>>>,
    offs: Vec<u64>,
    rows: Vec<std::sync::OnceLock<Box<Row>>>,
}

/// A row of a cache file that does not read (the file is written by a rename, so only a damaged disk gets here): an empty row,
/// which matches nothing.
fn empty_row() -> Row {
    Row {
        kind: String::new(),
        id: String::new(),
        dl: 0,
        extra: std::sync::OnceLock::from(Extra::default()),
        raw: None,
    }
}

/// The sections [`Corpus::encode`] wrote: postings, row offsets, rows.
#[derive(Debug, Default)]
pub struct CorpusParts {
    pub postings: Vec<u8>,
    pub offsets: Vec<u8>,
    pub rows: Vec<u8>,
}

impl Default for Corpus {
    fn default() -> Self {
        Self::new()
    }
}

impl Corpus {
    #[must_use]
    pub fn new() -> Self {
        Self {
            rows: Vec::new(),
            postings: HashMap::default(),
            cand_rows: Vec::new(),
            camel_rows: Vec::new(),
            name_keys: Vec::new(),
            n: 0,
            avgdl: 1.0,
            disk: None,
        }
    }

    /// Add a row. `body`, `entity`, `title`, `context`: one stem list per field. Returns the row index.
    pub fn add_row(
        &mut self,
        kind: &str,
        id: &str,
        body: &[Vec<String>],
        entity: &[Vec<String>],
        title: &[Vec<String>],
        context: &[Vec<String>],
    ) -> usize {
        self.add_row_folds(kind, id, body, entity, title, context, &Folds::default())
    }

    /// [`Corpus::add_row`] with the compound candidates (TF-1) of the body and title texts.
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    pub fn add_row_folds(
        &mut self,
        kind: &str,
        id: &str,
        body: &[Vec<String>],
        entity: &[Vec<String>],
        title: &[Vec<String>],
        context: &[Vec<String>],
        folds: &Folds,
    ) -> usize {
        let camel: Vec<u64> = folds.camel.iter().map(|t| cand_key(t)).collect();
        self.camel_rows.extend_from_slice(&camel);
        let mut cands: Vec<(u64, u32)> = Vec::new();
        for (list, w) in [(&folds.body, WEIGHT_BODY), (&folds.title, WEIGHT_TITLE)] {
            cands.extend(list.iter().map(|t| (cand_key(t), w)));
        }
        cands.sort_unstable();
        cands.dedup_by(|b, a| {
            let same = a.0 == b.0;
            if same {
                a.1 += b.1;
            }
            same
        });
        let mut tf: HashMap<String, u32> = HashMap::default();
        for (fields, w) in [
            (body, WEIGHT_BODY),
            (entity, WEIGHT_ENTITY),
            (title, WEIGHT_TITLE),
            (context, WEIGHT_CONTEXT),
        ] {
            for f in fields {
                for t in f {
                    *tf.entry(t.clone()).or_insert(0) += w;
                }
            }
        }
        let dl = tf.values().map(|v| u64::from(*v)).sum();
        let fields: Vec<Vec<String>> = body
            .iter()
            .chain(entity)
            .chain(title)
            .chain(context)
            .filter(|f| !f.is_empty())
            .cloned()
            .collect();
        let body_stems: HashSet<&String> = body.iter().flatten().collect();
        let via_entity: HashSet<String> = entity
            .iter()
            .flatten()
            .filter(|t| !body_stems.contains(t))
            .cloned()
            .collect();
        let idx = self.rows.len();
        for t in tf.keys() {
            self.postings.entry(t.clone()).or_default().push(idx);
        }
        for t in &cands {
            self.cand_rows.push((idx, t.0));
        }
        self.rows.push(Row {
            kind: kind.to_string(),
            id: id.to_string(),
            dl,
            extra: std::sync::OnceLock::from(Extra {
                tf,
                cands,
                camel,
                fields,
                via_entity,
            }),
            raw: None,
        });
        idx
    }

    /// Write the corpus: N, avgdl and the term table (each term's posting offset and length) into `w` (the cache file's header),
    /// the postings, row offsets and rows as sections ([`Corpus::open`] reads them in place). Terms in byte order, each posting list
    /// in row order: equal corpora write equal bytes.
    #[must_use]
    #[inline(never)]
    pub fn encode(&self, w: &mut crate::bin::Writer) -> CorpusParts {
        let mut parts = CorpusParts::default();
        w.usize(self.n);
        w.f64(self.avgdl);
        let mut terms: Vec<(&str, std::borrow::Cow<'_, [usize]>)> = match &self.disk {
            Some(d) => d
                .terms
                .keys()
                .map(|t| (t.as_str(), std::borrow::Cow::Borrowed(self.posting(t))))
                .collect(),
            None => self
                .postings
                .iter()
                .map(|(t, p)| (t.as_str(), std::borrow::Cow::Borrowed(p.as_slice())))
                .collect(),
        };
        terms.sort_by_dyn(|a, b| a.0.cmp(b.0));
        w.usize(terms.len());
        for (t, p) in &terms {
            w.text(t);
            w.u64(parts.postings.len() as u64);
            w.usize(p.len());
            for r in p.iter() {
                parts
                    .postings
                    .extend_from_slice(&u32::try_from(*r).unwrap_or(u32::MAX).to_le_bytes());
            }
        }
        let n_rows = self.n_rows();
        w.usize(n_rows);
        w.usize(self.name_keys.len());
        for k in &self.name_keys {
            w.f64(f64::from_bits(*k));
        }
        for i in 0..n_rows {
            parts
                .offsets
                .extend_from_slice(&(parts.rows.len() as u64).to_le_bytes());
            parts.rows.extend_from_slice(&self.row(i).encode());
        }
        parts
            .offsets
            .extend_from_slice(&(parts.rows.len() as u64).to_le_bytes());
        parts
    }

    /// The corpus [`Corpus::encode`] wrote: its header fields from `r`, the sections `s_post`, `s_offs`, `s_rows` of `sec` read when
    /// a query needs them (the row offsets now).
    pub fn open(
        r: &mut crate::bin::Reader<'_>,
        sec: &std::sync::Arc<crate::bin::Sections>,
        s_post: usize,
        s_offs: usize,
        s_rows: usize,
    ) -> Option<Self> {
        let n = r.usize()?;
        let avgdl = r.f64()?;
        let nt = r.usize()?;
        let plen = sec.len_of(s_post)?;
        let mut terms: HashMap<String, (usize, u64, usize)> = HashMap::default();
        terms.reserve(nt.min(1 << 22));
        for k in 0..nt {
            let t = r.text()?;
            let (off, len) = (r.u64()?, r.usize()?);
            if off.checked_add(len as u64 * 4)? > plen {
                return None;
            }
            terms.insert(t, (k, off, len));
        }
        let n_rows = r.usize()?;
        let nl = r.usize()?;
        let mut name_keys: Vec<u64> = Vec::with_capacity(nl.min(1 << 22));
        for _ in 0..nl.min(1 << 22) {
            name_keys.push(r.f64()?.to_bits());
        }
        name_keys.sort_unstable();
        let raw = sec.read_all(s_offs)?;
        if raw.len() != (n_rows + 1) * 8 {
            return None;
        }
        let offs: Vec<u64> = raw
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| u64::from_le_bytes(*c))
            .collect();
        if offs.windows(2).any(|w| w[0] > w[1]) || offs.last().copied() != sec.len_of(s_rows) {
            return None;
        }
        Some(Self {
            rows: Vec::new(),
            postings: HashMap::default(),
            cand_rows: Vec::new(),
            camel_rows: Vec::new(),
            name_keys,
            n,
            avgdl,
            disk: Some(std::sync::Arc::new(Disk {
                sec: std::sync::Arc::clone(sec),
                s_post,
                s_rows,
                posts: (0..terms.len()).map(|_| std::sync::OnceLock::new()).collect(),
                terms,
                rows: (0..n_rows).map(|_| std::sync::OnceLock::new()).collect(),
                offs,
            })),
        })
    }

    /// Append a row of another corpus as it is (an incremental build reusing an unchanged row); its postings are added.
    #[inline(never)]
    pub fn push_row(&mut self, row: Row) {
        let idx = self.rows.len();
        let mut add = |t: &str| {
            if let Some(v) = self.postings.get_mut(t) {
                v.push(idx);
            } else {
                self.postings.insert(t.to_string(), vec![idx]);
            }
        };
        if let (None, Some(raw)) = (row.extra.get(), &row.raw) {
            // still as read from a cache file: its stems from the encoded row, without decoding it
            Extra::stems_of(raw).into_iter().for_each(&mut add);
            let (cands, camel) = Extra::cands_of(raw);
            for t in cands {
                self.cand_rows.push((idx, t));
            }
            self.camel_rows.extend(camel);
        } else {
            row.extra().tf.keys().for_each(|t| add(t));
            for t in &row.extra().cands {
                self.cand_rows.push((idx, t.0));
            }
            self.camel_rows.extend_from_slice(&row.extra().camel);
        }
        self.rows.push(row);
    }

    /// Fix N and avgdl once every row is added. TF-1: a row joins the posting list of each closed stem of its compound candidates
    /// that is a term of the corpus (some row writes it closed); the other candidates count for nothing.
    #[inline(never)]
    pub fn finish(&mut self) {
        let cand_rows = std::mem::take(&mut self.cand_rows);
        let mut camel_rows = std::mem::take(&mut self.camel_rows);
        camel_rows.sort_unstable();
        let camel_count = |k: u64| count_sorted(&camel_rows, k);
        let mut touched: HashSet<String> = HashSet::default();
        // a term counts as a closed form when some row writes it as a plain word, not only as an identifier
        self.name_keys = if camel_rows.is_empty() {
            Vec::new()
        } else {
            self.postings
                .iter()
                .filter_map(|(t, p)| {
                    let k = cand_key(t);
                    let c = camel_count(k);
                    (c > 0 && p.len() <= c).then_some(k)
                })
                .collect()
        };
        self.name_keys.sort_unstable();
        if !cand_rows.is_empty() {
            let mut all: Vec<u64> = cand_rows.iter().map(|x| x.1).collect();
            all.sort_unstable();
            let rows_of = |k: u64| count_sorted(&all, k);
            let mut wanted = all.clone();
            wanted.dedup();
            // TF-2: a stem the corpus writes open with a particle in more rows than as one word is no closed compound (`particle_folds`)
            let mut gated: Vec<u64> = Vec::new();
            let names: Vec<String> = self
                .postings
                .iter()
                .filter(|(t, p)| {
                    let k = cand_key(t);
                    if wanted.binary_search(&k).is_err() || self.name_keys.binary_search(&k).is_ok() {
                        return false;
                    }
                    let mut m = (*t).clone();
                    m.push(PARTICLE_MARK);
                    let open = rows_of(cand_key(&m));
                    // the rows that write it as one word: closed, or a candidate row that writes no open particle pair of it
                    if open > 0 && !particle_folds(p.len() + rows_of(k).saturating_sub(open), open) {
                        gated.push(k);
                        return false;
                    }
                    true
                })
                .map(|(t, _)| t.clone())
                .collect();
            if !gated.is_empty() {
                self.name_keys.extend(gated);
                self.name_keys.sort_unstable();
                self.name_keys.dedup();
            }
            let mut by_key: Vec<(u64, u32)> = names
                .iter()
                .enumerate()
                .map(|(i, t)| (cand_key(t), u32::try_from(i).unwrap_or(u32::MAX)))
                .collect();
            by_key.sort_unstable();
            for (i, k) in cand_rows {
                if let Ok(at) = by_key.binary_search_by_key(&k, |b| b.0) {
                    let t = &names[by_key[at].1 as usize];
                    if let Some(p) = self.postings.get_mut(t) {
                        p.push(i);
                    }
                    touched.insert(t.clone());
                }
            }
        }
        for t in touched {
            if let Some(p) = self.postings.get_mut(&t) {
                p.sort_unstable();
                p.dedup();
            }
        }
        self.n = self.rows.len();
        let total: u64 = self.rows.iter().map(|r| r.dl).sum();
        self.avgdl = avgdl_of(
            i64::try_from(total).unwrap_or(i64::MAX),
            i64::try_from(self.n).unwrap_or(i64::MAX),
        );
    }

    fn n_rows(&self) -> usize {
        self.disk.as_ref().map_or(self.rows.len(), |d| d.rows.len())
    }

    /// Row `i` (read from the cache file at its first use).
    #[must_use]
    pub fn row(&self, i: usize) -> &Row {
        match &self.disk {
            None => &self.rows[i],
            Some(d) => d.rows[i].get_or_init(|| {
                let (a, b) = (d.offs[i], d.offs[i + 1]);
                Box::new(
                    usize::try_from(b - a)
                        .ok()
                        .and_then(|len| d.sec.read(d.s_rows, a, len))
                        .and_then(|buf| Row::decode(&buf))
                        .unwrap_or_else(empty_row),
                )
            }),
        }
    }

    /// N, the number of rows.
    #[must_use]
    pub fn len(&self) -> usize {
        self.n
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    #[must_use]
    pub fn avgdl(&self) -> f64 {
        self.avgdl
    }

    /// Number of distinct terms.
    #[must_use]
    pub fn terms(&self) -> usize {
        self.disk.as_ref().map_or(self.postings.len(), |d| d.terms.len())
    }

    /// The rows that hold a stem (`idx.postings.get(t, ())`).
    #[must_use]
    pub fn posting(&self, t: &str) -> &[usize] {
        match &self.disk {
            None => self.postings.get(t).map_or(&[][..], Vec::as_slice),
            Some(d) => d.terms.get(t).map_or(&[][..], |&(k, off, len)| {
                d.posts[k]
                    .get_or_init(|| {
                        d.sec
                            .read(d.s_post, off, len * 4)
                            .map(|b| {
                                b.as_chunks::<4>()
                                    .0
                                    .iter()
                                    .map(|c| u32::from_le_bytes(*c))
                                    .map(|x| x as usize)
                                    .filter(|x| *x < d.rows.len())
                                    .collect()
                            })
                            .unwrap_or_default()
                    })
                    .as_slice()
            }),
        }
    }

    /// TF-1: is a stem a term of the corpus (a closed compound candidate counts only then)?
    #[must_use]
    pub fn live(&self, t: &str) -> bool {
        let known = match &self.disk {
            None => self.postings.contains_key(t),
            Some(d) => d.terms.contains_key(t),
        };
        known && self.name_keys.binary_search(&cand_key(t)).is_err()
    }

    /// The term frequency of a stem in a row: its term count plus, when the stem is a term of the corpus, its compound candidates.
    fn tf_of(&self, row: &Row, t: &str) -> u32 {
        let c = row.cand(t);
        row.tf(t) + if c > 0 && self.live(t) { c } else { 0 }
    }

    /// [`Row::has_alt`] in this corpus (TF-1: a live compound candidate holds its closed stem).
    #[must_use]
    pub fn row_has_alt(&self, row: &Row, alt: &Alt) -> bool {
        row.has_phrase(&alt.stems, alt.all_of, &|t| self.live(t))
    }

    /// The document frequency of a stem.
    fn df(&self, t: &str) -> usize {
        match &self.disk {
            None => self.postings.get(t).map_or(0, Vec::len),
            Some(d) => d.terms.get(t).map_or(0, |x| x.2),
        }
    }

    /// `idx.part(row, t)`: the BM25 part of one stem in one row.
    pub fn part_at(&self, i: usize, t: &str) -> Result<f64, Fault> {
        self.part(self.row(i), t)
    }

    fn idf(&self, t: &str) -> Result<f64, Fault> {
        let df = self.df(t);
        idf_of(
            i64::try_from(self.n).unwrap_or(i64::MAX),
            i64::try_from(df).unwrap_or(i64::MAX),
        )
    }

    fn part(&self, row: &Row, t: &str) -> Result<f64, Fault> {
        part_of(
            i64::from(self.tf_of(row, t)),
            i64::try_from(row.dl).unwrap_or(i64::MAX),
            self.avgdl,
            self.idf(t)?,
        )
    }

    /// Score and index of the best satisfied alternative of a unit (the first one wins a tie), or `None`.
    fn unit_score(&self, row: &Row, u: &Unit) -> Result<Option<(f64, usize)>, Fault> {
        let mut best: Option<(f64, usize)> = None;
        for (k, alt) in u.alts.iter().enumerate() {
            if !self.row_has_alt(row, alt) {
                continue;
            }
            let mut s = 0.0_f64;
            let distinct: BTreeSet<&String> = alt.stems.iter().collect();
            for t in distinct {
                s += self.part(row, t)?;
            }
            if k > 0 {
                s *= EXPANSION_FACTOR;
            }
            if best.is_none_or(|(b, _)| s > b) {
                best = Some((s, k));
            }
        }
        Ok(best)
    }

    fn candidates(&self, parsed: &Parsed, match_all: bool) -> Vec<usize> {
        let mut sets: Vec<BTreeSet<usize>> = Vec::new();
        for u in &parsed.units {
            let mut ids = BTreeSet::new();
            for alt in &u.alts {
                for t in &alt.stems {
                    ids.extend(self.posting(t).iter().copied());
                }
            }
            sets.push(ids);
        }
        let Some(first) = sets.first() else {
            return Vec::new();
        };
        let out: BTreeSet<usize> = if match_all {
            sets.iter()
                .skip(1)
                .fold(first.clone(), |acc, s| acc.intersection(s).copied().collect())
        } else {
            sets.iter().flatten().copied().collect()
        };
        out.into_iter().collect()
    }

    /// Every row that satisfies at least one unit (`match_all`: every unit) and no exclusion, unsorted but in row order.
    pub fn run(&self, parsed: &Parsed, match_all: bool) -> Result<Vec<Found>, Fault> {
        let mut order: Vec<usize> = (0..parsed.units.len()).collect();
        order.sort_by_dyn(|a, b| {
            parsed.units[*a].alts[0]
                .stems
                .cmp(&parsed.units[*b].alts[0].stems)
        });
        let mut out = Vec::new();
        for i in self.candidates(parsed, match_all) {
            let row = self.row(i);
            if parsed
                .excluded
                .iter()
                .any(|ex| row.has_phrase(ex, false, &|t| self.live(t)))
            {
                continue;
            }
            let mut total = 0.0_f64;
            let mut hits = Vec::new();
            for &ui in &order {
                if let Some((s, alt)) = self.unit_score(row, &parsed.units[ui])? {
                    total += s;
                    hits.push(Hit { unit: ui, alt });
                }
            }
            if hits.is_empty() || (match_all && hits.len() != parsed.units.len()) {
                continue;
            }
            out.push(Found {
                row: i,
                score_q4: quantise(total, 4)?,
                hits,
            });
        }
        Ok(out)
    }
}

/// Sort key of a result list: complete rows first when `tiered`, then score descending, kind, id.
#[must_use]
pub fn order_key(
    complete: bool,
    score_q4: i128,
    kind_rank: usize,
    id: &str,
    tiered: bool,
) -> (u8, Reverse<i128>, usize, String) {
    (
        u8::from(tiered && !complete),
        Reverse(score_q4),
        kind_rank,
        id.to_string(),
    )
}

/// A row of the conformance `search.rank`: texts in place of stem lists.
#[derive(Debug, Clone, Default)]
pub struct RankRow {
    pub id: String,
    pub kind: String,
    pub body: Vec<String>,
    pub entity: Vec<String>,
    pub title: Vec<String>,
    pub context: Vec<String>,
}

/// A ranked row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ranked {
    pub id: String,
    pub kind: String,
    pub score_q4: i128,
    pub complete: bool,
}

/// The ranking of `search()` over rows given as plain data: every candidate in result order.
pub fn rank_rows(
    rows: &[RankRow],
    query: &str,
    match_mode: &str,
    registry: Option<&RegistryView>,
) -> Result<Vec<Ranked>, Fault> {
    let mut c = Corpus::new();
    let stem_lists = |ts: &[String]| -> Vec<Vec<String>> { ts.iter().map(|t| stems(t)).collect() };
    for r in rows {
        c.add_row_folds(
            &r.kind,
            &r.id,
            &stem_lists(&r.body),
            &stem_lists(&r.entity),
            &stem_lists(&r.title),
            &stem_lists(&r.context),
            &Folds::of(
                &r.body.iter().map(String::as_str).collect::<Vec<_>>(),
                &r.title.iter().map(String::as_str).collect::<Vec<_>>(),
            ),
        );
    }
    c.finish();
    let mut parsed = parse_query_folded(query, &|t| c.live(t));
    if let Some(reg) = registry {
        expand_units(&mut parsed, reg as &dyn Registry);
    }
    if parsed.units.is_empty() {
        return Ok(Vec::new());
    }
    let found = c.run(&parsed, match_mode == "all")?;
    let n_units = parsed.units.len();
    let tiered = match_mode == "auto";
    let mut items: Vec<(usize, &Found, bool)> = Vec::with_capacity(found.len());
    for f in &found {
        let rank = kind_order(&c.row(f.row).kind)
            .ok_or_else(|| Fault::missing_key(format!("'{}'", c.row(f.row).kind)))?;
        items.push((rank, f, f.hits.len() == n_units));
    }
    items.sort_by_dyn(|a, b| {
        order_key(a.2, a.1.score_q4, a.0, &c.row(a.1.row).id, tiered).cmp(&order_key(
            b.2,
            b.1.score_q4,
            b.0,
            &c.row(b.1.row).id,
            tiered,
        ))
    });
    Ok(items
        .into_iter()
        .map(|(_, f, complete)| {
            let r = c.row(f.row);
            Ranked {
                id: r.id.clone(),
                kind: r.kind.clone(),
                score_q4: f.score_q4,
                complete,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, kind: &str, body: &[&str]) -> RankRow {
        RankRow {
            id: id.into(),
            kind: kind.into(),
            body: body.iter().map(|s| (*s).to_string()).collect(),
            ..RankRow::default()
        }
    }

    #[test]
    fn part_matches_the_reference_cases() {
        // search.part-10b4ed75: n=2, df=1, dl=3, tf=2, total_dl=5
        let avg = avgdl_of(5, 2);
        let idf = idf_of(2, 1).unwrap();
        let part = part_of(2, 3, avg, idf).unwrap();
        assert_eq!(quantise(avg, 4).unwrap(), 25_000);
        assert_eq!(quantise(idf, 4).unwrap(), 11_892);
        assert_eq!(quantise(part, 4).unwrap(), 15_481);
    }

    #[test]
    fn empty_index_has_avgdl_one_and_negative_ratio_is_a_domain_error() {
        assert!((avgdl_of(0, 0) - 1.0).abs() < f64::EPSILON);
        assert_eq!(idf_of(-5, 1).unwrap_err().kind, tks_core::FaultKind::InvalidValue);
    }

    #[test]
    fn complete_rows_come_first_in_auto_and_ties_break_by_kind_then_id() {
        let rows = [
            row("b", "fact", &["sync engine owner"]),
            row("a", "fact", &["sync engine owner"]),
            row("s", "staged", &["sync engine owner"]),
            row("only-sync", "fact", &["sync"]),
        ];
        let r = rank_rows(&rows, "sync engine", "auto", None).unwrap();
        let ids: Vec<&str> = r.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "s", "only-sync"]);
        assert!(r[..3].iter().all(|x| x.complete) && !r[3].complete);
        let any = rank_rows(&rows, "sync engine", "any", None).unwrap();
        assert_eq!(any.len(), 4);
        let all = rank_rows(&rows, "sync engine", "all", None).unwrap();
        assert_eq!(all.len(), 3);
    }

    #[test]
    fn exclusions_drop_rows_and_no_units_means_no_rows() {
        let rows = [
            row("a", "fact", &["sync engine"]),
            row("b", "fact", &["sync draft"]),
        ];
        let r = rank_rows(&rows, "sync -draft", "auto", None).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(rank_rows(&rows, "the -draft", "auto", None).unwrap().len(), 0);
    }

    #[test]
    fn unknown_kind_is_a_missing_key_once_a_row_matches() {
        let rows = [row("a", "weird", &["sync"])];
        assert_eq!(
            rank_rows(&rows, "sync", "auto", None).unwrap_err().kind,
            tks_core::FaultKind::MissingKey
        );
        assert_eq!(rank_rows(&rows, "absent", "auto", None).unwrap().len(), 0);
    }
}
