//! Pass 4 of the multi-pass pipeline: reconcile the pass-2, pass-3 and relations records of ONE document (code, no model).
//! Port of `tks/passes_reconcile.py`; the rules are in its module docstring.
//!
//! `reconcile(text, chunks, stored, meta, resolve)` -> `{facts, records, entities, unresolved_mentions, stats, [rejected]}`. `stored` is the
//! ordered list of validated chunk answers `[{stage, chunk, response, by?}]`. Output items keep the extraction schemas plus `sources`
//! (`pass2:c003`) and, when relevant, `conflict` / `conflict_with`.

use crate::util::{clen, nws, str_at, truthy};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tks_candidates::normalize;
use tks_chunker::{locate, norm_ws};
use tks_core::CollectBTree;
use tks_core::SortDyn;
use tks_ontology::{Cardinality, ObjectKind, PREDICATES, json_type};
use tks_owner_rule::shapes::problem;
use tks_textnorm::loose_key;

/// `resolve(surface) -> entity id` of the registry (`store.resolve_entity`).
pub type Resolver<'a> = &'a dyn Fn(&str) -> Option<String>;

const NEAR: f64 = 0.6;
const QUOTE_SPAN: f64 = 0.8;

fn toks(s: &str) -> Vec<String> {
    normalize(s).split_whitespace().map(str::to_string).collect()
}

fn toks_v(v: &Value, k: &str) -> Vec<String> {
    toks(str_at(v, k).unwrap_or(""))
}

fn overlap(a: &[String], b: &[String]) -> f64 {
    let sa: BTreeSet<&String> = a.iter().collect();
    let sb: BTreeSet<&String> = b.iter().collect();
    let m = sa.len().min(sb.len());
    if m == 0 {
        return 0.0;
    }
    if m < 3 {
        return if sa == sb { 1.0 } else { 0.0 };
    }
    #[allow(clippy::cast_precision_loss)] // token counts
    {
        sa.intersection(&sb).count() as f64 / m as f64
    }
}

fn nums(toks: &[String]) -> BTreeSet<&String> {
    toks.iter()
        .filter(|t| t.chars().any(tks_candidates::pychars::is_digit))
        .collect()
}

fn name_compat(a: Option<&str>, b: Option<&str>) -> bool {
    let ta: BTreeSet<String> = toks(a.unwrap_or("")).into_iter().collect();
    let tb: BTreeSet<String> = toks(b.unwrap_or("")).into_iter().collect();
    ta.is_empty() || tb.is_empty() || ta.is_subset(&tb) || tb.is_subset(&ta)
}

/// True when each record's owner is a word of ITS OWN text and of neither the other record's text nor quote: the two records
/// address different people and are separate items (the most common false conflict).
fn owner_named_in_own_text_only(da: &Value, db: &Value) -> bool {
    fn own(me: &Value, other: &Value) -> bool {
        let ot = toks_v(me, "owner");
        let Some(first) = ot.first() else {
            return false;
        };
        let mine: BTreeSet<String> = toks_v(me, "text").into_iter().collect();
        let mut theirs: BTreeSet<String> = toks_v(other, "text").into_iter().collect();
        theirs.extend(toks_v(other, "quote"));
        mine.contains(first) && !theirs.contains(first)
    }
    own(da, db) && own(db, da)
}

/// One extracted fact or record with where it was found.
#[derive(Debug, Clone)]
struct Item {
    data: Value,
    src: Vec<String>,
    span: Option<(usize, usize)>,
    rows: BTreeSet<(String, i64)>,
    conflicts: Vec<usize>,
    /// facts: the normalised subject `(entity id when the surface resolves, loose key of the surface)`
    subj: (Option<String>, String),
    /// facts: the RESOLVED value (`d:<ISO day>` / `e:<entity id>`), when it can be resolved
    val: Option<String>,
    /// facts: every distinct quote of the merged facts, the kept fact's first
    quotes: Vec<String>,
    /// facts: items that share only the subject words and differ in value (informational)
    related: Vec<usize>,
}

impl Item {
    fn new(data: &Value, src: &str, chunk: &Value, text: &str, fact_ctx: Option<&Ctx<'_>>) -> Self {
        let q = nws(data, "quote");
        let cid = str_at(chunk, "id").unwrap_or_default();
        let start = chunk.get("start").and_then(Value::as_i64).unwrap_or(0);
        let span = locate(text, &q, start).or_else(|| locate(text, &q, 0));
        let mut rows = BTreeSet::new();
        if let (Some((s0, s1)), Some(rs)) = (
            span,
            chunk
                .get("rows")
                .and_then(Value::as_array)
                .filter(|a| !a.is_empty()),
        ) {
            for r in rs {
                let rstart = r.get("start").and_then(Value::as_u64).unwrap_or(0);
                let rend = r.get("end").and_then(Value::as_u64).unwrap_or(0);
                let rstart = usize::try_from(rstart).unwrap_or(usize::MAX);
                let rend = usize::try_from(rend).unwrap_or(usize::MAX);
                if rstart < s1 && s0 < rend.saturating_add(1) {
                    rows.insert((cid.to_string(), r.get("n").and_then(Value::as_i64).unwrap_or(0)));
                }
            }
        }
        let (subj, val) = fact_ctx.map_or_else(
            || ((None, String::new()), None),
            |c| (c.subject(data), c.value(data)),
        );
        let quotes = if fact_ctx.is_some() && !q.is_empty() {
            vec![q]
        } else {
            Vec::new()
        };
        Self {
            data: data.clone(),
            src: vec![src.to_string()],
            span,
            rows,
            conflicts: Vec::new(),
            subj,
            val,
            quotes,
            related: Vec::new(),
        }
    }

    fn quote(&self) -> String {
        nws(&self.data, "quote")
    }
}

fn span_overlap(a: &Item, b: &Item) -> f64 {
    if let (Some(sa), Some(sb)) = (a.span, b.span) {
        let inter =
            i64::try_from(sa.1.min(sb.1)).unwrap_or(i64::MAX) - i64::try_from(sa.0.max(sb.0)).unwrap_or(0);
        let short = (sa.1 - sa.0).min(sb.1 - sb.0);
        if short > 0 {
            #[allow(clippy::cast_precision_loss)] // offsets
            return inter.max(0) as f64 / short as f64;
        }
        return 0.0;
    }
    let (qa, qb) = (normalize(&a.quote()), normalize(&b.quote()));
    if !qa.is_empty() && !qb.is_empty() && (qa.contains(&qb) || qb.contains(&qa)) {
        return 1.0;
    }
    0.0
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Rel {
    Dup,
    /// XF-5: one sentence read twice with another kind or status: one item, the first reading kept
    DupReading,
    Conflict,
    /// facts that only share subject words and differ in value on a single predicate (a note, never a conflict)
    Related,
}

// ---------------------------------------------------------------------------------------------------------- records

/// XF-5: records on one located sentence whose texts share this much are one item, whatever kind / status.
pub const SAME_SENTENCE_TEXT: f64 = 0.6;
/// XF-7: a review addition on a listed item's sentence with this much text in common re-states it.
pub const RESTATED_TEXT: f64 = 0.5;

/// `_same_sentence(a, b, text_min)`: the two records stand on one located sentence (spans overlapping `QUOTE_SPAN` of the shorter)
/// and say the same thing (text tokens overlapping `text_min`), with no owner-addressed split. An event and a milestone of one
/// sentence are two items (a slip is both).
fn same_sentence(a: &Item, b: &Item, text_min: f64) -> bool {
    let kinds: BTreeSet<Option<&str>> = [str_at(&a.data, "kind"), str_at(&b.data, "kind")]
        .into_iter()
        .collect();
    if kinds == [Some("event"), Some("milestone")].into_iter().collect() {
        return false;
    }
    if span_overlap(a, b) < QUOTE_SPAN {
        return false;
    }
    if overlap(&toks_v(&a.data, "text"), &toks_v(&b.data, "text")) < text_min {
        return false;
    }
    if !a.rows.is_empty() && !b.rows.is_empty() && a.rows.is_disjoint(&b.rows) {
        return false;
    }
    name_compat(str_at(&a.data, "owner"), str_at(&b.data, "owner"))
        || !owner_named_in_own_text_only(&a.data, &b.data)
}

fn record_relation(a: &Item, b: &Item) -> Option<Rel> {
    let (da, db) = (&a.data, &b.data);
    let status_of = |d: &Value| -> String {
        d.get("status")
            .filter(|v| truthy(Some(v)))
            .and_then(Value::as_str)
            .unwrap_or("open")
            .to_string()
    };
    if da.get("kind") != db.get("kind") || status_of(da) != status_of(db) {
        // XF-5: one sentence read twice with another kind or status (a decision-log row as decision and action, a worklog line as
        // event and action) is ONE item: merged, the first reading's kind and status kept. A different owner or due still makes two.
        if same_sentence(a, b, SAME_SENTENCE_TEXT)
            && name_compat(str_at(da, "owner"), str_at(db, "owner"))
            && !(truthy(da.get("due")) && truthy(db.get("due")) && da.get("due") != db.get("due"))
        {
            return Some(Rel::DupReading);
        }
        if da.get("kind") != db.get("kind") {
            return None;
        }
    }
    let (ta, tb) = (toks_v(da, "text"), toks_v(db, "text"));
    let so = span_overlap(a, b);
    let ov = overlap(&ta, &tb).max(overlap(&toks(&a.quote()), &toks(&b.quote())));
    let similar = so >= QUOTE_SPAN || ov >= NEAR || (!ta.is_empty() && ta == tb);
    if !similar {
        return None;
    }
    if so < QUOTE_SPAN && ta != tb {
        let mut qa = toks(&a.quote());
        let mut qb = toks(&b.quote());
        let mut xa = ta.clone();
        xa.append(&mut qa);
        let mut xb = tb.clone();
        xb.append(&mut qb);
        let (na, nb) = (nums(&xa), nums(&xb));
        if !na.is_empty() && !nb.is_empty() && na != nb {
            return None;
        }
        if !a.rows.is_empty() && !b.rows.is_empty() && a.rows.is_disjoint(&b.rows) {
            return None;
        }
    }
    if !name_compat(str_at(da, "owner"), str_at(db, "owner")) {
        if owner_named_in_own_text_only(da, db) {
            return None; // "A to update X" / "B to update X": two owner-addressed items, not one item twice
        }
        return Some(Rel::Conflict);
    }
    if truthy(da.get("due")) && truthy(db.get("due")) && da.get("due") != db.get("due") {
        return Some(Rel::Conflict);
    }
    let status = |d: &Value| -> Value {
        d.get("status")
            .filter(|v| truthy(Some(v)))
            .cloned()
            .unwrap_or_else(|| json!("open"))
    };
    if status(da) != status(db) {
        return Some(Rel::Conflict);
    }
    Some(Rel::Dup)
}

fn record_rank(d: &Value) -> (usize, usize, usize) {
    let filled = ["owner", "subject", "due", "due_raw", "date_direction"]
        .iter()
        .filter(|k| truthy(d.get(**k)))
        .count();
    (filled, clen(&nws(d, "text")), clen(&nws(d, "quote")))
}

fn merge_sources(kept: &mut Item, new: &Item) {
    for s in &new.src {
        if !kept.src.contains(s) {
            kept.src.push(s.clone());
        }
    }
    for q in &new.quotes {
        // the merged fact's wording stays as evidence
        if !kept.quotes.contains(q) {
            kept.quotes.push(q.clone());
        }
    }
    if kept.val.is_none() {
        kept.val.clone_from(&new.val);
    }
}

/// `_merge_reading`: a second reading of one sentence: the kept (first) reading's kind, status and fields stay; empty owner / subject
/// / due are filled (XF-5).
fn merge_reading(kept: &mut Item, new: &Item) {
    let mut d = kept.data.clone();
    for k in ["owner", "subject"] {
        if !truthy(d.get(k)) && truthy(new.data.get(k)) {
            d[k] = new.data[k].clone();
        }
    }
    if !truthy(d.get("due"))
        && !truthy(d.get("due_raw"))
        && (truthy(new.data.get("due")) || truthy(new.data.get("due_raw")))
    {
        for k in ["due", "due_raw", "date_direction"] {
            if truthy(new.data.get(k)) {
                d[k] = new.data[k].clone();
            }
        }
    }
    kept.data = d;
    for s in &new.src {
        if !kept.src.contains(s) {
            kept.src.push(s.clone());
        }
    }
}

fn merge_record(kept: &mut Item, new: &Item) {
    let new_is_rich = record_rank(&new.data) > record_rank(&kept.data);
    let (rich, poor): (&Item, &Item) = if new_is_rich { (new, &*kept) } else { (&*kept, new) };
    let mut d = rich.data.clone();
    for k in ["owner", "subject"] {
        if !truthy(d.get(k)) && truthy(poor.data.get(k)) {
            d[k] = poor.data[k].clone();
        }
    }
    if !truthy(d.get("due"))
        && !truthy(d.get("due_raw"))
        && (truthy(poor.data.get("due")) || truthy(poor.data.get("due_raw")))
    {
        for k in ["due", "due_raw", "date_direction"] {
            if truthy(poor.data.get(k)) {
                d[k] = poor.data[k].clone();
            }
        }
    }
    let (span, rows) = (rich.span, rich.rows.clone());
    kept.data = d;
    kept.span = span;
    kept.rows = rows;
    merge_sources(kept, new);
}

// ------------------------------------------------------------------------------------------------------------ facts

fn qual_key(d: &Value) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = d
        .get("qualifiers")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(k, x)| {
                    (
                        k.clone(),
                        x.as_str()
                            .map_or_else(|| tks_core::pyval::py_str(x), str::to_string),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_dyn();
    v
}

fn same_text(a: &str, b: &str) -> bool {
    let (ta, tb) = (toks(a), toks(b));
    ta == tb || overlap(&ta, &tb) >= NEAR
}

/// What the fact relation needs besides the two facts: the document text and meta (to resolve a date) and the entity resolver
/// (`store.resolve_entity`, optional).
struct Ctx<'a> {
    text: &'a str,
    meta: Value,
    resolve: Option<Resolver<'a>>,
}

impl Ctx<'_> {
    fn entity_id(&self, surface: Option<&Value>) -> Option<String> {
        let s = norm_ws(surface.and_then(Value::as_str).unwrap_or(""));
        if s.is_empty() {
            return None;
        }
        // a registry that cannot answer names nothing; an empty id is no id
        self.resolve?(&s).filter(|e| !e.is_empty())
    }

    /// `(entity id or None, loose key of the surface)`: the NORMALISED SUBJECT of a fact.
    fn subject(&self, d: &Value) -> (Option<String>, String) {
        let sub = d.get("subject");
        (
            self.entity_id(sub),
            loose_key(sub.and_then(Value::as_str).unwrap_or(""), false),
        )
    }

    /// The RESOLVED value of a fact, or None when it cannot be resolved: `d:<ISO day>` for a `target_date`, `e:<id>` for an
    /// entity-valued object that resolves in the registry.
    fn value(&self, d: &Value) -> Option<String> {
        let pred = d.get("predicate").and_then(Value::as_str);
        if pred == Some("target_date") {
            let iso = tks_dates::resolve_field(
                d.get("object").unwrap_or(&Value::Null),
                d.get("object_raw").unwrap_or(&Value::Null),
                &self.meta,
                self.text,
                str_at(d, "quote").unwrap_or(""),
                str_at(d, "date_direction"),
                &Value::Null,
            )
            .ok()
            .and_then(|(iso, _)| iso);
            return iso.filter(|i| !i.is_empty()).map(|i| format!("d:{i}"));
        }
        let entity_kind = str_at(d, "object_kind") == Some("entity")
            || pred
                .and_then(tks_ontology::predicate)
                .is_some_and(|p| p.object_kind == ObjectKind::Entity);
        if entity_kind {
            return self.entity_id(d.get("object")).map(|e| format!("e:{e}"));
        }
        None
    }
}

fn same_subject(a: &Item, b: &Item) -> bool {
    let ((ea, ka), (eb, kb)) = (&a.subj, &b.subj);
    (ea.is_some() && ea == eb) || (!ka.is_empty() && ka == kb)
}

fn same_value(a: &Item, b: &Item) -> bool {
    if let (Some(x), Some(y)) = (&a.val, &b.val) {
        return x == y; // both resolved: the resolved values decide
    }
    let obj = |d: &Value| -> String { d.get("object").and_then(Value::as_str).unwrap_or("").to_string() };
    let (oa, ob) = (obj(&a.data), obj(&b.data));
    if same_text(&oa, &ob) {
        return true;
    }
    let ka = loose_key(&oa, false);
    !ka.is_empty() && ka == loose_key(&ob, false)
}

/// `Dup` | `Conflict` | `Related` | None. A conflict needs one SLOT: same predicate, qualifiers and normalised subject.
fn fact_relation(a: &Item, b: &Item) -> Option<Rel> {
    let (da, db) = (&a.data, &b.data);
    if da.get("predicate") != db.get("predicate") || qual_key(da) != qual_key(db) {
        return None;
    }
    let pred = str_at(da, "predicate").and_then(|p| PREDICATES.iter().find(|x| x.id == p));
    let single = pred.is_some_and(|p| p.cardinality == Cardinality::Single)
        && !truthy(da.get("retracts"))
        && !truthy(db.get("retracts"));
    if !same_subject(a, b) {
        // the old criterion (shared subject words) survives only as a note on single-valued predicates with differing values
        if single
            && same_text(
                str_at(da, "subject").unwrap_or(""),
                str_at(db, "subject").unwrap_or(""),
            )
            && !same_value(a, b)
        {
            return Some(Rel::Related);
        }
        return None;
    }
    if same_value(a, b) {
        if truthy(da.get("retracts")) != truthy(db.get("retracts"))
            || da.get("assertion_mode") != db.get("assertion_mode")
        {
            return None;
        }
        return Some(Rel::Dup);
    }
    if single {
        return Some(Rel::Conflict);
    }
    None
}

fn fact_rank(d: &Value) -> (usize, usize) {
    let filled = [
        "valid_from",
        "valid_from_raw",
        "object_raw",
        "date_direction",
        "supersedes",
    ]
    .iter()
    .filter(|k| truthy(d.get(**k)))
    .count();
    let guesses = ["subject_type_guess", "object_type_guess"]
        .iter()
        .filter(|k| truthy(d.get(**k)) && str_at(d, k) != Some("unknown"))
        .count();
    (
        filled + guesses + usize::from(truthy(d.get("qualifiers"))),
        clen(&nws(d, "quote")),
    )
}

fn merge_fact(kept: &mut Item, new: &Item) {
    let new_is_rich = fact_rank(&new.data) > fact_rank(&kept.data);
    let (rich, poor): (&Item, &Item) = if new_is_rich { (new, &*kept) } else { (&*kept, new) };
    let mut d = rich.data.clone();
    for k in ["subject_type_guess", "object_type_guess"] {
        if (!truthy(d.get(k)) || str_at(&d, k) == Some("unknown")) && truthy(poor.data.get(k)) {
            d[k] = poor.data[k].clone();
        }
    }
    if !truthy(d.get("object")) && truthy(poor.data.get("object")) {
        // a merged day keeps the written object when the richer fact only has the raw text
        d["object"] = poor.data["object"].clone();
    }
    let (span, rows) = (rich.span, rich.rows.clone());
    kept.data = d;
    kept.span = span;
    kept.rows = rows;
    merge_sources(kept, new);
}

// ------------------------------------------------------------------------------------------------------------------

/// `{k: v for k, v in d.items() if k not in (sources, conflict, conflict_with, related_subject, evidence_quotes)}`
fn core(d: &Value) -> Value {
    Value::Object(
        d.as_object()
            .map(|m| {
                m.iter()
                    .filter(|(k, _)| {
                        !matches!(
                            k.as_str(),
                            "sources" | "conflict" | "conflict_with" | "related_subject" | "evidence_quotes"
                        )
                    })
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect::<Map<_, _>>()
            })
            .unwrap_or_default(),
    )
}

#[derive(Default, Clone)]
struct Stats {
    exact_duplicates_dropped: u64,
    near_duplicates_merged: u64,
    conflict_items: u64,
    related_subject_items: u64,
    merged_with_evidence: u64,
    /// counters the reference adds to its stats dict when they first happen (`stats.get(k, 0) + 1`), in that order
    extra: Vec<(&'static str, u64)>,
}

impl Stats {
    fn bump(&mut self, key: &'static str) {
        if let Some(e) = self.extra.iter_mut().find(|(k, _)| *k == key) {
            e.1 += 1;
        } else {
            self.extra.push((key, 1));
        }
    }
}

fn fold_items(
    items: &mut [Item],
    order: &[usize],
    relation: fn(&Item, &Item) -> Option<Rel>,
    merge: fn(&mut Item, &Item),
    stats: &mut Stats,
) -> Vec<usize> {
    let mut kept: Vec<usize> = Vec::new();
    for &it in order {
        let mut placed = false;
        for &k in &kept {
            let rel = relation(&items[k], &items[it]);
            if rel == Some(Rel::DupReading) {
                stats.bump("same_sentence_merged");
                let new = items[it].clone();
                merge_reading(&mut items[k], &new);
                placed = true;
                break;
            }
            if rel == Some(Rel::Dup) {
                let same = core(&items[k].data) == core(&items[it].data);
                if same {
                    stats.exact_duplicates_dropped += 1;
                } else {
                    stats.near_duplicates_merged += 1;
                }
                let new = items[it].clone();
                merge(&mut items[k], &new);
                placed = true;
                break;
            }
        }
        if placed {
            continue;
        }
        for &k in &kept {
            match relation(&items[k], &items[it]) {
                Some(Rel::Conflict) => {
                    items[k].conflicts.push(it);
                    items[it].conflicts.push(k);
                }
                Some(Rel::Related) => {
                    items[k].related.push(it);
                    items[it].related.push(k);
                }
                _ => {}
            }
        }
        kept.push(it);
    }
    kept
}

fn emit(items: &[Item], kept: &[usize], prefix: &str, stats: &mut Stats) -> Vec<Value> {
    let ids: BTreeMap<usize, String> = kept
        .iter()
        .enumerate()
        .map(|(n, k)| (*k, format!("{prefix}{}", n + 1)))
        .collect_btree();
    let mut out = Vec::new();
    for &k in kept {
        let it = &items[k];
        let mut d = it.data.clone();
        d["sources"] = json!(it.src);
        if !it.conflicts.is_empty() {
            d["conflict"] = json!(true);
            d["conflict_with"] = json!(it.conflicts.iter().filter_map(|c| ids.get(c)).collect::<Vec<_>>());
            stats.conflict_items += 1;
        }
        if !it.related.is_empty() {
            d["related_subject"] = json!(it.related.iter().filter_map(|c| ids.get(c)).collect::<Vec<_>>());
            stats.related_subject_items += 1;
        }
        if it.quotes.len() > 1 {
            d["evidence_quotes"] = json!(it.quotes);
            stats.merged_with_evidence += 1;
        }
        out.push(d);
    }
    out
}

/// What `reconcile` returns (the reference's dict, in the same key order).
#[derive(Debug, Clone)]
pub struct Reconciled {
    pub value: Value,
}

impl Reconciled {
    pub fn facts(&self) -> &[Value] {
        self.value["facts"].as_array().map_or(&[], Vec::as_slice)
    }
    pub fn records(&self) -> &[Value] {
        self.value["records"].as_array().map_or(&[], Vec::as_slice)
    }
}

/// `reconcile(text, chunks, stored, meta, resolve)`. `chunks` are the stored chunk objects (`chunks.json`); `meta` is the manifest
/// entry (the document anchor of the `deprecated` guard and of a resolved date); `resolve(surface) -> entity id` (the registry,
/// `store.resolve_entity`) makes two surfaces of one entity one subject: without it the subject is its loose key only.
#[must_use]
#[allow(clippy::too_many_lines)] // `reconcile` of the reference, statement for statement
pub fn reconcile(
    text: &str,
    chunks: &[Value],
    stored: &[Value],
    meta: Option<&Value>,
    resolve: Option<Resolver<'_>>,
) -> Reconciled {
    let ctx = Ctx {
        text,
        meta: meta
            .filter(|m| tks_ontology::truthy(m))
            .cloned()
            .unwrap_or_else(|| json!({})),
        resolve,
    };
    let by_id: BTreeMap<&str, &Value> = chunks
        .iter()
        .filter_map(|c| str_at(c, "id").map(|i| (i, c)))
        .collect_btree();
    let mut facts_in: Vec<Item> = Vec::new();
    let mut recs_in: Vec<Item> = Vec::new();
    let mut ents: Map<String, Value> = Map::new();
    let mut mentions: Vec<String> = Vec::new();
    let mut input_status_dropped: u64 = 0;
    let mut rejected: Vec<Value> = Vec::new();

    for s in stored {
        let resp = s.get("response").unwrap_or(&Value::Null);
        let cid = str_at(s, "chunk").unwrap_or_default();
        let Some(chunk) = by_id.get(cid) else {
            // the reference raises `KeyError`; a stored answer of a chunk that does not exist cannot be placed
            rejected.push(json!({"source": format!("{}:{cid}", str_at(s, "stage").unwrap_or("")), "kind": "answer", "index": null,
                                 "error": format!("unknown chunk {}", tks_ontology::py_repr(cid))}));
            continue;
        };
        let src = format!("{}:{cid}", str_at(s, "stage").unwrap_or_default());
        if !resp.is_object() {
            rejected.push(json!({"source": src, "kind": "answer", "index": null,
                                 "error": format!("bad type: the stored answer must be an object, got {}", json_type(resp))}));
            continue;
        }
        let items_of = |key: &str, kind: &str, rejected: &mut Vec<Value>| -> Vec<Value> {
            match resp.get(key) {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(a)) => {
                    let mut ok = Vec::new();
                    for (i, it) in a.iter().enumerate() {
                        match problem(it, kind) {
                            Some(why) => {
                                rejected.push(json!({"source": src, "kind": kind, "index": i, "error": why}));
                            }
                            None => ok.push(it.clone()),
                        }
                    }
                    ok
                }
                Some(other) => {
                    rejected.push(json!({"source": src, "kind": kind, "index": null,
                                         "error": format!("bad type: {key} must be a list, got {}", json_type(other))}));
                    Vec::new()
                }
            }
        };
        for f in items_of("facts", "fact", &mut rejected) {
            if crate::derive::fact_status_supported(&f, meta).is_some() {
                input_status_dropped += 1; // `deprecated` only from completed wording (tks.derive rule C)
                continue;
            }
            facts_in.push(Item::new(&f, &src, chunk, text, Some(&ctx)));
        }
        for r in items_of("records", "record", &mut rejected) {
            recs_in.push(Item::new(&r, &src, chunk, text, None));
        }
        for e in items_of("entities", "entity", &mut rejected) {
            let key = normalize(str_at(&e, "surface").unwrap_or(""));
            if key.is_empty() {
                continue;
            }
            let replace = match ents.get(&key) {
                None => true,
                Some(old) => {
                    let unknown = matches!(old.get("type_guess"), None | Some(Value::Null))
                        || str_at(old, "type_guess") == Some("unknown");
                    unknown && truthy(e.get("type_guess"))
                }
            };
            if replace {
                ents.insert(key, e);
            }
        }
        if let Some(Value::Array(ml)) = resp.get("unresolved_mentions") {
            for m in ml {
                if let Some(ms) = m.as_str()
                    && !ms.trim_matches(tks_textnorm::is_py_space).is_empty()
                    && !mentions.iter().any(|x| x == ms)
                {
                    mentions.push(ms.to_string());
                }
            }
        }
    }
    let (n_facts_in, n_recs_in) = (facts_in.len() as u64, recs_in.len() as u64);
    let mut stats = Stats::default();
    // XF-7: a review (pass 3) record that re-states a pass-2 record of the same sentence is dropped: a reviewer changes a listed
    // item through `corrections`, never by adding it again
    let restated: Vec<bool> = recs_in
        .iter()
        .map(|r| {
            r.src.first().is_some_and(|s| s.starts_with("pass3:"))
                && recs_in
                    .iter()
                    .filter(|x| x.src.first().is_some_and(|s| s.starts_with("pass2:")))
                    .any(|x| same_sentence(r, x, RESTATED_TEXT))
        })
        .collect();
    if restated.iter().any(|b| *b) {
        let mut kept_in = Vec::new();
        for (r, drop) in recs_in.into_iter().zip(restated) {
            if drop {
                stats.bump("review_restated_dropped");
            } else {
                kept_in.push(r);
            }
        }
        recs_in = kept_in;
    }
    let fact_order: Vec<usize> = (0..facts_in.len()).collect();
    let rec_order: Vec<usize> = (0..recs_in.len()).collect();
    let fkept = fold_items(&mut facts_in, &fact_order, fact_relation, merge_fact, &mut stats);
    let rkept = fold_items(
        &mut recs_in,
        &rec_order,
        record_relation,
        merge_record,
        &mut stats,
    );
    let out_f = emit(&facts_in, &fkept, "F", &mut stats);
    let mut out_r = emit(&recs_in, &rkept, "R", &mut stats);
    latest_entry_status(text, meta, &mut out_r, &mut stats);
    let mut st = Map::new();
    st.insert("input_facts".into(), json!(n_facts_in));
    st.insert("input_records".into(), json!(n_recs_in));
    st.insert(
        "exact_duplicates_dropped".into(),
        json!(stats.exact_duplicates_dropped),
    );
    st.insert(
        "near_duplicates_merged".into(),
        json!(stats.near_duplicates_merged),
    );
    st.insert("conflict_items".into(), json!(stats.conflict_items));
    st.insert("status_guard_dropped".into(), json!(input_status_dropped));
    st.insert("related_subject_items".into(), json!(stats.related_subject_items));
    st.insert("merged_with_evidence".into(), json!(stats.merged_with_evidence));
    for (k, v) in &stats.extra {
        st.insert((*k).into(), json!(v));
    }
    st.insert("output_facts".into(), json!(out_f.len()));
    st.insert("output_records".into(), json!(out_r.len()));
    let mut out = Map::new();
    out.insert("facts".into(), Value::Array(out_f));
    out.insert("records".into(), Value::Array(out_r));
    out.insert(
        "entities".into(),
        Value::Array(ents.into_iter().map(|(_, v)| v).collect()),
    );
    out.insert("unresolved_mentions".into(), json!(mentions));
    if !rejected.is_empty() {
        st.insert("malformed_dropped".into(), json!(rejected.len()));
    }
    out.insert("stats".into(), Value::Object(st));
    if !rejected.is_empty() {
        out.insert("rejected".into(), Value::Array(rejected));
    }
    Reconciled {
        value: Value::Object(out),
    }
}

// ------------------------------------------------------------------------------------------------- XF-5: latest entry

/// XF-5: two records of a thread are one work item when their content stems share this much (of the smaller set).
pub const LATEST_ENTRY_TOPIC: f64 = 0.5;
pub const LATEST_ENTRY_FLAG: &str = "status_later_entry";
const LATEST_ENTRY_TIME_WORDS: [&str; 12] = [
    "next", "this", "week", "month", "today", "tomorrow", "eow", "eod", "end", "by", "before", "until",
];
const LATEST_ENTRY_KINDS: [&str; 2] = ["action", "blocker"];
/// A later entry only closes an item.
const LATEST_ENTRY_STATUSES: [&str; 1] = ["done"];
/// `dates.MONTHS` (keys) and `dates._WEEKDAYS` (keys).
const MONTH_KEYS: [&str; 24] = [
    "january",
    "jan",
    "february",
    "feb",
    "march",
    "mar",
    "april",
    "apr",
    "may",
    "june",
    "jun",
    "july",
    "jul",
    "august",
    "aug",
    "september",
    "sep",
    "october",
    "oct",
    "november",
    "nov",
    "december",
    "dec",
    "sept",
];
const WEEKDAY_KEYS: [&str; 17] = [
    "mon",
    "monday",
    "tue",
    "tues",
    "tuesday",
    "wed",
    "wednesday",
    "thu",
    "thur",
    "thurs",
    "thursday",
    "fri",
    "friday",
    "sat",
    "saturday",
    "sun",
    "sunday",
];

/// `history._topic`: content stems of a text (words of three letters or more, and numbers).
fn topic(text: &str) -> BTreeSet<String> {
    tks_search::tokens::stems(text)
        .into_iter()
        .filter(|t| t.chars().count() > 2 || t.chars().all(|c| c.is_ascii_digit() || c.is_numeric()))
        .collect()
}

struct LatestPats {
    done: tks_dates::pyre::Regex,
    hyphen: tks_dates::pyre::Regex,
    word: tks_dates::pyre::Regex,
}

fn latest_pats() -> &'static LatestPats {
    static P: std::sync::OnceLock<LatestPats> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        let c = |p: &str, i: bool| tks_dates::pyre::Regex::new_py(p, i).unwrap_or_else(|_| tks_dates::pyre::Regex::never());
        LatestPats {
            done: c(
                r"\b(?:done|complete|completed|finished|fixed|resolved|closed|shipped|deployed|merged|delivered|landed|released|taken care of)\b",
                true,
            ),
            hyphen: c(r"[A-Za-z][\w.]*(?:-[\w.]+)+", false),
            word: c(r"(?<![\w-])[A-Za-z]{4,}(?![\w-])", false),
        }
    })
}

/// `latest_entry_status(text, meta, records, stats)` (XF-5): in a document of dated entries, an action or blocker takes the status of
/// the LATEST entry that reports on the same work item and says it is finished; flag `status_later_entry`.
#[allow(clippy::too_many_lines)] // `latest_entry_status` of the reference statement for statement
fn latest_entry_status(text: &str, meta: Option<&Value>, records: &mut [Value], stats: &mut Stats) {
    let null = Value::Null;
    let blocks: Vec<tks_chunker::correspondence::Block> =
        tks_chunker::correspondence::correspondence_blocks(text, meta.unwrap_or(&null))
            .into_iter()
            .filter(|b| !b.quoted && b.block_date.as_ref().is_some_and(|d| !d.is_empty()))
            .collect();
    if blocks.len() < 2 {
        return;
    }
    let guard = tks_registry::alias_guard::guard_for(None, None); // the dictionary of the default configuration
    let mut date_words: BTreeSet<String> = MONTH_KEYS.iter().map(|s| (*s).to_string()).collect();
    date_words.extend(WEEKDAY_KEYS.iter().map(|w| tks_textnorm::casefold(w)));
    date_words.extend(LATEST_ENTRY_TIME_WORDS.iter().map(|s| (*s).to_string()));
    let extra: Vec<String> = date_words.iter().flat_map(|w| topic(w)).collect();
    date_words.extend(extra);
    let lp = latest_pats();
    let block_of = |r: &Value| -> Option<usize> {
        let q = norm_ws(r.get("quote").and_then(Value::as_str).unwrap_or(""));
        if q.is_empty() {
            return None;
        }
        let span = locate(text, &q, 0)?;
        blocks
            .iter()
            .position(|b| b.body_start <= span.0 && span.0 < b.end)
    };
    let mut info: Vec<(usize, usize, BTreeSet<String>, BTreeSet<String>)> = Vec::new();
    for (ri, r) in records.iter().enumerate() {
        let Some(bi) = block_of(r) else { continue };
        let words = [r.get("quote"), r.get("text")]
            .into_iter()
            .find_map(|v| v.and_then(Value::as_str).filter(|s| !s.is_empty()))
            .unwrap_or("");
        let said: BTreeSet<String> = topic(words)
            .into_iter()
            .filter(|t| !t.chars().all(|c| c.is_ascii_digit()) && !date_words.contains(t))
            .collect();
        let wc: Vec<char> = words.chars().collect();
        let mut toks: Vec<String> = lp
            .hyphen
            .find_all(&wc)
            .into_iter()
            .map(|m| wc[m.start()..m.end()].iter().collect::<String>())
            .filter(|w| w.split('-').all(|x| x.chars().count() >= 3))
            .collect();
        toks.extend(
            lp.word
                .find_all(&wc)
                .into_iter()
                .map(|m| wc[m.start()..m.end()].iter().collect::<String>())
                .filter(|w| !guard.dictionary_word(w) && !date_words.contains(&tks_textnorm::casefold(w))),
        );
        let names: BTreeSet<String> = toks.iter().flat_map(|w| topic(w)).collect();
        info.push((ri, bi, said, names));
    }
    let status_of = |r: &Value| {
        r.get("status")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("open")
            .to_string()
    };
    for (ri, bi, said, names) in &info {
        let r = &records[*ri];
        if !r
            .get("kind")
            .and_then(Value::as_str)
            .is_some_and(|k| LATEST_ENTRY_KINDS.contains(&k))
        {
            continue;
        }
        let mut later: Vec<(usize, usize)> = Vec::new();
        for (oi_rec, oi, osaid, onames) in &info {
            let o = &records[*oi_rec];
            if oi_rec == ri || oi <= bi || !LATEST_ENTRY_STATUSES.contains(&status_of(o).as_str()) {
                continue;
            }
            let oq = norm_ws(o.get("quote").and_then(Value::as_str).unwrap_or(""));
            if oq.is_empty()
                || oq.trim_end_matches(tks_textnorm::is_py_space).ends_with('?')
                || lp.done.search(&oq.chars().collect::<Vec<_>>()).is_none()
            {
                continue;
            }
            let shared: BTreeSet<&String> = said.intersection(osaid).collect();
            let rest = shared
                .iter()
                .filter(|t| !names.contains(**t) && !onames.contains(**t))
                .count();
            #[allow(clippy::cast_precision_loss)]
            let same = !said.is_empty()
                && !osaid.is_empty()
                && shared.len() as f64 / said.len().min(osaid.len()) as f64 >= LATEST_ENTRY_TOPIC
                && rest >= 2
                && (names.is_empty() || onames.is_empty() || !names.is_disjoint(onames));
            if same {
                later.push((*oi, *oi_rec));
            }
        }
        // `max(later, key=lambda x: x[0])`: the first of the latest block
        let Some(&(oi, orec)) = later
            .iter()
            .fold(None, |best: Option<&(usize, usize)>, x| match best {
                Some(b) if b.0 >= x.0 => Some(b),
                _ => Some(x),
            })
        else {
            continue;
        };
        let o = &records[orec];
        let st = status_of(o);
        if st != status_of(r) {
            let b = &blocks[oi];
            let entry = b
                .timestamp
                .clone()
                .filter(|t| !t.is_empty())
                .or_else(|| b.block_date.clone());
            let oq: String = norm_ws(o.get("quote").and_then(Value::as_str).unwrap_or(""))
                .chars()
                .take(160)
                .collect();
            let written = status_of(r);
            if let Some(m) = records[*ri].as_object_mut() {
                m.insert("status_written".into(), json!(written));
                m.insert("status".into(), json!(st));
                m.insert(LATEST_ENTRY_FLAG.into(), json!({"entry": entry, "quote": oq}));
            }
            stats.bump("status_from_latest_entry");
        }
    }
}
