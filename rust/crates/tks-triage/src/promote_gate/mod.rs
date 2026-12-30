//! `tks-promote-gate`: the promotion gate (port of `tks/promote_gate.py`, docs/DECISIONS.md PG-1..PG-5).
//!
//! A staged fact moves to `facts` only if it passes the checks a FRESH confirmation of the same statement would pass, with the
//! endpoints it now resolves to. A fact that fails one stays STAGED with `reject_reason = "held: <check>: <detail>"`, is re-checked
//! on every later promotion pass, and stays evidence. Checks, in order (the first that fails holds the fact): `stale_plan`,
//! `predicate`, `date_clause`, `item`, `mixed` / `restates` (one document revision), `task_phrase`.

use chrono::NaiveDate;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use tks_core::ids::{FactKey, fact_ids};
use tks_ontology::rules::phrases::Lexicon;
use tks_store::{Row, Store, row_str};
use tks_textnorm::loose_key;

/// Prefix of `reject_reason` of a held fact (only rows with this prefix are re-written).
pub const HELD: &str = "held: ";
/// The checks, in order.
pub const CHECKS: [&str; 7] = [
    "stale_plan",
    "predicate",
    "date_clause",
    "item",
    "mixed",
    "restates",
    "task_phrase",
];
/// Single-valued slots the `mixed` rule reads.
pub const SINGLE: [&str; 2] = ["status", "target_date"];
/// `ontology.DERIVED`: the fidelity of a derived fact.
const DERIVED: &str = "DERIVED";

/// The error type of the store.
pub type Result<T> = std::result::Result<T, tks_core::Error>;

/// Is `reason` the reason of a held fact?
#[must_use]
pub fn is_held(reason: Option<&str>) -> bool {
    reason.is_some_and(|r| r.starts_with(HELD))
}

/// `'held: item: ...'` -> `item`.
#[must_use]
pub fn check_name(reason: Option<&str>) -> Option<String> {
    let r = reason?.strip_prefix(HELD)?;
    let n = r
        .split(':')
        .next()
        .unwrap_or("")
        .trim_matches(tks_textnorm::is_py_space);
    (!n.is_empty()).then(|| n.to_string())
}

/// `{check: count}` of held reasons.
#[must_use]
pub fn summary<'a, I: IntoIterator<Item = Option<&'a str>>>(reasons: I) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for r in reasons {
        if let Some(c) = check_name(r) {
            *out.entry(c).or_insert(0) += 1;
        }
    }
    out
}

fn spans(r: &Row) -> Vec<Value> {
    row_str(r, "source_spans_json")
        .and_then(|s| tks_core::json::parse_str(s).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
}

/// The quote of a row: its first non-empty span (a string, or an object's `quote`).
#[must_use]
pub fn quote(r: &Row) -> String {
    for x in spans(r) {
        if !tks_sources_truthy(&x) {
            continue;
        }
        return match x {
            Value::String(s) => s,
            Value::Object(m) => m.get("quote").and_then(Value::as_str).unwrap_or("").to_string(),
            _ => String::new(),
        };
    }
    String::new()
}

fn tks_sources_truthy(v: &Value) -> bool {
    tks_core::pyval::truthy(v)
}

/// `_quals(r)`: the row's qualifiers as `(key, value)` pairs (in stored order).
#[must_use]
pub fn quals(r: &Row) -> Vec<(String, String)> {
    row_str(r, "qualifiers_json")
        .and_then(|s| tks_core::json::parse_str(s).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|q| q.split_once('=').map(|(a, b)| (a.to_string(), b.to_string())))
        .collect()
}

/// The fact id the staged row `r` becomes when promoted with these endpoints (`extract._cmd_promote`).
#[must_use]
pub fn confirmed_id(r: &Row, sid: &str, obj: &str) -> String {
    let q = quals(r);
    let refs: Vec<(&str, &str)> = q.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let id_vf = tks_core::ids::id_valid_from_row(row_str(r, "valid_from"), row_str(r, "date_basis")); // RX-10
    fact_ids(&FactKey {
        subject: sid,
        predicate: row_str(r, "predicate").unwrap_or(""),
        qualifiers: &refs,
        object: obj,
        observed_at: row_str(r, "observed_at").unwrap_or(""),
        source_doc: row_str(r, "source_doc").unwrap_or(""),
        assertion_mode: row_str(r, "assertion_mode").unwrap_or(""),
        valid_from: id_vf.as_deref(),
    })
    .0
}

/// A Markdown table row: a line that starts with a cell separator and has at least two cells.
#[must_use]
pub fn table_row(q: &str) -> bool {
    q.lines().any(|line| {
        let t = line.trim_start_matches(tks_textnorm::is_py_space);
        t.starts_with('|') && t[1..].contains('|') && line.matches('|').count() >= 3
    })
}

fn names<S: AsRef<str>>(q: &str, forms: &[S]) -> bool {
    let k = loose_key(q, false);
    forms.iter().any(|f| {
        let fk = loose_key(f.as_ref(), false);
        !fk.is_empty() && k.contains(&fk)
    })
}

/// The document date of a `source_doc` (the document catalogue's `doc_date`), injected by the caller.
pub type DocDateFn<'a> = Box<dyn Fn(Option<&str>) -> Option<NaiveDate> + 'a>;

/// One staged row bound for a promotion pass: the row, its subject id, its object id (`None` for a value object).
pub type Bound<'r> = (&'r Row, String, Option<String>);

/// One promotion pass: caches the document dates, the entity names, the commitment texts and the slots it reads.
pub struct Gate<'a> {
    store: &'a dyn Store,
    docs_dir: Option<PathBuf>,
    doc_date: DocDateFn<'a>,
    lex: Lexicon,
    forms: RefCell<HashMap<String, Vec<String>>>,
    slots: RefCell<HashMap<(String, String), Vec<Row>>>,
    dates: RefCell<HashMap<Option<String>, Option<NaiveDate>>>,
    texts: RefCell<Option<BTreeSet<String>>>,
    texts_by_doc: RefCell<HashMap<String, String>>,
}

impl std::fmt::Debug for Gate<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gate")
            .field("docs_dir", &self.docs_dir)
            .finish_non_exhaustive()
    }
}

impl<'a> Gate<'a> {
    /// A gate over `store`; `docs_dir` = `<corpus>/docs` (the quote position of `keep_rank`), `doc_date` = the catalogue's dates,
    /// `lex` = the workspace's task-phrase lexicon.
    #[must_use]
    pub fn new(
        store: &'a dyn Store,
        docs_dir: Option<PathBuf>,
        doc_date: DocDateFn<'a>,
        lex: Lexicon,
    ) -> Self {
        Self {
            store,
            docs_dir,
            doc_date,
            lex,
            forms: RefCell::new(HashMap::new()),
            slots: RefCell::new(HashMap::new()),
            dates: RefCell::new(HashMap::new()),
            texts: RefCell::new(None),
            texts_by_doc: RefCell::new(HashMap::new()),
        }
    }

    /// The spellings of an endpoint: the surface as written, then the entity's name(s) and aliases.
    pub fn forms(&self, eid: Option<&str>, surface: Option<&str>) -> Result<Vec<String>> {
        let mut out: Vec<String> = surface
            .filter(|s| !s.trim_matches(tks_textnorm::is_py_space).is_empty())
            .map(|s| vec![s.to_string()])
            .unwrap_or_default();
        if let Some(eid) = eid.filter(|e| !e.is_empty() && !e.starts_with('~')) {
            if !self.forms.borrow().contains_key(eid) {
                let mut f: Vec<String> = self
                    .store
                    .query(
                        "SELECT name FROM entities WHERE entity_id=? ORDER BY name",
                        &[json!(eid)],
                    )?
                    .iter()
                    .filter_map(|r| row_str(r, "name").map(str::to_string))
                    .collect();
                f.extend(self.store.aliases_of(eid)?);
                self.forms.borrow_mut().insert(eid.to_string(), f);
            }
            for x in &self.forms.borrow()[eid] {
                if !out.contains(x) {
                    out.push(x.clone());
                }
            }
        }
        Ok(out)
    }

    fn date_of(&self, doc: Option<&str>) -> Option<NaiveDate> {
        let k = doc.map(str::to_string);
        if let Some(d) = self.dates.borrow().get(&k) {
            return *d;
        }
        let d = (self.doc_date)(doc);
        self.dates.borrow_mut().insert(k, d);
        d
    }

    fn texts(&self) -> Result<BTreeSet<String>> {
        if self.texts.borrow().is_none() {
            let t = if self.store.has_table("commitments")? {
                let rows = self
                    .store
                    .query("SELECT text FROM commitments ORDER BY rec_id", &[])?;
                tks_ontology::rules::phrases::commitment_keys(rows.iter().filter_map(|r| row_str(r, "text")))
            } else {
                BTreeSet::new()
            };
            *self.texts.borrow_mut() = Some(t);
        }
        Ok(self.texts.borrow().clone().unwrap_or_default())
    }

    fn slot(&self, subject: &str, predicate: &str) -> Result<Vec<Row>> {
        let k = (subject.to_string(), predicate.to_string());
        if !self.slots.borrow().contains_key(&k) {
            let rows = self.store.query(
                "SELECT fact_id, object, source_doc, valid_from, qualifiers_json, source_spans_json FROM facts WHERE subject=? AND predicate=? \
                 ORDER BY fact_id",
                &[json!(subject), json!(predicate)],
            )?;
            self.slots.borrow_mut().insert(k.clone(), rows);
        }
        Ok(self.slots.borrow()[&k].clone())
    }

    /// Where the row's quote starts in its document (whitespace folded); a quote not found sorts last.
    fn position(&self, r: &Row) -> usize {
        let doc = row_str(r, "source_doc").unwrap_or("").to_string();
        if !self.texts_by_doc.borrow().contains_key(&doc) {
            let mut text = String::new();
            if let Some(d) = &self.docs_dir {
                for cand in [doc.clone(), format!("{doc}.md")] {
                    let p = d.join(&cand);
                    if !cand.is_empty() && p.is_file() {
                        text = std::fs::read(&p)
                            .map(|b| tks_textnorm::decode_bytes(&b))
                            .unwrap_or_default();
                        break;
                    }
                }
            }
            self.texts_by_doc
                .borrow_mut()
                .insert(doc.clone(), split_join(&text));
        }
        let q = split_join(&quote(r));
        if q.is_empty() {
            return 1 << 30;
        }
        let t = self.texts_by_doc.borrow();
        t[&doc]
            .find(&q)
            .map_or(1 << 30, |byte| t[&doc][..byte].chars().count())
    }

    /// Which of two copies of one statement of one document a pass confirms: one with a `valid_from`, then the one stated FIRST in
    /// the document, then the lower id.
    fn keep_rank(&self, r: &Row) -> (bool, usize, String) {
        (
            row_str(r, "valid_from").is_none_or(str::is_empty),
            self.position(r),
            row_str(r, "fact_id").unwrap_or("").to_string(),
        )
    }

    /// The reason (`held: <check>: <detail>`) the staged row `r`, bound to subject `sid` / object `oid`, fails a fresh-confirmation
    /// check; `None` when it passes. `batch`: the other rows of this pass.
    pub fn check(
        &self,
        r: &Row,
        sid: &str,
        oid: Option<&str>,
        batch: &[Bound<'_>],
    ) -> Result<Option<String>> {
        Ok(self
            .why(r, sid, oid, batch)?
            .map(|(c, d)| format!("{HELD}{c}: {d}")))
    }

    #[allow(clippy::too_many_lines)] // one function in the reference
    fn why(
        &self,
        r: &Row,
        sid: &str,
        oid: Option<&str>,
        batch: &[Bound<'_>],
    ) -> Result<Option<(&'static str, String)>> {
        let p = row_str(r, "predicate").unwrap_or("");
        let q = quote(r);
        let fl = row_str(r, "flags").unwrap_or("");
        let derived = row_str(r, "source_fidelity") == Some(DERIVED) || fl.split(',').any(|x| x == "derived");
        let s_forms = self.forms(
            Some(sid),
            row_str(r, "subject_surface")
                .filter(|s| !s.is_empty())
                .or(row_str(r, "subject")),
        )?;
        let o_forms = if oid.is_some() {
            self.forms(oid, row_str(r, "object_surface"))?
        } else {
            Vec::new()
        };
        let obj: String = oid.map_or_else(|| row_str(r, "object").unwrap_or("").to_string(), str::to_string);
        let as_str = |v: &[String]| -> Vec<String> { v.to_vec() };
        if SINGLE.contains(&p) && !derived {
            let date = self.date_of(row_str(r, "source_doc"));
            let o = (p == "target_date").then_some(obj.as_str());
            if let Some(w) = tks_ontology::rules::predicate::stale_plan(&q, o, date) {
                return Ok(Some(("stale_plan", w)));
            }
        }
        if p == "owns"
            && oid.is_some()
            && let Some(w) =
                tks_ontology::rules::predicate::owns_mismatch(&q, o_forms.iter().map(String::as_str))
        {
            return Ok(Some(("predicate", w)));
        }
        if p == "uses"
            && oid.is_some()
            && let Some(rw) = tks_ontology::rules::predicate::depends_rewrite(
                &q,
                s_forms.iter().map(String::as_str),
                o_forms.iter().map(String::as_str),
            )
        {
            return Ok(Some((
                "predicate",
                format!(
                    "the quote states an order ({}): a depends_on statement, not uses",
                    tks_sources_repr(&rw.cue)
                ),
            )));
        }
        if p == "target_date"
            && let Some(w) = tks_dates::items::other_clause(Some(&q), &as_str(&s_forms))
        {
            return Ok(Some(("date_clause", w)));
        }
        if SINGLE.contains(&p) || (p == "owns" && oid.is_some()) {
            let qs = quals(r);
            let ms = qs.iter().find(|(k, _)| k == "milestone").map(|(_, v)| v.as_str());
            let forms = if p == "owns" { &o_forms } else { &s_forms };
            if let Some(it) = tks_dates::items::item_of(Some(&q), forms, p, ms)
                && it.rule != "Q"
            {
                return Ok(Some((
                    "item",
                    format!(
                        "the statement is about {} (rule {}), not the {} itself",
                        tks_sources_repr(&it.label),
                        it.rule,
                        if p == "owns" { "object" } else { "subject" }
                    ),
                )));
            }
        }
        if p == "owns" && oid.is_some() && table_row(&q) && !names(&q, &o_forms) {
            return Ok(Some((
                "item",
                "a table row that does not name the object: the object is the row's table or section, the row states its own item".into(),
            )));
        }
        if let Some(w) = self.same_doc(r, sid, &obj, batch)? {
            return Ok(Some(w));
        }
        let texts = self.texts()?;
        for (side, eid, surf) in [
            (
                "subject",
                Some(sid),
                row_str(r, "subject_surface")
                    .filter(|s| !s.is_empty())
                    .or(row_str(r, "subject")),
            ),
            ("object", oid, row_str(r, "object_surface")),
        ] {
            let Some(eid) = eid.filter(|e| !e.is_empty()) else {
                continue;
            };
            if row_str(r, &format!("{side}_entity_id")).is_some_and(|x| !x.is_empty())
                || (side == "object" && row_str(r, "object_surface").is_none_or(str::is_empty))
            {
                continue; // not bound in this pass (or a value object)
            }
            let mut cands: Vec<Option<String>> = vec![surf.map(str::to_string)];
            cands.extend(self.forms(Some(eid), None)?.into_iter().take(1).map(Some));
            for f in cands {
                let Some(f) = f.filter(|f| !f.is_empty()) else {
                    continue;
                };
                if let Some(kind) = tks_ontology::rules::phrases::task_phrase(&f, Some(&texts), &self.lex) {
                    return Ok(Some((
                        "task_phrase",
                        format!(
                            "the {side} {} is a task phrase ({kind}): the statement is about a work item",
                            tks_sources_repr(&f)
                        ),
                    )));
                }
            }
        }
        Ok(None)
    }

    #[allow(clippy::type_complexity)]
    fn same_doc(
        &self,
        r: &Row,
        sid: &str,
        obj: &str,
        batch: &[Bound<'_>],
    ) -> Result<Option<(&'static str, String)>> {
        let p = row_str(r, "predicate").unwrap_or("");
        let doc = row_str(r, "source_doc");
        let vf = row_str(r, "valid_from").unwrap_or("");
        let qj = row_str(r, "qualifiers_json").unwrap_or("[]");
        let norm = |v: &str| -> String {
            let t = v.trim_matches(tks_textnorm::is_py_space);
            if p == "status" {
                tks_textnorm::casefold(t)
            } else {
                t.to_string()
            }
        };
        // (fact id, object, valid_from, qualifiers, quote, first, confirmed id)
        let mut same: Vec<(String, String, String, String, String, bool, String)> = Vec::new();
        for f in self.slot(sid, p)? {
            if row_str(&f, "source_doc") == doc {
                let fid = row_str(&f, "fact_id").unwrap_or("").to_string();
                same.push((
                    fid.clone(),
                    row_str(&f, "object").unwrap_or("").to_string(),
                    row_str(&f, "valid_from").unwrap_or("").to_string(),
                    row_str(&f, "qualifiers_json").unwrap_or("[]").to_string(),
                    quote(&f),
                    true,
                    fid,
                ));
            }
        }
        let mine = self.keep_rank(r);
        let me = confirmed_id(r, sid, obj);
        let rid = row_str(r, "fact_id").unwrap_or("");
        for (b, bsid, boid) in batch {
            if row_str(b, "fact_id") != Some(rid)
                && bsid == sid
                && row_str(b, "predicate") == Some(p)
                && row_str(b, "source_doc") == doc
            {
                let bobj = boid
                    .clone()
                    .unwrap_or_else(|| row_str(b, "object").unwrap_or("").to_string());
                same.push((
                    row_str(b, "fact_id").unwrap_or("").to_string(),
                    bobj.clone(),
                    row_str(b, "valid_from").unwrap_or("").to_string(),
                    row_str(b, "qualifiers_json").unwrap_or("[]").to_string(),
                    quote(b),
                    self.keep_rank(b) < mine,
                    confirmed_id(b, bsid, &bobj),
                ));
            }
        }
        for (fid, o, _ovf, oq, _quo, first, other) in &same {
            if oq == qj && norm(o) == norm(obj) && *first && *other != me {
                return Ok(Some((
                    "restates",
                    format!("{fid} of the same document states this value"),
                )));
            }
        }
        if SINGLE.contains(&p) {
            let cue = change_cue(&quote(r));
            for (fid, o, ovf, oq, quo, _f, _i) in &same {
                if oq == qj && ovf == vf && norm(o) != norm(obj) && !cue && !change_cue(quo) {
                    return Ok(Some((
                        "mixed",
                        format!(
                            "the same document gives {p} {} too ({fid}); nothing says which is current",
                            tks_sources_repr(o)
                        ),
                    )));
                }
            }
        }
        Ok(None)
    }
}

fn change_cue(q: &str) -> bool {
    tks_dates::items::cues::CHANGE_RX
        .search(&tks_dates::items::py::chars(q))
        .is_some()
}

fn split_join(s: &str) -> String {
    s.split(tks_textnorm::is_py_space)
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Python `repr(str)`.
fn tks_sources_repr(s: &str) -> String {
    tks_core::pyval::py_repr_str(s)
}

/// `{staged fact id: held reason}` of the rows of one promotion pass that fail a fresh-confirmation check (`extract.gate_pass`).
/// The same-document rules read the other rows of the pass that pass every other check.
pub fn gate_pass(g: &Gate<'_>, ready: &[Bound<'_>]) -> Result<BTreeMap<String, String>> {
    let mut first: Vec<Option<String>> = Vec::with_capacity(ready.len());
    for (r, s, o) in ready {
        first.push(g.check(r, s, o.as_deref(), &[])?);
    }
    let batch: Vec<Bound<'_>> = ready
        .iter()
        .zip(&first)
        .filter(|(_, w)| w.is_none())
        .map(|(b, _)| (b.0, b.1.clone(), b.2.clone()))
        .collect();
    let mut out = BTreeMap::new();
    for ((r, _, _), w) in ready.iter().zip(&first) {
        if let Some(w) = w {
            out.insert(row_str(r, "fact_id").unwrap_or("").to_string(), w.clone());
        }
    }
    for (r, s, o) in &batch {
        if let Some(w) = g.check(r, s, o.as_deref(), &batch)? {
            out.insert(row_str(r, "fact_id").unwrap_or("").to_string(), w);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
