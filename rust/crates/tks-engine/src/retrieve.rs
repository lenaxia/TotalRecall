//! `tks/retrieve.py`: retrieval over confirmed AND unconfirmed knowledge (`query` = `retrieve.search`, the unconfirmed rows of an `ask`),
//! the ordered `values` of a recency-first slot (docs/api.md, D97) and the slot groups of a `query` / `search` result.
//!
//! Rows are the unified fact rows of [`crate::read::fact_row`] (a `facts` row is `confirmed: true`, a `staged_facts` row `confirmed: false`),
//! linked to the query by [`Retriever::match_endpoint`]. Every result is an ordered JSON value (insertion order of the reference).

use crate::ask::{Scope, fold_one, to_fact};
use crate::ctable::Col;
use crate::read::{
    Link, Retriever, Target, attach_suggestions, bad, commitment_row, fact_row, json_list, opt, quotes_of,
    text,
};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap};
use tks_candidates::normalize;
use tks_core::SortDyn;
use tks_core::{Error, ErrorCode};
use tks_ontology::fold::RESOLVED;
use tks_ontology::{Cardinality, DERIVED, fidelity_rank, is_recency_first, predicate};
use tks_search::doccat;
use tks_store::{Result, Row, row_str};
use tks_textnorm::{casefold, is_py_space, loose_key};

type RowMap = Map<String, Value>;

/// `INCLUDES`: the optional row decorations.
pub const INCLUDES: [&str; 1] = ["doc"];

/// `DERIVE_STALE_AGE_TAGS` (`tks/passes_config.py`): the manifest `age` values that mark a document old.
const STALE_AGE_TAGS: [&str; 4] = ["old", "stale", "outdated", "archived"];

fn doc_key(doc: Option<&str>) -> String {
    doccat::doc_key(doc)
}

/// `_in_doc(_row_doc(r), docs)`: the row's document (its `doc_id` column, else its `source_doc` key) is in `docs`.
fn in_doc_r(r: &Row, docs: Option<&BTreeSet<String>>) -> bool {
    docs.is_none_or(|d| d.contains(&doccat::row_doc(row_str(r, "doc_id"), row_str(r, "source_doc"))))
}

/// `_later(r, as_of)`: stated by a document dated after `as_of` (not known on that day).
fn later(r: &Row, as_of: &str) -> bool {
    row_str(r, "observed_at")
        .unwrap_or("")
        .chars()
        .take(10)
        .collect::<String>()
        .as_str()
        > as_of
}

/// `_in_doc`: `docs` is `None` (every document) or the set of document keys.
fn in_doc(row_doc: Option<&str>, docs: Option<&BTreeSet<String>>) -> bool {
    docs.is_none_or(|d| d.contains(&doc_key(row_doc)))
}

/// `contains_phrase`: whole-word substring on normalised text.
#[must_use]
pub fn contains_phrase(haystack: &str, needle: &str) -> bool {
    let n = normalize(needle);
    !n.is_empty() && format!(" {} ", normalize(haystack)).contains(&format!(" {n} "))
}

/// `parse_include`: `include` -> the set of optional row decorations; an unknown value is `INVALID_REQUEST`.
pub fn parse_include(include: &Value) -> Result<BTreeSet<String>> {
    let items: Vec<String> = match include {
        Value::Null => return Ok(BTreeSet::new()),
        Value::String(s) if s.is_empty() => return Ok(BTreeSet::new()),
        Value::Array(a) if a.is_empty() => return Ok(BTreeSet::new()),
        Value::String(s) => s
            .split(',')
            .map(|x| x.trim_matches(is_py_space))
            .filter(|x| !x.is_empty())
            .map(str::to_string)
            .collect(),
        Value::Array(a) => a.iter().map(tks_core::pyval::py_str).collect(),
        other => vec![tks_core::pyval::py_str(other)],
    };
    let got: BTreeSet<String> = items
        .iter()
        .map(|x| casefold(x.trim_matches(is_py_space)))
        .collect();
    let unknown: Vec<&String> = got.iter().filter(|g| !INCLUDES.contains(&g.as_str())).collect();
    if !unknown.is_empty() {
        let shown: Vec<String> = unknown.iter().map(|g| tks_core::pyval::py_repr_str(g)).collect();
        return Err(bad(format!(
            "include: unknown value(s) [{}]; allowed {}",
            shown.join(", "),
            "['doc']"
        )));
    }
    Ok(got)
}

/// `decorate`: add the columns named by `include` (`doc`: `doc_title` / `doc_date` / `doc_kind`) to every row, in place.
pub fn decorate(rt: &Retriever<'_>, rows: &mut [RowMap], include: &Value) -> Result<()> {
    if parse_include(include)?.contains("doc") {
        for row in rows {
            let src = row.get("source_doc").and_then(Value::as_str).map(str::to_string);
            row.extend(rt.catalog.info(src.as_deref()));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------------
// links
// ---------------------------------------------------------------------------------------------------------------------

fn link_fields(row: &mut RowMap, l: &Link) {
    row.insert("match".into(), json!(l.kind));
    row.insert("match_score".into(), json!(l.score));
    row.insert("match_reasons".into(), json!(l.reasons));
    row.insert(
        "matched_entity".into(),
        l.entity.as_ref().map_or(Value::Null, |e| json!(e)),
    );
    row.insert(
        "matched_surface".into(),
        l.surface.as_ref().map_or(Value::Null, |e| json!(e)),
    );
    row.insert(
        "query_resolution".into(),
        l.qres
            .as_ref()
            .map_or(Value::Null, |(how, score)| json!({"how": how, "score": score})),
    );
}

fn quote_link(reason: &str) -> Link {
    Link {
        kind: "quote",
        score: 1.0,
        reasons: vec![reason.to_string()],
        entity: None,
        surface: None,
        qres: None,
    }
}

fn match_rank(kind: &str) -> usize {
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

// ---------------------------------------------------------------------------------------------------------------------
// facts
// ---------------------------------------------------------------------------------------------------------------------

/// The keyword arguments of [`facts_for`].
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // the keyword arguments of `facts_for`
pub struct FactsOpts<'a> {
    pub predicate: Option<&'a str>,
    pub include_unconfirmed: bool,
    pub include_weak: bool,
    /// The resolved document filter (`Retriever.doc_filter`): `None` = every document.
    pub docs: Option<&'a BTreeSet<String>>,
    pub subject_side: bool,
    pub object_side: bool,
    pub fuzzy: bool,
    pub quote_search: bool,
    pub as_of: Option<&'a str>,
}

impl Default for FactsOpts<'_> {
    fn default() -> Self {
        Self {
            predicate: None,
            include_unconfirmed: true,
            include_weak: false,
            docs: None,
            subject_side: true,
            object_side: true,
            fuzzy: true,
            quote_search: true,
            as_of: None,
        }
    }
}

fn sort_key(row: &RowMap) -> (String, String, String) {
    let s = |k: &str| row.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    (s("observed_at"), s("valid_from"), s("fact_id"))
}

/// `_order`: confirmed first, then unconfirmed; each group newest first.
fn order_rows(rows: Vec<RowMap>) -> Vec<RowMap> {
    let (mut conf, mut unconf): (Vec<RowMap>, Vec<RowMap>) = rows
        .into_iter()
        .partition(|r| r.get("confirmed") == Some(&json!(true)));
    conf.sort_by_cached_key_dyn(|r| std::cmp::Reverse(sort_key(r)));
    unconf.sort_by_cached_key_dyn(|r| std::cmp::Reverse(sort_key(r)));
    conf.extend(unconf);
    conf
}

/// Rows keyed by fact id in insertion order (a later row with the same id replaces the earlier one in place, like a dict).
#[derive(Default)]
struct ById {
    rows: Vec<RowMap>,
    pos: HashMap<String, usize>,
}

impl ById {
    fn put(&mut self, row: RowMap, fid: String) {
        if let Some(&i) = self.pos.get(&fid) {
            self.rows[i] = row;
        } else {
            self.pos.insert(fid, self.rows.len());
            self.rows.push(row);
        }
    }
}

fn placeholders(n: usize) -> String {
    vec!["?"; n].join(",")
}

/// `facts_for`: rows in the unified shape (confirmed first) and the targets the query resolved to.
#[allow(clippy::too_many_lines)]
pub fn facts_for(rt: &Retriever<'_>, query: &str, o: &FactsOpts<'_>) -> Result<(Vec<RowMap>, Vec<Target>)> {
    let targets = rt.resolve(query, o.fuzzy, o.include_weak);
    let quote_search = o.quote_search && targets.is_empty();
    // rows by fact id in insertion order (a later row with the same id replaces the earlier one in place)
    let mut out = ById::default();

    let mut cand: Vec<Row> = Vec::new();
    if !targets.is_empty() {
        let mut ids: Vec<&str> = targets.iter().map(|t| t.entity_id.as_str()).collect();
        ids.sort_unstable();
        let marks = placeholders(ids.len());
        let (mut conds, mut params): (Vec<String>, Vec<Value>) = (Vec::new(), Vec::new());
        if o.subject_side {
            conds.push(format!("subject IN ({marks})"));
            params.extend(ids.iter().map(|i| json!(i)));
        }
        if o.object_side {
            conds.push(format!("object_entity_id IN ({marks})"));
            params.extend(ids.iter().map(|i| json!(i)));
        }
        let mut sql = format!("SELECT * FROM facts WHERE ({})", conds.join(" OR "));
        if let Some(p) = o.predicate.filter(|p| !p.is_empty()) {
            sql.push_str(" AND predicate=?");
            params.push(json!(p));
        }
        sql.push_str(" ORDER BY fact_id");
        cand = rt
            .store
            .query(&sql, &params)?
            .into_iter()
            .filter(|r| in_doc_r(r, o.docs))
            .collect();
    }
    if quote_search {
        let (sql, params) = match o.predicate.filter(|p| !p.is_empty()) {
            Some(p) => (
                "SELECT * FROM facts WHERE predicate=? ORDER BY fact_id",
                vec![json!(p)],
            ),
            None => ("SELECT * FROM facts ORDER BY fact_id", Vec::new()),
        };
        cand = rt
            .store
            .query(sql, &params)?
            .into_iter()
            .filter(|r| in_doc_r(r, o.docs))
            .filter(|r| quotes_of(r).iter().any(|q| contains_phrase(q, query)))
            .collect();
    }
    for r in &cand {
        let ck = row_str(r, "claim_key").unwrap_or_default();
        let vf = text(r, "valid_from");
        if rt.dismissed.contains(ck)
            || o.as_of
                .is_some_and(|a| !a.is_empty() && (vf.as_deref().is_some_and(|v| v > a) || later(r, a)))
        {
            continue;
        }
        if rt.hidden(
            "fact",
            row_str(r, "source_doc"),
            row_str(r, "fact_id").unwrap_or_default(),
        ) {
            continue;
        }
        let mut row = fact_row(rt, r, true)?;
        let subject = row_str(r, "subject");
        let object_e = text(r, "object_entity_id");
        let hit = [
            (o.subject_side, subject.map(str::to_string)),
            (o.object_side, object_e),
        ]
        .into_iter()
        .find_map(|(on, e)| e.filter(|e| on && targets.iter().any(|t| &t.entity_id == e)));
        let link = match hit
            .as_ref()
            .and_then(|e| targets.iter().find(|t| &t.entity_id == e))
        {
            Some(t) => Link {
                kind: "entity",
                score: t.score,
                reasons: t.reasons.clone(),
                entity: Some(t.entity_id.clone()),
                surface: None,
                qres: Some((t.how.clone(), t.score)),
            },
            None => quote_link("query is a substring of the quote"),
        };
        link_fields(&mut row, &link);
        out.put(row, row_str(r, "fact_id").unwrap_or_default().to_string());
    }
    let confirmed_ids: BTreeSet<String> = out.pos.keys().cloned().collect();

    if o.include_unconfirmed && rt.store.has_table("staged_facts")? {
        let (sql, params) = match o.predicate.filter(|p| !p.is_empty()) {
            Some(p) => (
                "SELECT * FROM staged_facts WHERE status IN ('open','promoted') AND predicate=? ORDER BY fact_id",
                vec![json!(p)],
            ),
            None => (
                "SELECT * FROM staged_facts WHERE status IN ('open','promoted') ORDER BY fact_id",
                Vec::new(),
            ),
        };
        for r in rt.store.query(sql, &params)? {
            if !in_doc_r(&r, o.docs)
                || rt
                    .dismissed
                    .contains(row_str(&r, "claim_key").unwrap_or_default())
            {
                continue;
            }
            if rt.hidden(
                "staged",
                row_str(&r, "source_doc"),
                row_str(&r, "fact_id").unwrap_or_default(),
            ) {
                continue;
            }
            if row_str(&r, "status") == Some("promoted") {
                let pf = opt(&r, "promoted_fact_id");
                let represented = pf.as_ref().is_some_and(|p| confirmed_ids.contains(p))
                    || match &pf {
                        Some(p) => !rt
                            .store
                            .query("SELECT 1 FROM facts WHERE fact_id=?", &[json!(p)])?
                            .is_empty(),
                        None => false,
                    };
                if represented {
                    continue;
                }
            }
            if let Some(a) = o.as_of.filter(|a| !a.is_empty())
                && (text(&r, "valid_from").is_some_and(|v| v.as_str() > a) || later(&r, a))
            {
                continue;
            }
            let mut link: Option<Link> = None;
            let sides: Vec<&str> = [("subject", o.subject_side), ("object", o.object_side)]
                .iter()
                .filter(|(_, on)| *on)
                .map(|(s, _)| *s)
                .collect();
            for side in sides {
                let (eid, surf, tg) = if side == "subject" {
                    let eid = text(&r, "subject_entity_id");
                    let surf = text(&r, "subject_surface")
                        .or_else(|| if eid.is_some() { None } else { opt(&r, "subject") });
                    (eid, surf, opt(&r, "subject_type_guess"))
                } else {
                    (
                        text(&r, "object_entity_id"),
                        opt(&r, "object_surface"),
                        opt(&r, "object_type_guess"),
                    )
                };
                let m = rt.match_endpoint(
                    eid.as_deref(),
                    surf.as_deref(),
                    tg.as_deref(),
                    &targets,
                    query,
                    o.include_weak,
                );
                if let Some(m) = m
                    && link
                        .as_ref()
                        .is_none_or(|l| match_rank(m.kind) < match_rank(l.kind))
                {
                    link = Some(m);
                }
            }
            if link.is_none() && quote_search && quotes_of(&r).iter().any(|q| contains_phrase(q, query)) {
                link = Some(quote_link("query is a substring of the quote"));
            }
            let Some(link) = link else { continue };
            let mut row = fact_row(rt, &r, false)?;
            link_fields(&mut row, &link);
            out.put(row, row_str(&r, "fact_id").unwrap_or_default().to_string());
        }
    }
    rt.check()?;
    Ok((order_rows(out.rows), targets))
}

/// `unconfirmed_for_slot`: the staged rows of an `ask` (the query is resolved exactly; staged surfaces still match by alias / variant).
pub fn unconfirmed_for_slot(
    rt: &Retriever<'_>,
    subject: &str,
    predicate: &str,
    via_object: bool,
    as_of: Option<&str>,
    include_weak: bool,
    docs: Option<&BTreeSet<String>>,
) -> Result<Vec<RowMap>> {
    let opts = FactsOpts {
        predicate: Some(predicate),
        include_unconfirmed: true,
        include_weak,
        docs,
        subject_side: !via_object,
        object_side: via_object,
        fuzzy: false,
        quote_search: false,
        as_of,
    };
    let (rows, _) = facts_for(rt, subject, &opts)?;
    Ok(rows
        .into_iter()
        .filter(|r| r.get("confirmed") != Some(&json!(true)))
        .collect())
}

// ---------------------------------------------------------------------------------------------------------------------
// commitments
// ---------------------------------------------------------------------------------------------------------------------

/// `commitments_for`: the commitment rows linked to the query.
pub fn commitments_for(
    rt: &Retriever<'_>,
    query: &str,
    include_unconfirmed: bool,
    include_weak: bool,
    docs: Option<&BTreeSet<String>>,
    targets: &[Target],
) -> Result<Vec<RowMap>> {
    if !rt.store.has_table("commitments")? {
        return Ok(Vec::new());
    }
    let mut out: Vec<RowMap> = Vec::new();
    let ct = rt.commitments()?;
    for i in 0..ct.len() {
        if docs.is_some_and(|d| !d.contains(&doccat::row_doc(ct.s(i, Col::DocId), ct.s(i, Col::SourceDoc))))
            || rt.hidden_commitment(&ct, i)
        {
            continue;
        }
        let mut link: Option<Link> = None;
        for (e, surf) in [
            (Col::OwnerEntityId, Col::OwnerSurface),
            (Col::SubjectEntityId, Col::SubjectSurface),
        ] {
            let m = rt.match_endpoint(ct.t(i, e), ct.t(i, surf), None, targets, query, include_weak);
            if let Some(m) = m
                && link
                    .as_ref()
                    .is_none_or(|l| match_rank(m.kind) < match_rank(l.kind))
            {
                link = Some(m);
            }
        }
        if link.is_none()
            && targets.is_empty()
            && [Col::Text, Col::Quote]
                .iter()
                .filter_map(|k| ct.t(i, *k))
                .any(|x| contains_phrase(x, query))
        {
            link = Some(quote_link("query is a substring of the text/quote"));
        }
        let Some(link) = link else { continue };
        let mut row = commitment_row(rt, ct.row(i));
        if row.get("confirmed") != Some(&json!(true)) && !include_unconfirmed {
            continue;
        }
        // the private `_unresolved_surfaces` key stays last until the suggestions are attached
        let surfaces = row.shift_remove("_unresolved_surfaces");
        link_fields(&mut row, &link);
        if let Some(s) = surfaces {
            row.insert("_unresolved_surfaces".into(), s);
        }
        out.push(row);
    }
    out.sort_by_cached_key_dyn(|x| {
        let c = x.get("confirmed") == Some(&json!(true));
        let obs = x
            .get("observed_at")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let rec = x
            .get("rec_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        std::cmp::Reverse((c, obs, rec))
    });
    rt.check()?;
    Ok(out)
}

// ---------------------------------------------------------------------------------------------------------------------
// query (retrieve.search)
// ---------------------------------------------------------------------------------------------------------------------

/// The keyword arguments of [`search`] (`TKS.query`).
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // the keyword arguments of `retrieve.search`
pub struct QueryArgs {
    pub predicate: Option<String>,
    pub include_unconfirmed: bool,
    pub include_weak: bool,
    pub doc: Value,
    /// `limit` (P7-51): an integer >= 1 (above 200 it is lowered to 200); `null` = no limit; anything else is `INVALID_REQUEST`.
    pub limit: Value,
    pub with_commitments: bool,
    /// `sides=("subject",)` restricts fact matching to the subject endpoint.
    pub subject_only: bool,
    pub include: Value,
    /// `compact=True`: the compact view (no quotes; see [`crate::quotes::compact_tree`]).
    pub compact: bool,
    /// `include_history=True`: rows a newer document revision withdrew stay visible.
    pub include_history: bool,
}

impl Default for QueryArgs {
    fn default() -> Self {
        Self {
            predicate: None,
            include_unconfirmed: true,
            include_weak: false,
            doc: Value::Null,
            limit: Value::Null,
            with_commitments: true,
            subject_only: false,
            include: Value::Null,
            compact: false,
            include_history: false,
        }
    }
}

/// `retrieve.search`: everything known about `text` (an entity name / alias / first name, an unresolved surface, or free text).
#[allow(clippy::too_many_lines)] // one function in the reference
pub fn search(rt: &Retriever<'_>, query: &str, a: &QueryArgs) -> Result<Value> {
    parse_include(&a.include)?;
    if a.include_history {
        rt.include_history.set(true);
    }
    let limit: Option<i64> = match &a.limit {
        Value::Null => None,
        v => Some(check_query_limit(v)?), // and on a bad limit, before any work
    };
    let docs: Option<BTreeSet<String>> = rt.catalog.resolve_spec(&a.doc)?;
    let predicate = a.predicate.as_deref().filter(|p| !p.is_empty());
    let (mut facts, targets) = facts_for(
        rt,
        query,
        &FactsOpts {
            predicate,
            include_unconfirmed: a.include_unconfirmed,
            include_weak: a.include_weak,
            docs: docs.as_ref(),
            subject_side: true,
            object_side: !a.subject_only,
            ..FactsOpts::default()
        },
    )?;
    let mut commits = if a.with_commitments && a.predicate.is_none() {
        commitments_for(
            rt,
            query,
            a.include_unconfirmed,
            a.include_weak,
            docs.as_ref(),
            &targets,
        )?
    } else {
        Vec::new()
    };
    let (total_f, total_c) = (facts.len(), commits.len());
    if let Some(l) = limit {
        let keep = usize::try_from(l).unwrap_or(usize::MAX);
        facts.truncate(keep);
        commits.truncate(keep);
    }
    attach_suggestions(rt, &mut commits);
    decorate(rt, &mut facts, &a.include)?;
    decorate(rt, &mut commits, &a.include)?;
    let groups = slot_groups(rt, &facts, a.include_unconfirmed, None, docs.as_ref(), 20)?;
    let mut sorted: Vec<&Target> = targets.iter().collect();
    sorted.sort_by_dyn(|x, y| x.entity_id.cmp(&y.entity_id));
    let entities: Vec<Value> = sorted
        .iter()
        .map(|t| {
            let mut e = Map::new();
            e.insert("entity_id".into(), json!(t.entity_id));
            e.insert("name".into(), rt.name_of(Some(&t.entity_id)));
            e.insert(
                "type".into(),
                rt.idx
                    .position(&t.entity_id)
                    .map_or(Value::Null, |i| json!(rt.idx.entities[i].type_id)),
            );
            e.insert("how".into(), json!(t.how));
            e.insert("score".into(), json!(t.score));
            if let Some(d) = rt.definitions.get(&t.entity_id) {
                e.insert("definition".into(), json!(d));
            }
            if let Some(p) = rt.prov.entities.get(&t.entity_id) {
                e.insert("provenance".into(), json!(p));
            }
            Value::Object(e)
        })
        .collect();
    let is_conf = |r: &RowMap| r.get("confirmed") == Some(&json!(true));
    let (fc, cc) = (
        facts.iter().filter(|r| is_conf(r)).count(),
        commits.iter().filter(|r| is_conf(r)).count(),
    );
    let mut res = Map::new();
    res.insert("query".into(), json!(query));
    res.insert(
        "predicate".into(),
        a.predicate.as_ref().map_or(Value::Null, |p| json!(p)),
    );
    res.insert("include_unconfirmed".into(), json!(a.include_unconfirmed));
    res.insert("include_weak".into(), json!(a.include_weak));
    res.insert("entities".into(), Value::Array(entities));
    let (n_f, n_c) = (facts.len(), commits.len());
    res.insert(
        "facts".into(),
        Value::Array(facts.into_iter().map(Value::Object).collect()),
    );
    res.insert(
        "commitments".into(),
        Value::Array(commits.into_iter().map(Value::Object).collect()),
    );
    if !groups.is_empty() {
        res.insert("slot_values".into(), Value::Array(groups));
    }
    res.insert(
        "counts".into(),
        json!({"facts_confirmed": fc, "facts_unconfirmed": n_f - fc, "commitments": n_c, "commitments_unconfirmed": n_c - cc}),
    );
    res.insert(
        "truncated".into(),
        json!(limit.is_some_and(|l| {
            let n = |x: usize| i64::try_from(x).unwrap_or(i64::MAX);
            n(total_f) > l || n(total_c) > l
        })),
    );
    let mut out = Value::Object(res);
    if a.compact {
        crate::quotes::compact_tree(&mut out);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------------------------------
// every known value of a slot (ontology 4: status, target_date), newest first   (D97)
// ---------------------------------------------------------------------------------------------------------------------

/// `_stale_doc`: is the source document tagged old in the manifest (`age` in `DERIVE_STALE_AGE_TAGS`)?
fn stale_doc(rt: &Retriever<'_>, doc: Option<&str>) -> bool {
    let key = doc_key(Some(doc.unwrap_or("")));
    rt.catalog
        .item(&key, false)
        .get("age")
        .and_then(Value::as_str)
        .is_some_and(|a| STALE_AGE_TAGS.contains(&casefold(a).as_str()))
}

fn flag_list(row: &RowMap) -> Vec<String> {
    row.get("flags")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|f| tks_core::pyval::truthy(f))
                .map(tks_core::pyval::py_str)
                .collect()
        })
        .unwrap_or_default()
}

/// `value_entry`: one entry of a `values` list from a unified fact row.
#[must_use]
pub fn value_entry(rt: &Retriever<'_>, row: &RowMap, role: &str) -> RowMap {
    let src = row.get("source_doc").and_then(Value::as_str);
    let info = rt.catalog.info(src);
    let mut flags = flag_list(row);
    if row.get("source_fidelity").and_then(Value::as_str) == Some(DERIVED)
        && !flags.iter().any(|f| f == "derived")
    {
        flags.push("derived".into());
    }
    let confirmed = row.get("confirmed").is_some_and(tks_core::pyval::truthy);
    if !confirmed {
        flags.push("unconfirmed".into());
    }
    if stale_doc(rt, src) && !flags.iter().any(|f| f == "stale_context") {
        flags.push("stale_context".into());
    }
    let shown = match row.get("object_display") {
        Some(d) if tks_core::pyval::truthy(d) => d.clone(),
        _ => row.get("object").cloned().unwrap_or(Value::Null),
    };
    let g = |k: &str| row.get(k).cloned().unwrap_or(Value::Null);
    let mut out = Map::new();
    out.insert("value".into(), shown);
    out.insert("object".into(), g("object"));
    out.insert("valid_from".into(), g("valid_from"));
    out.insert("role".into(), json!(role));
    out.insert("confirmed".into(), json!(confirmed));
    out.insert("fact_id".into(), g("fact_id"));
    out.insert("source_doc".into(), g("source_doc"));
    out.insert(
        "doc_title".into(),
        info.get("doc_title").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "doc_date".into(),
        info.get("doc_date").cloned().unwrap_or(Value::Null),
    );
    out.insert("fidelity".into(), g("source_fidelity"));
    out.insert("mode".into(), g("assertion_mode"));
    out.insert("flags".into(), json!(flags));
    out.insert("quote".into(), g("quote"));
    out.insert(
        "quote_truncated".into(),
        json!(crate::quotes::quote_truncated(
            row.get("quote").and_then(Value::as_str)
        )),
    );
    // RX-10, additive: a value re-dated by its stated-on date says when and how sure, and the document date it was reported on
    if let Some(so) = row
        .get("date_basis")
        .and_then(|b| b.get("stated_on"))
        .filter(|x| x.is_object())
    {
        out.insert(
            "stated_on".into(),
            json!({"date": so["iso"], "raw": so["raw"], "basis": so["basis"], "confidence": so["confidence"],
                   "start": so["start"], "end": so["end"], "reported_on": so["reported_on"]}),
        );
    }
    // additive: only rows of a revised document have them
    for k in ["revision", "older_revision", "withdrawn_in_revision"] {
        if let Some(v) = row.get(k) {
            out.insert(k.into(), v.clone());
        }
    }
    out
}

/// `search.check_limit` as `retrieve.search` calls it (P7-51): an integer >= 1, above 200 lowered to 200, else `INVALID_REQUEST` with the
/// field and a fix in the details.
fn check_query_limit(v: &Value) -> Result<i64> {
    match v {
        Value::Number(n) if !n.is_f64() => match n.as_i64() {
            Some(x) if x >= 1 => return Ok(x.min(200)),
            None => return Ok(200), // a u64 above i64::MAX
            _ => {}
        },
        _ => {}
    }
    let mut e = Error::new(ErrorCode::InvalidRequest, "limit must be an integer >= 1");
    e.details = Some(json!({"field": "limit",
        "fix": "send an integer from 1 to 200 (larger values are lowered to 200), or leave limit out for the default"}));
    Err(e)
}

/// `hide_history`: drop `values` entries withdrawn by a newer revision unless `include_history` (a winner or a side of a contested slot
/// always stays).
#[must_use]
pub fn hide_history(rt: &Retriever<'_>, entries: Vec<RowMap>) -> Vec<RowMap> {
    if !rt.rev.active || rt.include_history.get() {
        return entries;
    }
    entries
        .into_iter()
        .filter(|e| {
            let withdrawn = e
                .get("withdrawn_in_revision")
                .is_some_and(tks_core::pyval::truthy);
            let keep_role = matches!(
                e.get("role").and_then(Value::as_str),
                Some("current" | "contested")
            );
            !withdrawn || keep_role
        })
        .collect()
}

fn role_rank(role: &str) -> i64 {
    match role {
        "current" => 5,
        "contested" => 4,
        "superseded" => 3,
        "evidence" => 2,
        "unconfirmed" => 1,
        _ => 0,
    }
}

/// The sort key of an entry (`value_order_key`): `(valid_from, doc_date, fidelity rank, role rank, confirmed, fact_id)`.
pub type OrderKey = (String, String, i64, i64, bool, String);

/// `value_order_key`.
#[must_use]
pub fn value_order_key(e: &RowMap) -> OrderKey {
    let s = |k: &str| match e.get(k) {
        Some(v) if tks_core::pyval::truthy(v) => tks_core::pyval::py_str(v),
        _ => String::new(),
    };
    let fid = e
        .get("fidelity")
        .and_then(Value::as_str)
        .and_then(fidelity_rank)
        .map_or(0, i64::from);
    (
        s("valid_from"),
        s("doc_date"),
        fid,
        role_rank(e.get("role").and_then(Value::as_str).unwrap_or_default()),
        e.get("confirmed").is_some_and(tks_core::pyval::truthy),
        s("fact_id"),
    )
}

/// `order_values`: newest first, a total order.
#[must_use]
pub fn order_values(entries: Vec<RowMap>) -> Vec<RowMap> {
    let mut keyed: Vec<(OrderKey, RowMap)> = entries.into_iter().map(|e| (value_order_key(&e), e)).collect();
    keyed.sort_by_dyn(|a, b| b.0.cmp(&a.0));
    keyed.into_iter().map(|(_, e)| e).collect()
}

/// `slot_view`: the fold of the slot `subject|predicate` over the confirmed facts of `sc` plus the ordered list of every value, with
/// `unconfirmed` (unified staged rows) merged in. -> `{status, values, answer?, warning?}`.
pub fn slot_view(
    rt: &Retriever<'_>,
    sc: Scope<'_>,
    subject: &str,
    predicate: &str,
    as_of: Option<&str>,
    unconfirmed: &[RowMap],
) -> Result<RowMap> {
    let rows: Vec<Row> = sc
        .load_slot_facts(subject, predicate)?
        .into_iter()
        .filter(|r| r.get("dismissed").and_then(Value::as_bool) != Some(true))
        .collect();
    view_of_rows(rt, &rows, as_of, unconfirmed)
}

/// qslot QS-1: every QUALIFIED slot of `subject|predicate` (a slot key with qualifiers, e.g. `milestone=...`), each folded as
/// [`slot_view`] folds the unqualified one: `(slot key, qualifiers, {status, values, answer?})`, the slot with the newest value first.
/// Slots with no value (as of `as_of`) are left out.
pub fn qualified_slot_views(
    rt: &Retriever<'_>,
    sc: Scope<'_>,
    subject: &str,
    predicate: &str,
    as_of: Option<&str>,
) -> Result<Vec<(String, Vec<String>, RowMap)>> {
    let mut groups: Vec<(String, Vec<String>, Vec<Row>)> = Vec::new();
    for r in sc.load_subject_facts(subject, predicate)? {
        if r.get("dismissed").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let f = to_fact(&r);
        if f.qualifiers.is_empty() {
            continue;
        }
        match groups.iter_mut().find(|g| g.0 == f.slot_key) {
            Some(g) => g.2.push(r),
            None => groups.push((f.slot_key, f.qualifiers, vec![r])),
        }
    }
    let mut out: Vec<(OrderKey, String, Vec<String>, RowMap)> = Vec::new();
    for (sk, q, rows) in groups {
        let v = view_of_rows(rt, &rows, as_of, &[])?;
        let newest = v
            .get("values")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(Value::as_object)
            .map(value_order_key);
        if let Some(k) = newest {
            out.push((k, sk, q, v));
        }
    }
    out.sort_by_dyn(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    Ok(out.into_iter().map(|(_, sk, q, v)| (sk, q, v)).collect())
}

/// The fold of one slot's confirmed rows plus its ordered values ([`slot_view`]).
fn view_of_rows(
    rt: &Retriever<'_>,
    rows: &[Row],
    as_of: Option<&str>,
    unconfirmed: &[RowMap],
) -> Result<RowMap> {
    let facts: Vec<_> = rows.iter().map(to_fact).collect();
    let edges = crate::ask::edges_of(rt.store)?;
    let res = fold_one(&facts, as_of, &edges)?;
    // role by fact id, in the reference's insertion order (evidence, sides, shadowed, winner; a later role replaces an earlier one)
    let mut roles: Vec<(String, &str)> = Vec::new();
    let mut set_role = |id: &str, role: &'static str| {
        if let Some(slot) = roles.iter_mut().find(|(i, _)| i == id) {
            slot.1 = role;
        } else {
            roles.push((id.to_string(), role));
        }
    };
    for f in &res.evidence {
        set_role(&f.fact_id, "evidence");
    }
    for f in &res.sides {
        set_role(&f.fact_id, "contested");
    }
    for f in &res.shadowed {
        set_role(&f.fact_id, "superseded");
    }
    if let Some(w) = &res.winner {
        set_role(&w.fact_id, "current");
    }
    let mut entries: Vec<RowMap> = Vec::new();
    for (fid, role) in &roles {
        if let Some(r) = rows.iter().find(|r| row_str(r, "fact_id") == Some(fid)) {
            entries.push(value_entry(rt, &fact_row(rt, r, true)?, role));
        }
    }
    entries.extend(unconfirmed.iter().map(|u| value_entry(rt, u, "unconfirmed")));
    let mut out = Map::new();
    out.insert(
        "status".into(),
        json!(if roles.is_empty() {
            "NO_EVIDENCE"
        } else {
            res.status
        }),
    );
    out.insert(
        "values".into(),
        Value::Array(
            order_values(hide_history(rt, entries))
                .into_iter()
                .map(Value::Object)
                .collect(),
        ),
    );
    if res.status == RESOLVED
        && let Some(w) = &res.winner
    {
        out.insert("answer".into(), json!(w.object));
        if w.source_fidelity == DERIVED {
            out.insert(
                    "warning".into(),
                    json!({"only_derived": true,
                           "only_derived_reason": "every eligible fact of this slot is DERIVED from a commitment record; no extracted statement supports it"}),
                );
        }
    }
    Ok(out)
}

/// `_staged_slot_rows`: the open / promoted staged facts of one slot (subject entity, an alias surface of it, or the same loose key).
/// The open and promoted staged rows of one predicate (`fact_id` order), read once per database state.
fn staged_open_rows(rt: &Retriever<'_>, predicate: &str) -> Result<std::rc::Rc<Vec<Row>>> {
    let key = format!("_staged_open:{predicate}");
    let got = rt.memo(&key, || {
        rt.store
            .query(
                "SELECT * FROM staged_facts WHERE status IN ('open','promoted') AND predicate=? ORDER BY fact_id",
                &[json!(predicate)],
            )
            .map(std::rc::Rc::new)
    });
    (*got).clone()
}

pub fn staged_slot_rows(
    rt: &Retriever<'_>,
    entity_id: Option<&str>,
    surface: Option<&str>,
    predicate: &str,
    as_of: Option<&str>,
    docs: Option<&BTreeSet<String>>,
) -> Result<Vec<RowMap>> {
    if !rt.store.has_table("staged_facts")? {
        return Ok(Vec::new());
    }
    let key = loose_key(surface.unwrap_or(""), false);
    let mut out = Vec::new();
    let rows = staged_open_rows(rt, predicate)?;
    for r in rows.iter() {
        if rt.dismissed.contains(row_str(r, "claim_key").unwrap_or_default())
            || !in_doc_r(r, docs)
            || rt.hidden(
                "staged",
                row_str(r, "source_doc"),
                row_str(r, "fact_id").unwrap_or_default(),
            )
        {
            continue;
        }
        if let Some(a) = as_of.filter(|a| !a.is_empty())
            && (text(r, "valid_from").is_some_and(|v| v.as_str() > a) || later(r, a))
        {
            continue;
        }
        let eid = text(r, "subject_entity_id");
        let surf =
            text(r, "subject_surface").or_else(|| if eid.is_some() { None } else { opt(r, "subject") });
        let ok = match entity_id {
            Some(e) => {
                eid.as_deref() == Some(e)
                    || (eid.is_none()
                        && surf
                            .as_deref()
                            .is_some_and(|s| rt.exact(s).iter().any(|(x, _)| x == e)))
            }
            None => {
                eid.is_none() && !key.is_empty() && loose_key(surf.as_deref().unwrap_or(""), false) == key
            }
        };
        if !ok {
            continue;
        }
        if row_str(r, "status") == Some("promoted") {
            let pf = opt(r, "promoted_fact_id");
            let exists = match &pf {
                Some(p) => !rt
                    .store
                    .query("SELECT 1 FROM facts WHERE fact_id=?", &[json!(p)])?
                    .is_empty(),
                None => false,
            };
            if exists {
                continue;
            }
        }
        out.push(fact_row(rt, r, false)?);
    }
    Ok(out)
}

type SlotKey = (String, String);
type SlotSubject = (Option<String>, Option<String>);

/// `slot_groups`: one group per slot (subject, predicate) of the recency-first predicates among `rows`, in order of first appearance,
/// at most `limit`: `{slot, subject, subject_name, predicate, status, values, answer?, warning?}`.
pub fn slot_groups(
    rt: &Retriever<'_>,
    rows: &[RowMap],
    include_unconfirmed: bool,
    as_of: Option<&str>,
    docs: Option<&BTreeSet<String>>,
    limit: usize,
) -> Result<Vec<Value>> {
    let mut seen: Vec<(SlotKey, SlotSubject)> = Vec::new();
    for r in rows {
        let Some(pred) = r
            .get("predicate")
            .and_then(Value::as_str)
            .filter(|p| is_recency_first(p))
        else {
            continue;
        };
        let truthy_str = |k: &str| {
            r.get(k)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let mut eid = if r.contains_key("subject_entity_id") {
            truthy_str("subject_entity_id")
        } else {
            truthy_str("subject_entity")
        };
        if eid.is_none() && r.get("confirmed").is_some_and(tks_core::pyval::truthy) {
            eid = truthy_str("subject");
        }
        let surf = truthy_str("subject_surface").or_else(|| {
            if eid.is_some() {
                None
            } else {
                truthy_str("subject")
            }
        });
        let key = (
            eid.clone()
                .unwrap_or_else(|| format!("~{}", loose_key(surf.as_deref().unwrap_or(""), false))),
            pred.to_string(),
        );
        if !seen.iter().any(|(k, _)| *k == key) && seen.len() < limit {
            seen.push((key, (eid, surf)));
        }
    }
    let mut out = Vec::new();
    for ((key, pred), (eid, surf)) in seen {
        let unconf = if include_unconfirmed {
            staged_slot_rows(rt, eid.as_deref(), surf.as_deref(), &pred, as_of, docs)?
        } else {
            Vec::new()
        };
        let mut view = if let Some(e) = &eid {
            slot_view(
                rt,
                Scope {
                    store: rt.store,
                    docs: None,
                    ids: None,
                },
                e,
                &pred,
                as_of,
                &unconf,
            )?
        } else {
            let entries: Vec<RowMap> = unconf.iter().map(|u| value_entry(rt, u, "unconfirmed")).collect();
            let mut m = Map::new();
            m.insert("status".into(), json!("NO_EVIDENCE"));
            m.insert(
                "values".into(),
                Value::Array(order_values(entries).into_iter().map(Value::Object).collect()),
            );
            m
        };
        if let Some(d) = docs
            && let Some(Value::Array(vals)) = view.get_mut("values")
        {
            vals.retain(|v| {
                in_doc(
                    Some(v.get("source_doc").and_then(Value::as_str).unwrap_or("")),
                    Some(d),
                )
            });
        }
        let mut g = Map::new();
        g.insert("slot".into(), json!(format!("{key}|{pred}")));
        g.insert(
            "subject".into(),
            eid.as_ref().or(surf.as_ref()).map_or(Value::Null, |s| json!(s)),
        );
        g.insert("subject_name".into(), rt.name_of(eid.as_deref()));
        g.insert("predicate".into(), json!(pred));
        g.extend(view);
        out.push(Value::Object(g));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------------------------------
// ask: the subject as a surface, every value of any slot, related search hits   (retr3, D102-D104)
// ---------------------------------------------------------------------------------------------------------------------

/// The result of [`resolve_subject`]: `{surface, status, entity_id, name, how, candidates}`.
#[derive(Debug, Clone)]
pub struct Subject {
    pub surface: String,
    /// `resolved` | `ambiguous` | `unresolved`
    pub status: &'static str,
    pub entity_id: Option<String>,
    pub name: Option<String>,
    pub how: Option<String>,
    pub candidates: Vec<RowMap>,
}

/// `_entity_docs`: distinct documents that hold a fact, a staged fact or a commitment record touching the entity (`row_doc` of the rows).
pub fn entity_docs(rt: &Retriever<'_>, eid: &str) -> Result<usize> {
    let mut docs: BTreeSet<String> = BTreeSet::new();
    let mut take = |sql: &str| -> Result<()> {
        for r in rt.store.query(sql, &[json!(eid), json!(eid)])? {
            docs.insert(doccat::row_doc(row_str(&r, "doc_id"), row_str(&r, "source_doc")));
        }
        Ok(())
    };
    take("SELECT * FROM facts WHERE subject=? OR object_entity_id=? ORDER BY fact_id")?;
    if rt.store.has_table("staged_facts")? {
        take("SELECT * FROM staged_facts WHERE subject_entity_id=? OR object_entity_id=? ORDER BY fact_id")?;
    }
    // the commitment rows from the read model (`owner_entity_id = ? OR subject_entity_id = ?`)
    let ct = rt.commitments()?;
    for i in 0..ct.len() {
        if ct.s(i, Col::OwnerEntityId) == Some(eid) || ct.s(i, Col::SubjectEntityId) == Some(eid) {
            docs.insert(doccat::row_doc(None, ct.s(i, Col::SourceDoc)));
        }
    }
    Ok(docs.len())
}

fn candidate(rt: &Retriever<'_>, eid: &str, how: &str, score: f64) -> Result<RowMap> {
    let mut c = Map::new();
    c.insert("entity_id".into(), json!(eid));
    c.insert("name".into(), rt.name_of(Some(eid)));
    c.insert(
        "type".into(),
        rt.idx
            .position(eid)
            .map_or(Value::Null, |i| json!(rt.idx.entities[i].type_id)),
    );
    c.insert("how".into(), json!(how));
    c.insert(
        "score".into(),
        json!(tks_core::numeric::q3f(score).unwrap_or(score)),
    );
    c.insert("docs".into(), json!(entity_docs(rt, eid)?));
    Ok(c)
}

/// `resolve_subject`: the SUBJECT of an `ask` through the registry: an entity id, a name / alias after normalisation, a `same_surface`
/// form, or the first name of a Person; several entities at one step make it `ambiguous`.
#[allow(clippy::too_many_lines)] // one function in the reference
pub fn resolve_subject(rt: &Retriever<'_>, text: &str) -> Result<Subject> {
    let mut base = Subject {
        surface: text.to_string(),
        status: "unresolved",
        entity_id: None,
        name: None,
        how: None,
        candidates: Vec::new(),
    };
    let t = text.trim_matches(is_py_space);
    if t.is_empty() {
        return Ok(base);
    }
    let one_or_many = |base: &Subject, found: Vec<(String, String, f64)>| -> Result<Option<Subject>> {
        if found.is_empty() {
            return Ok(None);
        }
        if let [(e, how, _)] = found.as_slice() {
            // one entity: resolved, its candidate entry (and its document count) is never shown
            return Ok(Some(Subject {
                status: "resolved",
                entity_id: Some(e.clone()),
                name: rt.names.get(e).cloned(),
                how: Some(how.clone()),
                candidates: Vec::new(),
                ..base.clone()
            }));
        }
        let mut cands: Vec<RowMap> = Vec::new();
        for (e, how, sc) in &found {
            cands.push(candidate(rt, e, how, *sc)?);
        }
        let key = |c: &RowMap| {
            (
                std::cmp::Reverse(c["docs"].as_i64().unwrap_or(0)),
                c["entity_id"].as_str().unwrap_or_default().to_string(),
            )
        };
        cands.sort_by_key_dyn(key);
        if cands.len() == 1 {
            let c = &cands[0];
            return Ok(Some(Subject {
                status: "resolved",
                entity_id: c["entity_id"].as_str().map(str::to_string),
                name: c["name"].as_str().map(str::to_string),
                how: c["how"].as_str().map(str::to_string),
                candidates: Vec::new(),
                ..base.clone()
            }));
        }
        Ok(Some(Subject {
            status: "ambiguous",
            candidates: cands,
            ..base.clone()
        }))
    };
    if rt.idx.position(t).is_some() {
        base.status = "resolved";
        base.entity_id = Some(t.to_string());
        base.name = rt.names.get(t).cloned();
        base.how = Some("id".into());
        return Ok(base);
    }
    let exact: Vec<(String, String, f64)> = rt
        .exact(t)
        .into_iter()
        .map(|(e, k)| (e, k.as_str().to_string(), 1.0))
        .collect();
    if let Some(got) = one_or_many(&base, exact)? {
        return Ok(got);
    }
    let sm: Vec<(String, String, f64)> = rt
        .forms_by_entity()
        .filter(|(_, forms)| {
            forms
                .iter()
                .skip(1)
                .any(|raw| tks_owner_rule::surface::same_surface(t, raw))
        })
        .map(|(e, _)| (e.clone(), "surface_match".to_string(), 0.97))
        .collect();
    if let Some(got) = one_or_many(&base, sm)? {
        return Ok(got);
    }
    let qt = tks_owner_rule::surface::tokens(t);
    if qt.len() == 1 {
        // a single word that is the first token of a Person's name or alias (two words or more)
        let first: Vec<(String, String, f64)> = rt
            .forms_by_entity()
            .filter(|(e, _)| {
                rt.idx
                    .position(e)
                    .is_some_and(|i| rt.idx.entities[i].type_id == "Person")
            })
            .filter(|(_, forms)| {
                forms.iter().skip(1).any(|raw| {
                    let tk = tks_owner_rule::surface::tokens(raw);
                    tk.len() >= 2 && tk[0] == qt[0]
                })
            })
            .map(|(e, _)| (e.clone(), "first_name".to_string(), 1.0))
            .collect();
        if let Some(got) = one_or_many(&base, first)? {
            return Ok(got);
        }
    }
    let fuzzy = rt.resolve(t, true, false);
    let mut cands: Vec<(f64, RowMap)> = Vec::new();
    for v in &fuzzy {
        cands.push((v.score, candidate(rt, &v.entity_id, &v.how, v.score)?));
    }
    // sorted by (-score, entity_id) on the rounded score the candidate carries
    cands.sort_by_dyn(|a, b| {
        let (sa, sb) = (
            a.1["score"].as_f64().unwrap_or(0.0),
            b.1["score"].as_f64().unwrap_or(0.0),
        );
        sb.partial_cmp(&sa)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1["entity_id"].as_str().cmp(&b.1["entity_id"].as_str()))
    });
    base.candidates = cands.into_iter().map(|(_, c)| c).collect();
    Ok(base)
}

fn quals_dict_of(quals: &[Value]) -> Value {
    Value::Object(
        quals
            .iter()
            .filter_map(Value::as_str)
            .filter_map(|q| q.split_once('=').map(|(a, b)| (a.to_string(), json!(b))))
            .collect(),
    )
}

/// What [`slot_values_any`] asks for.
#[derive(Debug, Clone, Copy)]
pub struct SlotQuery<'a> {
    pub subject: &'a str,
    pub pred: &'a str,
    pub via_object: bool,
    pub as_of: Option<&'a str>,
    /// At most this many entries (the oldest drop).
    pub limit: usize,
}

/// `slot_values_any`: every known value of a slot for ANY predicate, newest first (`value_entry` plus `who` and `qualifiers`).
#[allow(clippy::too_many_lines)]
pub fn slot_values_any(
    rt: &Retriever<'_>,
    sc: Scope<'_>,
    q: &SlotQuery<'_>,
    unconfirmed: &[RowMap],
) -> Result<Vec<RowMap>> {
    let SlotQuery {
        subject,
        pred,
        via_object,
        as_of,
        limit,
    } = *q;
    let multi = predicate(pred).is_some_and(|p| p.cardinality == Cardinality::Multi);
    let rows = if via_object {
        sc.load_facts_by_object(pred, subject)?
    } else if multi {
        sc.load_subject_facts(subject, pred)?
    } else {
        sc.load_slot_facts(subject, pred)?
    };
    let mut rows: Vec<Row> = rows
        .into_iter()
        .filter(|r| r.get("dismissed").and_then(Value::as_bool) != Some(true))
        .collect();
    let as_of = as_of.filter(|a| !a.is_empty());
    let mut roles: Vec<(String, &'static str)> = Vec::new();
    let mut set_role = |id: &str, role: &'static str| {
        if let Some(slot) = roles.iter_mut().find(|(i, _)| i == id) {
            slot.1 = role;
        } else {
            roles.push((id.to_string(), role));
        }
    };
    if multi {
        let use_rows: Vec<Row> = rows
            .into_iter()
            .filter(|r| {
                as_of.is_none_or(|a| text(r, "valid_from").is_some_and(|v| v.as_str() <= a) && !later(r, a))
            })
            .collect();
        let facts: Vec<_> = use_rows.iter().map(to_fact).collect();
        let res = tks_ontology::fold::resolve_set_slot(&facts);
        for r in &use_rows {
            set_role(row_str(r, "fact_id").unwrap_or_default(), "superseded");
        }
        for f in &res.evidence {
            set_role(&f.fact_id, "evidence");
        }
        for f in &res.removed {
            set_role(&f.fact_id, "retraction");
        }
        for f in res.shadowed.iter().chain(res.winner.iter()) {
            set_role(&f.fact_id, "current");
        }
        rows = use_rows;
    } else {
        let edges = crate::ask::edges_of(rt.store)?;
        let mut order: Vec<String> = Vec::new();
        let mut by_slot: std::collections::HashMap<String, Vec<&Row>> = std::collections::HashMap::new();
        for r in &rows {
            let sk = row_str(r, "slot_key").unwrap_or_default().to_string();
            if !by_slot.contains_key(&sk) {
                order.push(sk.clone());
            }
            by_slot.entry(sk).or_default().push(r);
        }
        for sk in &order {
            let facts: Vec<_> = by_slot[sk].iter().map(|r| to_fact(r)).collect();
            let res = fold_one(&facts, as_of, &edges)?;
            for f in &res.shadowed {
                set_role(&f.fact_id, "superseded");
            }
            for f in &res.evidence {
                set_role(&f.fact_id, "evidence");
            }
            for f in &res.sides {
                set_role(&f.fact_id, "contested");
            }
            if let Some(w) = &res.winner {
                set_role(&w.fact_id, "current");
            }
        }
    }
    let mut entries: Vec<RowMap> = Vec::new();
    for (fid, role) in &roles {
        let Some(r) = rows.iter().find(|r| row_str(r, "fact_id") == Some(fid)) else {
            continue;
        };
        let mut e = value_entry(rt, &fact_row(rt, r, true)?, role);
        let who = if via_object {
            val_of(r, "subject")
        } else {
            text(r, "object_entity_id").map_or_else(|| val_of(r, "object"), |o| json!(o))
        };
        e.insert("who".into(), who.clone());
        if via_object {
            e.insert("value".into(), who);
        }
        let quals = json_list(row_str(r, "qualifiers_json"));
        if !quals.is_empty() {
            e.insert("qualifiers".into(), quals_dict_of(&quals));
        }
        entries.push(e);
    }
    for u in unconfirmed {
        let mut e = value_entry(rt, u, "unconfirmed");
        let pick = |keys: [&str; 3]| -> Value {
            keys.iter()
                .find_map(|k| u.get(*k).filter(|v| tks_core::pyval::truthy(v)).cloned())
                .unwrap_or(Value::Null)
        };
        let who = if via_object {
            pick(["subject_entity_id", "subject_surface", "subject"])
        } else {
            pick(["object_entity_id", "object_surface", "object"])
        };
        e.insert("who".into(), who.clone());
        if via_object {
            e.insert("value".into(), who);
        }
        if let Some(q) = u
            .get("qualifiers")
            .and_then(Value::as_array)
            .filter(|q| !q.is_empty())
        {
            e.insert("qualifiers".into(), quals_dict_of(q));
        }
        entries.push(e);
    }
    let mut out = order_values(hide_history(rt, entries));
    out.truncate(limit);
    Ok(out)
}

fn val_of(r: &Row, k: &str) -> Value {
    r.get(k).cloned().unwrap_or(Value::Null)
}

const PREDICATE_WORDS: [(&str, &str); 6] = [
    ("owns", "own"),
    ("uses", "use"),
    ("member_of", "member"),
    ("reports_to", "report"),
    ("status", "status"),
    ("target_date", "date"),
];

/// `related_rows`: up to `limit` search hits that mention the entity (or surface) and the predicate word, for an `ask` that found nothing.
pub fn related_rows(
    rt: &Retriever<'_>,
    surface: &str,
    pred: &str,
    limit: usize,
    docs: Option<&BTreeSet<String>>,
) -> Result<Vec<Value>> {
    let word = PREDICATE_WORDS
        .iter()
        .find(|(p, _)| *p == pred)
        .map_or("", |(_, w)| *w);
    let stripped = surface.trim_matches(is_py_space);
    let q = if stripped.is_empty() {
        String::new()
    } else {
        let s = surface.replace('"', " ");
        let s = s.trim_matches(is_py_space);
        format!(
            "\"{s}\"{}",
            if word.is_empty() {
                String::new()
            } else {
                format!(" {word}")
            }
        )
    };
    if q.trim_matches(|c: char| c == '"' || c == ' ').is_empty() {
        return Ok(Vec::new());
    }
    let mut kw = Map::new();
    kw.insert("kind".into(), json!(["fact", "staged", "commitment"]));
    kw.insert("limit".into(), json!((limit * 10).max(50)));
    if let Some(d) = docs {
        kw.insert("_docs".into(), json!(d));
    }
    let res = crate::read::search_in(rt, rt.search_index()?, &q, &Value::Object(kw))?;
    // the subject must be among the matched units: the predicate word alone is no relation
    let unit = surface.replace('"', " ");
    let unit = unit.trim_matches(is_py_space);
    Ok(res
        .get("rows")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter(|r| {
                    r["matched"]["units"]
                        .as_array()
                        .is_some_and(|u| u.iter().any(|x| x.as_str() == Some(unit)))
                })
                .take(limit)
                .cloned()
                .collect()
        })
        .unwrap_or_default())
}

/// `values_headline(values, predicate)`: `N <predicate> values, newest X (doc, doc date, unconfirmed)` for an answer whose fold decided
/// nothing but whose slot holds values (EV-4). `values` are newest first.
#[must_use]
pub fn values_headline(values: &[RowMap], predicate: &str) -> Option<String> {
    let v = values.first()?;
    let truthy = |k: &str| v.get(k).is_some_and(tks_core::pyval::truthy);
    let state = if truthy("confirmed") {
        "confirmed"
    } else {
        "unconfirmed"
    };
    let n = values.len();
    let doc = doc_key(
        v.get("source_doc")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty()),
    );
    let when = if truthy("doc_date") {
        tks_core::pyval::py_str(&v["doc_date"])
    } else if truthy("valid_from") {
        tks_core::pyval::py_str(&v["valid_from"])
    } else {
        "undated".into()
    };
    let role = match v.get("role") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(r)) if r == "current" || r == "unconfirmed" => String::new(),
        Some(r) => format!(", {}", tks_core::pyval::py_str(r)),
    };
    Some(format!(
        "{n} {predicate} value{}, newest {} ({} {when}, {state}{role})",
        if n == 1 { "" } else { "s" },
        tks_core::pyval::py_str(v.get("value").unwrap_or(&Value::Null)),
        if doc.is_empty() { "-" } else { &doc }
    ))
}
