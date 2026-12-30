//! Naming and mentioning an entity (`tks/entity_view.py` `MentionForms`, `_alt`, `_trie_rx`) and the mentions / co-occurrence layer
//! (`tks/mentions.py`): which registered entities each document names, and which entities are named together. Derived, never stored
//! as a fact; it feeds suggestions only (`layer: co_mention`, `fact: false`).

use crate::util::iso_day;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use tks_candidates::make_form;
use tks_core::CollectBTree;
use tks_core::SortDyn;
use tks_dates::pyre::{fold_key_py, is_word};
use tks_engine::read::Retriever;
use tks_owner_rule::surface::{composite_parts, same_surface, tokens as sm_tokens};
use tks_textnorm::casefold;

pub const HALF_LIFE_DAYS: f64 = 90.0;
pub const MIN_SHARED_DOCS: usize = 1;
pub const LAYER: &str = "co_mention";

// ---------------------------------------------------------------------------------------------------------------------------
// the alternation of forms as a trie (`_alt`, `_trie_rx`)
// ---------------------------------------------------------------------------------------------------------------------------

#[derive(Debug, Default)]
struct Node {
    end: bool,
    kids: BTreeMap<char, Node>,
}

/// `(?<![\w@])@?(?:form|...)(?!\w)` over a set of forms, matched the way the reference's trie regex matches: at each node the branches
/// in sorted order, a longer form before a shorter one with the same prefix, backtracking to the shorter one when the word boundary after
/// the longer fails. `fold`: case-insensitive (`re.I` of Python).
#[derive(Debug)]
pub struct Alt {
    root: Node,
    fold: bool,
    /// each form as its comparison keys (folded when `fold`): a match is one of them, so a text that holds none cannot match
    keyed: Vec<String>,
}

impl Alt {
    /// `_alt(forms, flags)`; `None` for no forms.
    #[must_use]
    pub fn new<S: AsRef<str>>(forms: &[S], fold: bool) -> Option<Self> {
        let set: BTreeSet<&str> = forms
            .iter()
            .map(AsRef::as_ref)
            .filter(|f| !f.is_empty())
            .collect();
        if set.is_empty() {
            return None;
        }
        let mut root = Node::default();
        let mut keyed = Vec::with_capacity(set.len());
        for f in set {
            keyed.push(
                f.chars()
                    .map(|ch| if fold { fold_key_py(ch) } else { ch })
                    .collect(),
            );
            let mut node = &mut root;
            for ch in f.chars() {
                // a folded trie: the characters `re.I` treats as one share a branch (the reference lowercases its trie; the regex then
                // folds input and literal alike, so the class key is the exact match test)
                let k = if fold { fold_key_py(ch) } else { ch };
                node = node.kids.entry(k).or_default();
            }
            node.end = true;
        }
        Some(Self { root, fold, keyed })
    }

    /// `true` when `text` certainly has no match: an ASCII text (whose comparison keys are its characters, lowercased when `fold`) in
    /// which no form occurs. `false` when it may match (or the text is not ASCII).
    #[must_use]
    pub fn cannot_match(&self, text: &str) -> bool {
        if !text.is_ascii() {
            return false;
        }
        if self.fold {
            let low = text.to_ascii_lowercase();
            !self.keyed.iter().any(|f| low.contains(f.as_str()))
        } else {
            !self.keyed.iter().any(|f| text.contains(f.as_str()))
        }
    }

    /// The trie walk from `node` at `pos`: the deepest end whose next character is no word character, the branches in order.
    fn walk(node: &Node, t: &[char], k: &[char], pos: usize) -> Option<usize> {
        if let Some(c) = k.get(pos)
            && let Some(child) = node.kids.get(c)
            && let Some(e) = Self::walk(child, t, k, pos + 1)
        {
            return Some(e);
        }
        if node.end && !t.get(pos).is_some_and(|c| is_word(*c)) {
            return Some(pos);
        }
        None
    }

    /// A match starting at `p`: `(start, end)`.
    fn at(&self, t: &[char], k: &[char], p: usize) -> Option<(usize, usize)> {
        if p > 0 && (is_word(t[p - 1]) || t[p - 1] == '@') {
            return None;
        }
        if t.get(p) == Some(&'@')
            && let Some(e) = Self::walk(&self.root, t, k, p + 1)
        {
            return Some((p, e));
        }
        Self::walk(&self.root, t, k, p).map(|e| (p, e))
    }

    /// The comparison keys of a text (its characters, folded when the pattern is case-insensitive).
    fn keys(&self, t: &[char]) -> Vec<char> {
        if self.fold {
            t.iter().map(|c| fold_key_py(*c)).collect()
        } else {
            t.to_vec()
        }
    }

    /// `rx.finditer(text)`: `[(start, end)]`, non-overlapping, left to right.
    #[must_use]
    pub fn find_all(&self, t: &[char]) -> Vec<(usize, usize)> {
        let k = self.keys(t);
        let mut out = Vec::new();
        let mut p = 0;
        while p < t.len() {
            if t[p] != '@' && !self.root.kids.contains_key(&k[p]) {
                p += 1;
                continue;
            }
            match self.at(t, &k, p) {
                Some((s, e)) if e > s => {
                    out.push((s, e));
                    p = e;
                }
                _ => p += 1,
            }
        }
        out
    }

    /// `rx.search(text) is not None`.
    #[must_use]
    pub fn search(&self, t: &[char]) -> bool {
        let k = self.keys(t);
        (0..t.len()).any(|p| {
            (t[p] == '@' || self.root.kids.contains_key(&k[p]))
                && self.at(t, &k, p).is_some_and(|(s, e)| e > s)
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// MentionForms
// ---------------------------------------------------------------------------------------------------------------------------

/// `{first token: Person entities}` over every Person's two-token forms (memoised per database state).
fn first_names(rt: &Retriever<'_>) -> Rc<HashMap<String, BTreeSet<String>>> {
    rt.memo("_ev_first_names", || {
        let mut out: HashMap<String, BTreeSet<String>> = HashMap::new();
        for (oid, forms) in rt.registry_forms() {
            if type_of(rt, oid).as_deref() != Some("Person") {
                continue;
            }
            for raw in forms {
                let t = sm_tokens(raw);
                if t.len() >= 2 {
                    out.entry(t[0].clone()).or_default().insert(oid.clone());
                }
            }
        }
        out
    })
}

/// The `type_id` of an entity.
#[must_use]
pub fn type_of(rt: &Retriever<'_>, eid: &str) -> Option<String> {
    rt.idx.position(eid).map(|i| rt.idx.entities[i].type_id.clone())
}

fn py_isdigit_char(c: char) -> bool {
    crate::util::py_isdigit(&c.to_string())
}

/// The surfaces that NAME an entity, and its MENTION forms (the subset safe to search for in free text).
#[derive(Debug)]
pub struct MentionForms {
    pub eid: String,
    pub forms: Vec<String>,
    multi: Vec<String>,
    tok: BTreeSet<String>,
    initials: BTreeSet<String>,
    keys: BTreeSet<String>,
    seen: std::cell::RefCell<HashMap<String, bool>>,
    pub sensitive: Vec<String>,
    pub insensitive: Vec<String>,
    rx_s: Option<Alt>,
    rx_i: Option<Alt>,
}

fn is_acronym_form(f: &str) -> bool {
    let c: Vec<char> = f.chars().collect();
    (2..=6).contains(&c.len())
        && c[0].is_ascii_uppercase()
        && c[1..]
            .iter()
            .all(|x| x.is_ascii_uppercase() || x.is_ascii_digit() || *x == '&')
}

fn has_lower_upper(f: &str) -> bool {
    let c: Vec<char> = f.chars().collect();
    c.windows(2)
        .any(|w| w[0].is_ascii_lowercase() && w[1].is_ascii_uppercase())
}

fn py_isupper1(c: char) -> bool {
    c.is_uppercase() && c.to_lowercase().next() != Some(c)
}

impl MentionForms {
    #[must_use]
    pub fn new(rt: &Retriever<'_>, eid: &str) -> Self {
        let forms: Vec<String> = rt
            .registry_forms_of(eid)
            .into_iter()
            .map(|(r, _)| r.to_string())
            .collect();
        let multi: Vec<String> = forms
            .iter()
            .filter(|g| sm_tokens(g).len() >= 2)
            .cloned()
            .collect();
        let tok: BTreeSet<String> = multi.iter().flat_map(|g| sm_tokens(g)).collect();
        let initials: BTreeSet<String> = tok
            .iter()
            .filter_map(|t| t.chars().next().map(String::from))
            .collect();
        let mut keys: BTreeSet<String> = BTreeSet::new();
        for f in &forms {
            let m = make_form(f);
            if !m.key.is_empty() {
                keys.insert(m.key.clone());
            }
            if !m.compact.is_empty() {
                keys.insert(m.compact.clone());
            }
        }
        let etype = type_of(rt, eid);
        let person = etype.as_deref() == Some("Person");
        let fnames = if person { Some(first_names(rt)) } else { None };
        let (mut sensitive, mut insensitive): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        for f in &forms {
            let f = tks_dates::items::py::strip(f).to_string();
            if f.chars().count() < 2 || !f.chars().any(|c| c.is_ascii_alphanumeric()) {
                continue;
            }
            let words = tks_dates::items::py::split_ws(&f).len();
            if words >= 2 || f == eid {
                insensitive.push(f);
            } else if is_acronym_form(&f) {
                sensitive.push(f);
            } else if f.chars().any(py_isdigit_char)
                || has_lower_upper(&f)
                || f.contains('-')
                || f.contains('_')
                || f.contains('@')
                || (person
                    && f.chars().count() >= 3
                    && fnames
                        .as_ref()
                        .and_then(|m| m.get(&casefold(&f)))
                        .is_some_and(|s| s.len() == 1 && s.contains(eid)))
            {
                insensitive.push(f);
            }
        }
        if person {
            for f in insensitive.clone() {
                let w = tks_dates::items::py::split_ws(&f);
                if w.len() == 2 && w.iter().all(|x| x.chars().next().is_some_and(py_isupper1)) {
                    insensitive.push(format!("{}, {}", w[1], w[0]));
                }
            }
        }
        let rx_s = Alt::new(&sensitive, false);
        let rx_i = Alt::new(&insensitive, true);
        Self {
            eid: eid.to_string(),
            forms,
            multi,
            tok,
            initials,
            keys,
            seen: std::cell::RefCell::new(HashMap::new()),
            sensitive,
            insensitive,
            rx_s,
            rx_i,
        }
    }

    /// `names(surface)`: the surface equals a form after normalisation, or `same_surface` holds against a multi-word form.
    #[must_use]
    pub fn names(&self, surface: Option<&str>) -> bool {
        let Some(sf) = surface.filter(|x| !tks_dates::items::py::strip(x).is_empty()) else {
            return false;
        };
        if let Some(h) = self.seen.borrow().get(sf) {
            return *h;
        }
        let f = make_form(sf);
        let mut hit = (!f.key.is_empty() && self.keys.contains(&f.key))
            || (!f.compact.is_empty() && self.keys.contains(&f.compact));
        if !hit {
            let st = sm_tokens(sf);
            if st.len() >= 2
                && st
                    .iter()
                    .any(|t| self.tok.contains(t) || (t.chars().count() == 1 && self.initials.contains(t)))
            {
                hit = self.multi.iter().any(|g| same_surface(sf, g));
            }
        }
        self.seen.borrow_mut().insert(sf.to_string(), hit);
        hit
    }

    /// `names_any(surface)`: `names`, or one part of a composite surface names it.
    #[must_use]
    pub fn names_any(&self, surface: Option<&str>) -> bool {
        if self.names(surface) {
            return true;
        }
        surface
            .and_then(|s| composite_parts(s, None))
            .is_some_and(|parts| parts.iter().any(|p| self.names(Some(p))))
    }

    /// `mentioned(*texts)`.
    #[must_use]
    pub fn mentioned(&self, texts: &[Option<&str>]) -> bool {
        texts.iter().flatten().filter(|t| !t.is_empty()).any(|t| {
            if self.rx_s.as_ref().is_none_or(|r| r.cannot_match(t))
                && self.rx_i.as_ref().is_none_or(|r| r.cannot_match(t))
            {
                return false;
            }
            let c: Vec<char> = t.chars().collect();
            self.rx_s.as_ref().is_some_and(|r| r.search(&c))
                || self.rx_i.as_ref().is_some_and(|r| r.search(&c))
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// the mentions layer
// ---------------------------------------------------------------------------------------------------------------------------

/// One document of the layer.
#[derive(Debug, Clone)]
pub struct DocMentions {
    pub date: Value,
    pub entities: BTreeMap<String, i64>,
}

/// `mentions.build`: `{docs: {doc: {date, entities}}, by_entity: {eid: [doc]}, newest}`. Built in memory, or read in place from the
/// layer file of the database state ([`Layer`]: a page reads the documents of the entities it shows, not the whole layer).
#[derive(Debug, Default)]
pub struct Mentions {
    docs: BTreeMap<String, DocMentions>,
    by_entity: BTreeMap<String, Vec<String>>,
    pub newest: Option<String>,
    disk: Option<Layer>,
}

impl Mentions {
    /// The number of documents of the layer.
    #[must_use]
    pub fn n_docs(&self) -> usize {
        self.disk.as_ref().map_or(self.docs.len(), |l| l.docs.len())
    }

    /// The documents that name `eid`, in document-id order (empty when none does).
    #[must_use]
    pub fn docs_of(&self, eid: &str) -> &[String] {
        match &self.disk {
            None => self.by_entity.get(eid).map_or(&[][..], Vec::as_slice),
            Some(l) => l.docs_of(eid),
        }
    }

    /// How many documents name `eid`.
    #[must_use]
    pub fn doc_count(&self, eid: &str) -> usize {
        match &self.disk {
            None => self.by_entity.get(eid).map_or(0, Vec::len),
            Some(l) => l.entities.get(eid).map_or(0, |&(_, n, _)| n),
        }
    }

    /// `(entity, documents naming it)` of every entity the layer holds, in entity-id order.
    #[must_use]
    pub fn entity_counts(&self) -> Vec<(&str, usize)> {
        match &self.disk {
            None => self
                .by_entity
                .iter()
                .map(|(e, v)| (e.as_str(), v.len()))
                .collect(),
            Some(l) => l.order.iter().map(|e| (e.as_str(), l.entities[e].1)).collect(),
        }
    }

    /// One document of the layer.
    #[must_use]
    pub fn doc(&self, d: &str) -> Option<&DocMentions> {
        match &self.disk {
            None => self.docs.get(d),
            Some(l) => l.doc(d),
        }
    }
}

/// The layer of one database state read in place (`mention_layer.rs.bin`, debt QC-9): a sections file of the header (the newest
/// date; per entity its document count and the offset of its document list; per document the offset and length of its record), the
/// document lists (u32 positions in the header's document table) and the document records (date, entity counts). Loading reads the
/// header; a document list or record is read the first time a page asks for it. A list or record that does not read is empty (the
/// file is replaced by a rename, so only a damaged disk gets there).
#[derive(Debug)]
struct Layer {
    sec: tks_search::bin::Sections,
    /// entity -> (its position in `order`, document count, offset of its list in section 1, in u32 units)
    entities: HashMap<String, (usize, usize, u64)>,
    order: Vec<String>,
    lists: Vec<std::cell::OnceCell<Vec<String>>>,
    /// document id -> its position in `ids`
    docs: HashMap<String, usize>,
    ids: Vec<String>,
    /// per document the offset and length of its record in section 2
    recs: Vec<(u64, u64)>,
    parsed: Vec<std::cell::OnceCell<DocMentions>>,
}

const LAYER_FILE: &str = "mention_layer";

impl Layer {
    fn docs_of(&self, eid: &str) -> &[String] {
        let Some(&(k, n, off)) = self.entities.get(eid) else {
            return &[];
        };
        self.lists[k].get_or_init(|| {
            self.sec
                .read(1, off * 4, n * 4)
                .map(|b| {
                    b.as_chunks::<4>()
                        .0
                        .iter()
                        .map(|c| u32::from_le_bytes(*c))
                        .filter_map(|i| self.ids.get(i as usize).cloned())
                        .collect()
                })
                .unwrap_or_default()
        })
    }

    fn doc(&self, d: &str) -> Option<&DocMentions> {
        let &k = self.docs.get(d)?;
        Some(self.parsed[k].get_or_init(|| {
            let (off, len) = self.recs[k];
            usize::try_from(len)
                .ok()
                .and_then(|len| self.sec.read(2, off, len))
                .and_then(|b| decode_doc(&b))
                .unwrap_or(DocMentions {
                    date: Value::Null,
                    entities: BTreeMap::new(),
                })
        }))
    }
}

fn decode_doc(b: &[u8]) -> Option<DocMentions> {
    let mut r = tks_search::bin::Reader::raw_of(b);
    let date = tks_core::json::parse_str(r.text_ref()?).ok()?;
    let n = r.usize()?;
    let mut v = Vec::with_capacity(n.min(1 << 16));
    for _ in 0..n {
        let e = r.text()?;
        v.push((e, tks_engine::read::dec_i64(r.u64()?)));
    }
    r.done().then(|| DocMentions {
        date,
        entities: v.into_iter().collect_btree(),
    })
}

/// The key of the layer file: the database, its manifest and documents directory ([`tks_engine::read::docs_files_key`]: the registry
/// the counts read is in the database) and this binary.
fn layer_key(rt: &Retriever<'_>) -> Option<String> {
    if rt.store.in_write_unit() {
        return None;
    }
    let files =
        tks_engine::read::docs_files_key(rt.store, rt.catalog.manifest_path(), rt.catalog.docs_dir())?;
    Some(format!("{LAYER_FILE}|{}|{files}", tks_search::bin::code_key()))
}

fn load_layer(path: &std::path::Path, key: &str) -> Option<Mentions> {
    let sec = tks_search::bin::Sections::open(path)?;
    let head = sec.read_all(0)?;
    let mut r = tks_search::bin::Reader::open(&head, key)?;
    let newest = r.opt_str()?;
    let n_list = sec.len_of(1)? / 4;
    let ne = r.usize()?;
    let (mut entities, mut order) = (
        HashMap::with_capacity(ne.min(1 << 20)),
        Vec::with_capacity(ne.min(1 << 20)),
    );
    for k in 0..ne {
        let e = r.str()?;
        let n = r.usize()?;
        let off = r.u64()?;
        if off.checked_add(n as u64)? > n_list {
            return None;
        }
        entities.insert(e.clone(), (k, n, off));
        order.push(e);
    }
    let n_rec = sec.len_of(2)?;
    let nd = r.usize()?;
    let (mut docs, mut ids, mut recs) = (
        HashMap::with_capacity(nd.min(1 << 20)),
        Vec::with_capacity(nd.min(1 << 20)),
        Vec::with_capacity(nd.min(1 << 20)),
    );
    for k in 0..nd {
        let d = r.str()?;
        let (off, len) = (r.u64()?, r.u64()?);
        if off.checked_add(len)? > n_rec {
            return None;
        }
        docs.insert(d.clone(), k);
        ids.push(d);
        recs.push((off, len));
    }
    if !r.done() {
        return None;
    }
    Some(Mentions {
        newest,
        disk: Some(Layer {
            sec,
            lists: (0..order.len()).map(|_| std::cell::OnceCell::new()).collect(),
            entities,
            order,
            parsed: (0..ids.len()).map(|_| std::cell::OnceCell::new()).collect(),
            docs,
            ids,
            recs,
        }),
        ..Mentions::default()
    })
}

/// Was `p` modified in the last `secs` seconds?
fn written_within(p: &std::path::Path, secs: u64) -> bool {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age.as_secs() < secs)
}

fn save_layer(path: &std::path::Path, key: &str, m: &Mentions) {
    let pos: HashMap<&str, u32> = m
        .docs
        .keys()
        .enumerate()
        .map(|(i, d)| (d.as_str(), u32::try_from(i).unwrap_or(u32::MAX)))
        .collect();
    let mut h = tks_search::bin::Writer::new();
    h.opt_str(m.newest.as_deref());
    h.usize(m.by_entity.len());
    let mut lists = Vec::new();
    for (e, ds) in &m.by_entity {
        h.str(e);
        h.usize(ds.len());
        h.u64(lists.len() as u64 / 4);
        for d in ds {
            lists.extend_from_slice(&pos.get(d.as_str()).copied().unwrap_or(u32::MAX).to_le_bytes());
        }
    }
    h.usize(m.docs.len());
    let mut recs = Vec::new();
    for (d, x) in &m.docs {
        let mut w = tks_search::bin::Writer::new();
        w.text(&x.date.to_string());
        w.usize(x.entities.len());
        for (e, c) in &x.entities {
            w.text(e);
            w.u64(tks_engine::read::enc_i64(*c));
        }
        let b = w.into_raw();
        h.str(d);
        h.u64(recs.len() as u64);
        h.u64(b.len() as u64);
        recs.extend_from_slice(&b);
    }
    let head = h.finish(key);
    tks_search::bin::write_file(path, &tks_search::bin::Sections::build(&[&head, &lists, &recs]));
}

/// `recency(doc_date, newest)`: 1.0 for the newest document, half every `HALF_LIFE_DAYS` older; an undated one weighs 0.25.
#[must_use]
pub fn recency(doc_date: Option<&str>, newest: Option<&str>) -> f64 {
    let d = match (doc_date.and_then(iso_day), newest.and_then(iso_day)) {
        (Some(a), Some(b)) => (b - a).num_days(),
        _ => return 0.25,
    };
    #[allow(clippy::cast_precision_loss)]
    let x = 0.5_f64.powf(d.max(0) as f64 / HALF_LIFE_DAYS);
    format!("{x:.6}").parse().unwrap_or(x)
}

fn read_document(p: &std::path::Path) -> Option<String> {
    std::fs::read(p).ok().map(|b| tks_textnorm::decode_bytes(&b))
}

/// `_form_tables`: `({sensitive form: [eid]}, {casefolded insensitive form: [eid]})` over every entity.
fn form_tables(rt: &Retriever<'_>) -> (BTreeMap<String, Vec<String>>, BTreeMap<String, Vec<String>>) {
    let (mut sens, mut insens): (
        BTreeMap<String, BTreeSet<String>>,
        BTreeMap<String, BTreeSet<String>>,
    ) = (BTreeMap::new(), BTreeMap::new());
    for eid in rt.registry_forms().keys() {
        let mf = MentionForms::new(rt, eid);
        for f in mf.sensitive {
            sens.entry(f).or_default().insert(eid.clone());
        }
        for f in mf.insensitive {
            insens.entry(casefold(&f)).or_default().insert(eid.clone());
        }
    }
    let fl = |m: BTreeMap<String, BTreeSet<String>>| {
        m.into_iter()
            .map(|(k, v)| (k, v.into_iter().collect()))
            .collect_btree()
    };
    (fl(sens), fl(insens))
}

/// The mention-layer refresher of a writer: the layer of the store's current content, written to the cache file.
pub fn refresh(store: &dyn tks_store::Store) {
    let Some((corpus, _)) = tks_engine::read::workspace_of(store) else {
        return;
    };
    let Ok(prov) = tks_engine::read::provenance_of(store) else {
        return;
    };
    if let Ok(rt) = Retriever::new(store, Some(&corpus), &prov) {
        let _ = build_as(&rt, true);
    }
}

/// `mentions.build(store, rt)`: the layer of the workspace's documents (empty without a manifest), memoised per database state.
#[must_use]
pub fn build(rt: &Retriever<'_>) -> Rc<Mentions> {
    build_as(rt, false)
}

/// A reader writes the layer file it had to build only when no layer was written in the last [`LAYER_QUIET_SECS`] (a cold start, or
/// the first read after the writes stopped); while documents are being ingested every write's refresher (`writer`) writes it, so the
/// readers in between do not pay for a file the next write replaces.
const LAYER_QUIET_SECS: u64 = 30;

fn build_as(rt: &Retriever<'_>, writer: bool) -> Rc<Mentions> {
    rt.memo("_mentions_layer", || {
        // the layer of this database state as an earlier process wrote it (QC-9), else built from the documents and written
        let file = layer_key(rt).and_then(|k| Some((tks_engine::read::cache_file(rt.store, LAYER_FILE)?, k)));
        if let Some(m) = file.as_ref().and_then(|(p, k)| load_layer(p, k)) {
            return m;
        }
        let (m, frozen) = build_now(rt);
        // counts frozen at the state before a write that is being refreshed belong to no key
        if let (Some((p, k)), false) = (&file, frozen)
            && (writer || !written_within(p, LAYER_QUIET_SECS))
        {
            save_layer(p, k, &m);
        }
        m
    })
}

/// The file signature of a document (`_doc_sig`): its date, file name, size and modification time.
fn doc_sig(m: &serde_json::Map<String, Value>, docs_dir: &std::path::Path) -> String {
    let file = m.get("file").and_then(Value::as_str);
    let st = file
        .and_then(|f| tks_core::fsio::stat_sig(&docs_dir.join(f)))
        .unwrap_or_else(|| "-".to_string());
    format!(
        "{}|{}|{st}",
        m.get("date").map_or_else(|| "None".to_string(), Value::to_string),
        file.unwrap_or("None")
    )
}

/// `_base(rt)`: what every document's counts depend on besides its own text: this code, the registry's forms and the entity types.
fn base_of(rt: &Retriever<'_>) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(tks_search::bin::code_key().as_bytes());
    let types: HashMap<&str, &str> = rt
        .idx
        .entities
        .iter()
        .map(|e| (e.entity_id.as_str(), e.type_id.as_str()))
        .collect();
    for (eid, forms) in rt.registry_forms() {
        h.update(eid.as_bytes());
        h.update(b"\0");
        h.update(types.get(eid.as_str()).copied().unwrap_or("").as_bytes());
        for f in forms {
            h.update(b"\x01");
            h.update(f.as_bytes());
        }
        h.update(b"\n");
    }
    format!("{:x}", h.finalize())
}

/// The layer as the cache file holds it: base, per document (id, signature, date, counts), and the documents that could not be read
/// (id, signature): not in the layer, not read again while their file is unchanged.
type Cached = (
    String,
    BTreeMap<String, (String, DocMentions)>,
    BTreeMap<String, String>,
);

fn load_cache(path: &std::path::Path) -> Option<Cached> {
    let buf = std::fs::read(path).ok()?;
    let mut r = tks_search::bin::Reader::open(&buf, &format!("mentions|{}", tks_search::bin::code_key()))?;
    let base = r.str()?;
    let n = r.usize()?;
    // written in key order: collected maps are built in bulk
    let mut docs = Vec::with_capacity(n.min(1 << 20));
    for _ in 0..n {
        let d = r.str()?;
        let sig = r.str()?;
        let date = r.value()?;
        let k = r.usize()?;
        let mut entities = Vec::with_capacity(k.min(1 << 16));
        for _ in 0..k {
            let e = r.str()?;
            entities.push((e, i64::from_ne_bytes(r.u64()?.to_ne_bytes())));
        }
        let entities: BTreeMap<String, i64> = entities.into_iter().collect_btree();
        docs.push((d, (sig, DocMentions { date, entities })));
    }
    let docs: BTreeMap<String, (String, DocMentions)> = docs.into_iter().collect_btree();
    let n = r.usize()?;
    let mut skipped = BTreeMap::new();
    for _ in 0..n {
        let d = r.str()?;
        skipped.insert(d, r.str()?);
    }
    r.done().then_some((base, docs, skipped))
}

fn save_cache(
    path: &std::path::Path,
    base: &str,
    docs: &BTreeMap<String, (String, &DocMentions)>,
    skipped: &BTreeMap<String, String>,
) {
    let mut w = tks_search::bin::Writer::new();
    w.str(base);
    w.usize(docs.len());
    for (d, (sig, x)) in docs {
        w.str(d);
        w.str(sig);
        w.value(&x.date);
        w.usize(x.entities.len());
        for (e, c) in &x.entities {
            w.str(e);
            w.u64(u64::from_ne_bytes(c.to_ne_bytes()));
        }
    }
    w.usize(skipped.len());
    for (d, sig) in skipped {
        w.str(d);
        w.str(sig);
    }
    tks_search::bin::write_file(
        path,
        &w.finish(&format!("mentions|{}", tks_search::bin::code_key())),
    );
}

/// The layer built from the documents (with the per-document cache), and whether its counts are frozen at the state before a write
/// another process is refreshing.
fn build_now(rt: &Retriever<'_>) -> (Mentions, bool) {
    let mut out = Mentions::default();
    let Some(docs_dir) = rt.catalog.docs_dir() else {
        return (out, false);
    };
    let man = rt.catalog.entries();
    if man.is_empty() {
        return (out, false);
    }
    // the disk cache (`<corpus_out>/cache/mentions.json` of the reference): with the registry's forms unchanged (`base`) only the
    // documents whose file signature changed are read again; a changed registry reads them all
    let cache = tks_engine::read::cache_file(rt.store, "mentions");
    let base = base_of(rt);
    let sigs: BTreeMap<&String, String> = man.iter().map(|(d, m)| (d, doc_sig(m, docs_dir))).collect_btree();
    let loaded = cache.as_deref().and_then(load_cache);
    // a writer is refreshing the caches right now: the counts as they were before that write (`refresh_in_progress`)
    let frozen = loaded.is_some() && tks_engine::read::refresh_in_progress(rt.store);
    let (mut old, mut skipped) = loaded
        .filter(|(b, _, _)| frozen || *b == base)
        .map(|(_, d, k)| (d, k))
        .unwrap_or_default();
    if !frozen {
        old.retain(|d, (sig, _)| sigs.get(d) == Some(sig));
        skipped.retain(|d, sig| sigs.get(d) == Some(sig));
    }
    let todo = man
        .keys()
        .any(|d| !old.contains_key(d) && !skipped.contains_key(d));
    let mut fresh: BTreeMap<String, String> = BTreeMap::new();
    if todo {
        let (sens, insens) = form_tables(rt);
        let rx_s = Alt::new(&sens.keys().collect::<Vec<_>>(), false);
        let rx_i = Alt::new(&insens.keys().collect::<Vec<_>>(), true);
        for (d, m) in man {
            if old.contains_key(d) || skipped.contains_key(d) {
                continue;
            }
            let Some(text) = m
                .get("file")
                .and_then(Value::as_str)
                .and_then(|f| read_document(&docs_dir.join(f)))
            else {
                skipped.insert(d.clone(), sigs[d].clone());
                continue;
            };
            let t: Vec<char> = text.chars().collect();
            let mut found: BTreeMap<String, i64> = BTreeMap::new();
            for (rx, table, fold) in [(&rx_s, &sens, false), (&rx_i, &insens, true)] {
                let Some(rx) = rx else { continue };
                for (a, b) in rx.find_all(&t) {
                    let hit: String = t[a..b].iter().collect();
                    let h = hit.trim_start_matches('@');
                    let k = if fold { casefold(h) } else { h.to_string() };
                    for eid in table.get(&k).into_iter().flatten() {
                        *found.entry(eid.clone()).or_insert(0) += 1;
                    }
                }
            }
            out.docs.insert(
                d.clone(),
                DocMentions {
                    date: m.get("date").cloned().unwrap_or(Value::Null),
                    entities: found,
                },
            );
            fresh.insert(d.clone(), sigs[d].clone());
        }
    }
    for (d, (sig, x)) in old {
        if frozen && !man.contains_key(&d) {
            continue;
        }
        fresh.insert(d.clone(), sig);
        out.docs.insert(d, x);
    }
    if todo && let Some(p) = &cache {
        let all: BTreeMap<String, (String, &DocMentions)> = out
            .docs
            .iter()
            .map(|(d, x)| (d.clone(), (fresh[d].clone(), x)))
            .collect_btree();
        save_cache(p, &base, &all, &skipped);
    }
    // grouped by entity before the owned map is built: one key per entity instead of one per mention
    let mut by: HashMap<&str, Vec<String>> = HashMap::new();
    for (d, x) in &out.docs {
        for eid in x.entities.keys() {
            by.entry(eid.as_str()).or_default().push(d.clone());
        }
    }
    out.by_entity = by.into_iter().map(|(e, v)| (e.to_string(), v)).collect_btree();
    out.newest = out
        .docs
        .values()
        .filter_map(|x| x.date.as_str().map(str::to_string))
        .max();
    (out, frozen)
}

/// `(shared documents, weight, [(date, doc)])` of one co-mentioned entity.
type Shared = (usize, f64, Vec<(String, String)>);

/// `co_mentions(idx, eid, limit, exclude, min_docs)`: the entities named in the same documents as `eid`, best first.
#[must_use]
pub fn co_mentions(
    idx: &Mentions,
    eid: &str,
    limit: usize,
    exclude: &BTreeSet<String>,
    min_docs: usize,
) -> Vec<serde_json::Map<String, Value>> {
    let mine = idx.docs_of(eid);
    if mine.is_empty() {
        return Vec::new();
    }
    let newest = idx.newest.as_deref();
    let mut order: Vec<String> = Vec::new();
    let mut shared: HashMap<String, Shared> = HashMap::new();
    for d in mine {
        let Some(x) = idx.doc(d) else { continue };
        let w = recency(x.date.as_str(), newest);
        for other in x.entities.keys() {
            if other == eid || exclude.contains(other) {
                continue;
            }
            let s = shared.entry(other.clone()).or_insert_with(|| {
                order.push(other.clone());
                (0, 0.0, Vec::new())
            });
            s.0 += 1;
            s.1 += w;
            s.2.push((x.date.as_str().unwrap_or("").to_string(), d.clone()));
        }
    }
    let mut out = Vec::new();
    for other in order {
        let (n, weight, ids) = &shared[&other];
        if *n < min_docs {
            continue;
        }
        let mut ids = ids.clone();
        ids.sort_by_dyn(|a, b| b.cmp(a));
        let theirs = idx.doc_count(&other).max(1);
        #[allow(clippy::cast_precision_loss)]
        let score = weight / ((mine.len() * theirs) as f64).sqrt();
        let mut r = serde_json::Map::new();
        r.insert("entity_id".into(), json!(other));
        r.insert("docs".into(), json!(n));
        r.insert("weight".into(), json!(round4(*weight)));
        r.insert("score".into(), json!(round4(score)));
        r.insert("newest_doc".into(), json!(ids[0].1));
        r.insert(
            "newest_date".into(),
            if ids[0].0.is_empty() {
                Value::Null
            } else {
                json!(ids[0].0)
            },
        );
        r.insert(
            "doc_ids".into(),
            json!(ids.iter().take(5).map(|x| &x.1).collect::<Vec<_>>()),
        );
        r.insert("layer".into(), json!(LAYER));
        r.insert("fact".into(), json!(false));
        out.push(r);
    }
    out.sort_by_dyn(|a, b| {
        let f = |m: &serde_json::Map<String, Value>, k: &str| m[k].as_f64().unwrap_or(0.0);
        f(b, "score")
            .total_cmp(&f(a, "score"))
            .then(f(b, "weight").total_cmp(&f(a, "weight")))
            .then_with(|| a["entity_id"].as_str().cmp(&b["entity_id"].as_str()))
    });
    if limit > 0 {
        out.truncate(limit);
    }
    out
}

/// `round(x, 4)` of Python.
#[must_use]
pub fn round4(x: f64) -> f64 {
    format!("{x:.4}").parse().unwrap_or(x)
}

#[cfg(test)]
mod layer_tests {
    use super::*;

    #[test]
    fn the_layer_file_reads_back_what_was_built() {
        let mut m = Mentions::default();
        for (d, date, ents) in [
            ("doc_a", json!("2026-10-01"), vec![("kiln", 2), ("dana", 1)]),
            ("doc_b", Value::Null, vec![("kiln", 1)]),
            ("doc_c", json!("2026-11-05"), vec![]),
        ] {
            m.docs.insert(
                d.to_string(),
                DocMentions {
                    date,
                    entities: ents.into_iter().map(|(e, n)| (e.to_string(), n)).collect(),
                },
            );
        }
        for (d, x) in &m.docs {
            for e in x.entities.keys() {
                m.by_entity.entry(e.clone()).or_default().push(d.clone());
            }
        }
        m.newest = Some("2026-11-05".into());
        let dir = std::env::temp_dir().join(format!("tks-mlayer-{}", std::process::id()));
        let p = dir.join("mention_layer.rs.bin");
        save_layer(&p, "k1", &m);
        assert!(load_layer(&p, "k2").is_none(), "another key is a miss");
        let l = load_layer(&p, "k1").expect("the layer reads");
        assert_eq!(l.n_docs(), m.n_docs());
        assert_eq!(l.newest, m.newest);
        assert_eq!(l.entity_counts(), m.entity_counts());
        for e in ["kiln", "dana", "nobody"] {
            assert_eq!(l.docs_of(e), m.docs_of(e), "{e}");
            assert_eq!(l.doc_count(e), m.doc_count(e), "{e}");
        }
        for d in ["doc_a", "doc_b", "doc_c", "doc_x"] {
            let (a, b) = (l.doc(d), m.doc(d));
            assert_eq!(
                a.map(|x| (&x.date, &x.entities)),
                b.map(|x| (&x.date, &x.entities)),
                "{d}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
