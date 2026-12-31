//! The analysis of the review queue: pool of unresolved surfaces -> groups -> impact (`State`, `analyze`, `kind_of`, ...).
//!
//! Field names are the reference's dict keys. Sets and counters are ordered maps/sets; `pool` keeps INSERTION order because the
//! reference's stable sorts break ties by it.

use crate::error::Result;
use crate::text::{distinct, key_of};
use crate::util::collapse;
use serde_json::Value;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use tks_candidates::{LIKELY, band, is_generic, most_frequent_counts};
use tks_core::CollectBTree;
use tks_core::SortDyn;
use tks_engine::registry::matcher_registry;
use tks_matcher::{Docs, Index, Item, Member, cluster_surfaces, person_shape};
use tks_store::{Row, Store, row_str};

/// The function behind a [`DocLoader`].
pub type LoadFn = dyn Fn(&str) -> Option<String> + Send + Sync;

/// `callable(doc_id) -> document text | None`.
#[derive(Clone)]
pub struct DocLoader(pub Arc<LoadFn>);

impl DocLoader {
    pub fn new(f: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }

    #[must_use]
    pub fn load(&self, doc: &str) -> Option<String> {
        (self.0)(doc)
    }
}

impl std::fmt::Debug for DocLoader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DocLoader(..)")
    }
}

/// `{"quote": ..., "doc": ...}` of the pool (the doc may be missing).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    pub quote: String,
    pub doc: Option<String>,
}

/// One surface key of the pool: `{forms Counter, docs set, tg Counter, quotes list}`.
#[derive(Debug, Clone, Default)]
pub struct PoolEntry {
    pub forms: BTreeMap<String, i64>,
    pub docs: BTreeSet<String>,
    pub tg: BTreeMap<String, i64>,
    pub quotes: Vec<Quote>,
}

/// `dict` of key -> [`PoolEntry`] in insertion order.
#[derive(Debug, Clone, Default)]
pub struct Pool {
    order: Vec<String>,
    map: HashMap<String, PoolEntry>,
}

impl Pool {
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&PoolEntry> {
        self.map.get(key)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut PoolEntry> {
        self.map.get_mut(key)
    }

    #[must_use]
    pub fn contains(&self, key: &str) -> bool {
        self.map.contains_key(key)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.order.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// `setdefault`: the entry of `key`, created (at the end) when missing.
    pub fn entry(&mut self, key: &str) -> &mut PoolEntry {
        if !self.map.contains_key(key) {
            self.order.push(key.to_string());
            self.map.insert(key.to_string(), PoolEntry::default());
        }
        self.map.entry(key.to_string()).or_default()
    }

    pub fn remove(&mut self, key: &str) -> Option<PoolEntry> {
        let e = self.map.remove(key)?;
        self.order.retain(|k| k != key);
        Some(e)
    }

    /// Keys in insertion order.
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.order.iter()
    }

    /// `(key, entry)` in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &PoolEntry)> {
        self.order.iter().filter_map(|k| self.map.get(k).map(|e| (k, e)))
    }
}

/// `{like, score, reasons}` of `person_info`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PersonInfo {
    pub like: bool,
    pub score: f64,
    pub reasons: Vec<String>,
}

/// One suggestion of a group: a glossary entity, a glossary person candidate, or (with sources) a person only a source knows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sugg {
    pub entity_id: Option<String>,
    pub score: f64,
    pub band: String,
    pub reasons: Vec<String>,
    /// The member surface that scored best.
    pub via: Option<String>,
    pub definition: Option<String>,
    /// Entity type (`type`), name.
    pub ty: Option<String>,
    pub name: Option<String>,
    /// `new_from_source` for a source-only candidate.
    pub kind: Option<String>,
    pub ext_id: Option<String>,
    pub external_ref: Option<Value>,
    /// `glossary person` for the candidates of `person_candidates`.
    pub source: Option<String>,
    pub source_unique: bool,
    pub ambiguous_scope: bool,
}

/// One concept group: variants of one surface merged through the matcher's links.
#[derive(Debug, Clone)]
pub struct Group {
    pub gid: String,
    pub members: Vec<String>,
    pub keys: Vec<String>,
    pub head: String,
    pub type_guess: String,
    pub docs: BTreeSet<String>,
    pub facts: BTreeSet<String>,
    pub facts_alone: usize,
    pub owners: BTreeSet<String>,
    pub subjects: BTreeSet<String>,
    pub quotes: Vec<Quote>,
    pub impact: usize,
    /// The distinct forms of `members` (`_distinct`).
    pub forms: Vec<String>,
    pub person: PersonInfo,
    pub person_cands: Vec<Sugg>,
    /// 1-based rank in `State.groups`.
    pub rank: usize,
    pub loader: Option<DocLoader>,
    /// `_sugg`: the cached top-3 suggestions (filled by `suggest`).
    pub sugg: OnceCell<Vec<Sugg>>,
    /// what answering it is worth (`tks.backlog.score_groups`, CB-5); 0 = dormant
    pub payoff: f64,
    pub payoff_parts: crate::backlog::PayoffParts,
    /// the task-phrase shape when every form states an action (GQ-1)
    pub task_phrase: Option<&'static str>,
    pub dormant: bool,
}

/// Everything the queue / stats / pack / review need, computed once from a store snapshot.
#[derive(Debug)]
pub struct State {
    pub pool: Pool,
    /// open staged fact id -> keys of its unresolved endpoints
    pub fact_u: BTreeMap<String, BTreeSet<String>>,
    /// `rec_id` -> side (`owner` | `subject`) -> key
    pub commit_u: BTreeMap<String, BTreeMap<String, String>>,
    pub groups: Vec<Group>,
    /// surface key -> index into `groups`
    pub by_key: BTreeMap<String, usize>,
    pub idx: Index,
    pub hidden_generic: usize,
    /// key -> auto-decision rows (`contradicted` / `auto_contradicted` / `held`)
    pub flags: BTreeMap<String, Vec<Row>>,
    pub doc_loader: Option<DocLoader>,
}

/// The arguments of [`analyze`].
#[derive(Debug, Clone, Default)]
pub struct AnalyzeOpts {
    pub include_generic: bool,
    pub include_mentions: bool,
    /// Document text by id (the corpus manifest loader); `None` = no document evidence.
    pub doc_loader: Option<DocLoader>,
    /// The workspace's backlog policy and query log (the queue order is the payoff, `tks.backlog.rank`); `None` = the default
    /// policy and no query log.
    pub backlog: Option<crate::backlog::BacklogCtx>,
    /// The pair-score file the analysis reads and writes (`C.persistent_scores(C.score_cache_path(store))`); `None` = memory only.
    pub score_cache: Option<std::path::PathBuf>,
}

const MAX_QUOTES: usize = 60;

fn text(r: &Row, key: &str) -> Option<String> {
    row_str(r, key).map(str::to_string)
}

fn truthy(s: Option<&str>) -> Option<&str> {
    s.filter(|x| !x.is_empty())
}

/// `_spans`: the strings of a JSON list (empty when it does not parse as one).
fn spans_of(text: Option<&str>) -> Vec<String> {
    let t = text.filter(|t| !t.is_empty()).unwrap_or("[]");
    match tks_core::json::parse_str(t) {
        Ok(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
        _ => Vec::new(),
    }
}

struct Collector<'a> {
    store: &'a dyn Store,
    ignored: BTreeSet<String>,
    closed: BTreeSet<String>,
    cache: BTreeMap<String, bool>,
    pool: Pool,
}

impl Collector<'_> {
    fn unresolved(&mut self, surface: &str) -> Result<bool> {
        let k = key_of(surface);
        if let Some(v) = self.cache.get(&k) {
            return Ok(*v);
        }
        let v = self.store.resolve_entity(surface)?.is_none();
        self.cache.insert(k, v);
        Ok(v)
    }

    fn add(&mut self, surface: &str, doc: Option<&str>, tg: Option<&str>, quote: Option<&str>) {
        let k = key_of(surface);
        if k.is_empty() || self.ignored.contains(&k) || self.closed.contains(&k) {
            return;
        }
        let e = self.pool.entry(&k);
        *e.forms.entry(collapse(surface)).or_insert(0) += 1;
        if let Some(d) = truthy(doc) {
            e.docs.insert(doc_key(d)); // `x` and `x.md` are one document (rows written before / after storage 5)
        }
        if let Some(t) = truthy(tg).filter(|t| t.to_lowercase() != "unknown") {
            *e.tg.entry(t.to_string()).or_insert(0) += 1;
        }
        if let Some(q) = truthy(quote)
            && e.quotes.len() < MAX_QUOTES
        {
            e.quotes.push(Quote {
                quote: collapse(q),
                doc: doc.map(str::to_string),
            });
        }
    }
}

/// D39: the extractor typed the surface Person (any case).
#[must_use]
pub fn typed_person(type_guess: Option<&str>) -> bool {
    type_guess.is_some_and(|t| t.trim().eq_ignore_ascii_case("person"))
}

type FactU = BTreeMap<String, BTreeSet<String>>;
type CommitU = BTreeMap<String, BTreeMap<String, String>>;

/// `_collect_pool`.
#[allow(clippy::too_many_lines)]
fn collect_pool(store: &dyn Store, include_mentions: bool) -> Result<(Pool, FactU, CommitU)> {
    let ignored = store.ignore_surfaces_list()?.iter().map(|s| key_of(s)).collect();
    let closed = store
        .query("SELECT surface FROM clarifications WHERE status<>'open'", &[])?
        .iter()
        .map(|r| key_of(row_str(r, "surface").unwrap_or_default()))
        .collect();
    let mut c = Collector {
        store,
        ignored,
        closed,
        cache: BTreeMap::new(),
        pool: Pool::default(),
    };
    let mut fact_u: FactU = BTreeMap::new();
    let mut commit_u: CommitU = BTreeMap::new();
    for r in store.query(
        "SELECT surface, first_doc, type_guess FROM clarifications WHERE status='open' ORDER BY surface, id",
        &[],
    )? {
        let surface = text(&r, "surface").unwrap_or_default();
        if c.unresolved(&surface)? {
            c.add(
                &surface,
                row_str(&r, "first_doc"),
                row_str(&r, "type_guess"),
                None,
            );
        }
    }
    for r in store.staged_facts(Some("open"))? {
        let spans = spans_of(row_str(&r, "source_spans_json"));
        let mut u: BTreeSet<String> = BTreeSet::new();
        let subj_entity = truthy(row_str(&r, "subject_entity_id"));
        let subj_surface = truthy(row_str(&r, "subject_surface")).or_else(|| {
            if subj_entity.is_none() {
                truthy(row_str(&r, "subject"))
            } else {
                None
            }
        });
        for (surf, eid, tg) in [
            (subj_surface, subj_entity, row_str(&r, "subject_type_guess")),
            (
                truthy(row_str(&r, "object_surface")),
                truthy(row_str(&r, "object_entity_id")),
                row_str(&r, "object_type_guess"),
            ),
        ] {
            let Some(surf) = surf else { continue };
            if eid.is_some() || !c.unresolved(surf)? {
                continue;
            }
            let doc = row_str(&r, "source_doc");
            u.insert(key_of(surf));
            c.add(surf, doc, tg, spans.first().map(String::as_str));
            for sp in spans.iter().skip(1).take(2) {
                c.add(surf, doc, None, Some(sp));
            }
        }
        if !u.is_empty() {
            fact_u.insert(text(&r, "fact_id").unwrap_or_default(), u);
        }
    }
    if store.has_table("commitments")? {
        let gone = store.withdrawn_ids("commitment")?; // records a newer document revision withdrew are history, not evidence
        for r in store.query(
            "SELECT rec_id, owner_surface, owner_entity_id, subject_surface, subject_entity_id, source_doc, quote \
             FROM commitments ORDER BY rec_id",
            &[],
        )? {
            if row_str(&r, "rec_id").is_some_and(|id| gone.contains(id)) {
                continue;
            }
            let mut sides: BTreeMap<String, String> = BTreeMap::new();
            for side in ["owner", "subject"] {
                let surf = truthy(row_str(&r, &format!("{side}_surface")));
                let eid = truthy(row_str(&r, &format!("{side}_entity_id")));
                if let Some(surf) = surf
                    && eid.is_none() && c.unresolved(surf)? {
                        sides.insert(side.to_string(), key_of(surf));
                        c.add(surf, row_str(&r, "source_doc"), None, row_str(&r, "quote"));
                    }
            }
            if !sides.is_empty() {
                commit_u.insert(text(&r, "rec_id").unwrap_or_default(), sides);
            }
        }
    }
    if store.has_table("staged_entities")? {
        for r in store.staged_entities()? {
            let surface = text(&r, "surface").unwrap_or_default();
            let k = key_of(&surface);
            // D39 (digest-review): a name the model typed Person that the registry does not know is a review question by itself
            // (a new person, or a mistyped vendor / team), so it joins the pool without another use
            let typed_person = typed_person(row_str(&r, "type_guess"));
            if c.pool.contains(&k) || ((include_mentions || typed_person) && c.unresolved(&surface)?) {
                c.add(
                    &surface,
                    row_str(&r, "doc"),
                    row_str(&r, "type_guess"),
                    row_str(&r, "quote"),
                );
            }
        }
    }
    for r in store.query(
        "SELECT surface, doc FROM unresolved_mentions ORDER BY surface, doc",
        &[],
    )? {
        let k = key_of(row_str(&r, "surface").unwrap_or_default());
        if let Some(e) = c.pool.get_mut(&k)
            && let Some(d) = row_str(&r, "doc")
        {
            e.docs.insert(doc_key(d));
        }
    }
    Ok((c.pool, fact_u, commit_u))
}

fn most_frequent_of(counter: &BTreeMap<String, i64>) -> Option<String> {
    most_frequent_counts(counter.iter().map(|(k, v)| (k.as_str(), *v)))
}

static DEFAULT_DOC_LOADER: std::sync::Mutex<Option<DocLoader>> = std::sync::Mutex::new(None);

/// `triage.DEFAULT_DOC_LOADER`: the loader every [`analyze`] without its own uses (the reference's clarify CLI sets it from the
/// corpus manifest for `queue`, `export`, `stats`, `review`, `enrich`; a Level-1 server leaves it unset, so its evidence never
/// falls back to the source document's sentences).
pub fn set_default_doc_loader(loader: Option<DocLoader>) {
    if let Ok(mut g) = DEFAULT_DOC_LOADER.lock() {
        *g = loader;
    }
}

fn default_doc_loader() -> Option<DocLoader> {
    DEFAULT_DOC_LOADER.lock().ok().and_then(|g| g.clone())
}

/// Pool of unresolved surfaces -> concept groups ranked by impact (descending); the pair scores persist in `opts.score_cache`.
pub fn analyze(store: &dyn Store, opts: &AnalyzeOpts) -> Result<State> {
    let g = tks_candidates::PersistentScores::open(opts.score_cache.clone());
    let r = analyze_unscoped(store, opts);
    if r.is_err() {
        g.abandon();
    }
    r
}

#[allow(clippy::too_many_lines)]
fn analyze_unscoped(store: &dyn Store, opts: &AnalyzeOpts) -> Result<State> {
    let loader = opts.doc_loader.clone().or_else(default_doc_loader);
    let (mut pool, fact_u, commit_u) = collect_pool(store, opts.include_mentions)?;
    let reg = matcher_registry(store)?;
    let idx = Index::new(&reg);
    let mut hidden_generic = 0;
    if !opts.include_generic {
        let generic: Vec<String> = pool
            .iter()
            .filter(|(_, e)| most_frequent_of(&e.forms).is_some_and(|f| is_generic(&f)))
            .map(|(k, _)| k.clone())
            .collect();
        for k in generic {
            pool.remove(&k);
            hidden_generic += 1;
        }
    }
    let mut touch_f: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (fid, u) in &fact_u {
        for k in u {
            touch_f.entry(k).or_default().insert(fid);
        }
    }
    let mut touch_c: BTreeMap<&str, BTreeSet<(&str, &str)>> = BTreeMap::new();
    for (rid, sides) in &commit_u {
        for (side, k) in sides {
            touch_c.entry(k).or_default().insert((rid, side));
        }
    }
    let display: BTreeMap<String, String> = pool
        .iter()
        .map(|(k, e)| (k.clone(), most_frequent_of(&e.forms).unwrap_or_default()))
        .collect_btree();
    let items: BTreeMap<String, Item> = pool
        .iter()
        .map(|(k, e)| {
            (
                display[k].clone(),
                Item {
                    docs: Docs::Set(e.docs.clone()),
                    type_guess: most_frequent_of(&e.tg),
                },
            )
        })
        .collect_btree();
    let clusters = if items.is_empty() {
        Vec::new()
    } else {
        cluster_surfaces(&items, Some(&reg), LIKELY)
    };
    let rev: BTreeMap<&str, &str> = display
        .iter()
        .map(|(k, v)| (v.as_str(), k.as_str()))
        .collect_btree();
    let mut placed: BTreeSet<String> = BTreeSet::new();
    let mut raw_groups: Vec<(Vec<String>, Vec<String>, Option<String>)> = Vec::new();
    for c in &clusters {
        let mut ms: Vec<&Member> = c.members.iter().collect();
        ms.sort_by_dyn(|a, b| {
            b.docs
                .cmp(&a.docs)
                .then_with(|| a.surface.chars().count().cmp(&b.surface.chars().count()))
                .then_with(|| a.surface.cmp(&b.surface))
        });
        let mut members: Vec<String> = ms.iter().map(|m| m.surface.clone()).collect();
        members.sort_by_key_dyn(|s| *s != c.head);
        let keys: Vec<String> = members
            .iter()
            .map(|m| rev.get(m.as_str()).map_or_else(String::new, |k| (*k).to_string()))
            .collect();
        placed.extend(keys.iter().cloned());
        raw_groups.push((members, keys, Some(c.type_guess.clone())));
    }
    for k in pool.keys() {
        if !placed.contains(k) {
            raw_groups.push((vec![display[k].clone()], vec![k.clone()], None));
        }
    }
    let mut out: Vec<Group> = Vec::new();
    for (members, keys, tg) in raw_groups {
        let ks: BTreeSet<&str> = keys.iter().map(String::as_str).collect();
        let mut docs: BTreeSet<String> = BTreeSet::new();
        let mut facts: BTreeSet<String> = BTreeSet::new();
        let mut owners: BTreeSet<String> = BTreeSet::new();
        let mut subjects: BTreeSet<String> = BTreeSet::new();
        let mut quotes: Vec<Quote> = Vec::new();
        let mut guesses: BTreeMap<String, i64> = BTreeMap::new();
        for k in &keys {
            if let Some(e) = pool.get(k) {
                docs.extend(e.docs.iter().cloned());
                quotes.extend(e.quotes.iter().cloned());
                for (g, n) in &e.tg {
                    *guesses.entry(g.clone()).or_insert(0) += n;
                }
            }
            if let Some(f) = touch_f.get(k.as_str()) {
                facts.extend(f.iter().map(|x| (*x).to_string()));
            }
            for (r, side) in touch_c.get(k.as_str()).into_iter().flatten() {
                if *side == "owner" {
                    owners.insert((*r).to_string());
                } else {
                    subjects.insert((*r).to_string());
                }
            }
        }
        let alone = facts
            .iter()
            .filter(|f| {
                fact_u
                    .get(*f)
                    .is_some_and(|u| u.iter().all(|k| ks.contains(k.as_str())))
            })
            .count();
        let tgv = most_frequent_of(&guesses)
            .or_else(|| tg.filter(|t| !t.is_empty() && t != "unknown"))
            .unwrap_or_else(|| "unknown".to_string());
        let mut sorted_keys = keys.clone();
        sorted_keys.sort_dyn();
        let gid = format!(
            "g{}",
            &tks_owner_rule::sha1_hex(sorted_keys.join("|").as_bytes())[..8]
        );
        let impact = facts.len() + owners.len() + subjects.len() + docs.len();
        out.push(Group {
            gid,
            head: members[0].clone(),
            forms: distinct(&members),
            members,
            keys,
            type_guess: tgv,
            docs,
            facts,
            facts_alone: alone,
            owners,
            subjects,
            quotes,
            impact,
            person: PersonInfo::default(),
            person_cands: Vec::new(),
            rank: 0,
            loader: loader.clone(),
            sugg: OnceCell::new(),
            payoff: 0.0,
            payoff_parts: crate::backlog::PayoffParts::default(),
            task_phrase: None,
            dormant: false,
        });
    }
    out.sort_by_dyn(|a, b| {
        b.impact
            .cmp(&a.impact)
            .then_with(|| b.docs.len().cmp(&a.docs.len()))
            .then_with(|| a.head.to_lowercase().cmp(&b.head.to_lowercase()))
    });
    let people = person_pool(store, &idx)?;
    let mut by_key = BTreeMap::new();
    for (i, g) in out.iter_mut().enumerate() {
        let (info, cands) = person_info(&idx, g, &people);
        g.person = info;
        g.person_cands = cands;
        g.rank = i + 1;
        for k in &g.keys {
            by_key.insert(k.clone(), i);
        }
    }
    let mut flags: BTreeMap<String, Vec<Row>> = BTreeMap::new();
    if store.has_table("auto_decisions")? {
        for r in store.query(
            &format!(
                "SELECT surface_key, state, detail, confidence, evidence_json, rule_json FROM auto_decisions \
                 WHERE state IN ('contradicted','auto_contradicted','held') ORDER BY surface_key, {}",
                store.dialect().decision_order(false)
            ),
            &[],
        )? {
            flags
                .entry(text(&r, "surface_key").unwrap_or_default())
                .or_default()
                .push(r);
        }
    }
    let mut st = State {
        pool,
        fact_u,
        commit_u,
        groups: out,
        by_key,
        idx,
        hidden_generic,
        flags,
        doc_loader: loader,
    };
    // the queue order is the payoff of answering (tks.backlog, CB-5); dormant groups last
    let default_ctx = crate::backlog::BacklogCtx::default();
    crate::backlog::rank(&mut st, store, opts.backlog.as_ref().unwrap_or(&default_ctx))?;
    Ok(st)
}

// --- kinds and people -------------------------------------------------------------------------

/// One Person entity with every form that can name it: `(entity_id, name, first, last, forms)`.
#[derive(Debug, Clone)]
pub struct PersonEntry {
    pub entity_id: String,
    pub name: String,
    pub first: String,
    pub last: String,
    pub forms: BTreeSet<String>,
}

fn ascii_words(s: &str, upper: bool) -> Vec<String> {
    s.split(|c: char| !(c.is_ascii_lowercase() || (upper && c.is_ascii_uppercase())))
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

fn compact_of(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect()
}

/// `_person_pool`.
pub fn person_pool(store: &dyn Store, idx: &Index) -> Result<Vec<PersonEntry>> {
    let mut aliases: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for a in store.aliases_all()? {
        aliases
            .entry(text(&a, "entity_id").unwrap_or_default())
            .or_default()
            .insert(text(&a, "alias").unwrap_or_default());
    }
    let mut out = Vec::new();
    for e in &idx.entities {
        if e.type_id != "Person" {
            continue;
        }
        let toks = ascii_words(&e.name, true);
        let mut forms: BTreeSet<String> = BTreeSet::new();
        forms.insert(e.entity_id.to_lowercase());
        forms.insert(e.name.to_lowercase());
        for a in aliases.get(&e.entity_id).into_iter().flatten() {
            forms.insert(a.to_lowercase());
        }
        out.push(PersonEntry {
            entity_id: e.entity_id.clone(),
            name: e.name.clone(),
            first: toks.first().map(|t| t.to_lowercase()).unwrap_or_default(),
            last: if toks.len() > 1 {
                toks[toks.len() - 1].to_lowercase()
            } else {
                String::new()
            },
            forms,
        });
    }
    Ok(out)
}

fn q3f(x: f64) -> f64 {
    tks_core::numeric::q3f(x).unwrap_or(x)
}

/// `person_candidates`: glossary people whose first name / alias / handle matches one of `members` (never binds anything).
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn person_candidates(idx: &Index, members: &[String], people: &[PersonEntry], top: usize) -> Vec<Sugg> {
    let mut best: BTreeMap<String, (f64, Vec<String>)> = BTreeMap::new();
    let mut offer = |eid: &str, score: f64, why: String| {
        if best.get(eid).is_none_or(|b| score > b.0) {
            best.insert(eid.to_string(), (q3f(score), vec![why]));
        }
    };
    for m in members {
        let low = collapse(m).to_lowercase();
        let low = low.trim_start_matches('@').to_string();
        let toks = ascii_words(&low, false);
        let compact = compact_of(&low);
        for p in people {
            let (first, last) = (p.first.as_str(), p.last.as_str());
            let name = &p.name;
            let same_form = p.forms.contains(&low) || p.forms.iter().any(|f| compact_of(f) == compact);
            let t0 = toks.first().map_or("", String::as_str);
            let tl = toks.last().map_or("", String::as_str);
            if same_form {
                offer(
                    &p.entity_id,
                    1.0,
                    "same alias/handle/name as the glossary entry".into(),
                );
            } else if toks.len() == 1 && !first.is_empty() && t0 == first {
                offer(&p.entity_id, 0.85, format!("first name of {name}"));
            } else if toks.len() == 1
                && !first.is_empty()
                && t0.chars().count() >= 3
                && first.starts_with(t0)
                && t0 != first
            {
                offer(
                    &p.entity_id,
                    0.6,
                    format!("short form (prefix) of the first name of {name}"),
                );
            } else if toks.len() >= 2
                && !first.is_empty()
                && !last.is_empty()
                && t0 == first
                && tl.chars().count() == 1
                && last.starts_with(tl)
            {
                offer(&p.entity_id, 0.8, format!("first name + last initial of {name}"));
            } else if toks.len() >= 2
                && !first.is_empty()
                && !last.is_empty()
                && tl == last
                && t0.chars().next() == first.chars().next()
            {
                offer(
                    &p.entity_id,
                    if t0 == first { 0.95 } else { 0.8 },
                    format!("initial/first name + last name of {name}"),
                );
            } else if toks.len() == 1 && !first.is_empty() && !last.is_empty() && {
                let f0: String = first.chars().take(1).collect();
                let f2: String = first.chars().take(2).collect();
                let l1: String = last.chars().take(1).collect();
                let l3: String = last.chars().take(3).collect();
                [
                    format!("{f0}{last}"),
                    format!("{first}{l1}"),
                    format!("{f2}{last}"),
                    format!("{f0}{l3}"),
                ]
                .contains(&compact)
            } {
                offer(
                    &p.entity_id,
                    0.7,
                    format!("handle pattern (first initial + last name) of {name}"),
                );
            } else if toks.len() == 1 && !last.is_empty() && t0 == last {
                offer(&p.entity_id, 0.55, format!("last name of {name}"));
            }
        }
    }
    let same_first: Vec<String> = best
        .iter()
        .filter(|(_, c)| c.1.iter().any(|r| r.starts_with("first name of")))
        .map(|(e, _)| e.clone())
        .collect();
    if same_first.len() > 1 {
        let n = same_first.len();
        for eid in &same_first {
            if let Some(c) = best.get_mut(eid) {
                #[allow(clippy::cast_precision_loss)]
                let dec = 0.05 * (n - 1) as f64;
                c.0 = q3f(0.6_f64.max(c.0 - dec));
                c.1.push(format!("ambiguous: {n} people share this first name"));
            }
        }
    }
    let mut out: Vec<(String, f64, Vec<String>)> = best.into_iter().map(|(e, (s, r))| (e, s, r)).collect();
    out.sort_by_dyn(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out.truncate(top);
    out.into_iter()
        .map(|(eid, score, reasons)| {
            let name = idx.position(&eid).map(|i| idx.entities[i].name.clone());
            Sugg {
                entity_id: Some(eid),
                score,
                band: band(score).to_string(),
                reasons,
                ty: Some("Person".into()),
                name,
                definition: None,
                source: Some("glossary person".into()),
                ..Sugg::default()
            }
        })
        .collect()
}

/// `person_info`: `({like, score, reasons}, candidates)`. People-like = typed Person, or a name-shaped surface that is an owner of
/// commitments or matches a glossary person; never when the extractor typed it as something else.
#[must_use]
pub fn person_info(idx: &Index, g: &Group, people: &[PersonEntry]) -> (PersonInfo, Vec<Sugg>) {
    let guess = g.type_guess.to_lowercase();
    if !matches!(guess.as_str(), "" | "unknown" | "person") {
        return (PersonInfo::default(), Vec::new());
    }
    let shapes: Vec<&str> = g.members.iter().filter_map(|m| person_shape(m)).collect();
    let is_person = guess == "person";
    let cands = if !shapes.is_empty() || is_person {
        person_candidates(idx, &g.members, people, 3)
    } else {
        Vec::new()
    };
    let mut reasons = Vec::new();
    let mut score = 0.0_f64;
    if is_person {
        reasons.push("typed Person".to_string());
        score += 0.6;
    }
    if let Some(s) = shapes.first() {
        reasons.push(format!("shaped like a {}", s.replace('_', " ")));
        score += 0.25;
    }
    if !g.owners.is_empty() {
        reasons.push(format!("owner of {} commitment(s)", g.owners.len()));
        score += 0.2;
    }
    if let Some(c) = cands.first().filter(|c| c.score >= 0.6) {
        reasons.push(format!(
            "matches glossary person {}",
            c.entity_id.clone().unwrap_or_default()
        ));
        score += 0.2;
    }
    let strong = cands.first().is_some_and(|c| c.score >= 0.6);
    let short_shape = shapes
        .iter()
        .any(|x| matches!(*x, "first_name" | "handle" | "initials"));
    let like = is_person || (!shapes.is_empty() && (strong || (!g.owners.is_empty() && short_shape)));
    let score = tks_core::numeric::qf(score.min(1.0), 2).unwrap_or(score);
    (PersonInfo { like, score, reasons }, cands)
}

/// `person | service | project | team | concept | unknown` (people-like wins over a missing type guess).
#[must_use]
pub fn kind_of(g: &Group) -> &'static str {
    if g.person.like {
        return "person";
    }
    match g.type_guess.to_lowercase().as_str() {
        "service" => "service",
        "project" => "project",
        "team" => "team",
        "concept" => "concept",
        _ => "unknown",
    }
}

pub const KINDS: [&str; 6] = ["person", "service", "project", "team", "concept", "unknown"];

/// `filter_groups`: groups with at least `min_docs` documents of the given kind (`any` keeps all).
#[must_use]
pub fn filter_groups<'a>(st: &'a State, min_docs: usize, kind: &str) -> Vec<&'a Group> {
    let kind = if kind.is_empty() {
        "any".to_string()
    } else {
        kind.to_lowercase()
    };
    st.groups
        .iter()
        .filter(|g| g.docs.len() >= min_docs && (kind == "any" || kind_of(g) == kind))
        .collect()
}

/// `doccat.doc_key`: a trailing `.md` is not part of a document key.
pub(crate) fn doc_key(d: &str) -> String {
    d.strip_suffix(".md").unwrap_or(d).to_string()
}
