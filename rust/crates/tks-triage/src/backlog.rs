//! The payoff of answering a group and the queue order (`tks/backlog.py` `score_groups`, `rank`, `query_hits`, `_doc_dates`,
//! `commitment_texts`, `task_reason`; CB-5, GQ-1). The rule side of `tks.backlog` (classify, run, settle) lives in tks-review.
//!
//! Payoff: `w.fact_alone * staged facts it alone blocks + w.fact * other staged facts + w.owner * commitment owners + w.subject *
//! commitment subjects` (done records count `w.closed` of that) `+ w.query * logged read queries naming it + w.recent` when its newest
//! document is within `recent_days` of the newest. A group that blocks nothing (and no query names), or whose every form is a task
//! phrase, is DORMANT: payoff 0, listed last.

use crate::state::{Group, State, doc_key};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use tks_core::SortDyn;
use tks_store::{Store, row_str};
use tks_textnorm::loose_key;
use tks_workspace::BacklogPolicy;

/// What ranking needs from the workspace: its backlog policy and the query log (`<corpus_out>/query_log.jsonl`).
#[derive(Debug, Clone, Default)]
pub struct BacklogCtx {
    pub policy: BacklogPolicy,
    pub query_log: Option<PathBuf>,
}

impl BacklogCtx {
    /// The context of a workspace.
    #[must_use]
    pub fn of(ws: &tks_workspace::Workspace) -> Self {
        Self {
            policy: ws.policies.backlog.clone(),
            query_log: Some(ws.corpus_out().join("query_log.jsonl")),
        }
    }
}

/// The parts of a group's payoff (`g["payoff_parts"]`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PayoffParts {
    pub fact_alone: usize,
    pub fact: usize,
    pub owner: f64,
    pub subject: f64,
    pub query: usize,
    pub recent: usize,
}

impl PayoffParts {
    fn weighted(&self, pol: &BacklogPolicy) -> f64 {
        #[allow(clippy::cast_precision_loss)] // counts of rows
        let parts = [
            ("fact_alone", self.fact_alone as f64),
            ("fact", self.fact as f64),
            ("owner", self.owner),
            ("subject", self.subject),
            ("query", self.query as f64),
            ("recent", self.recent as f64),
        ];
        parts.iter().map(|(k, v)| pol.weight(k, 0.0) * v).sum()
    }
}

/// Python `round(x, 2)` (correctly rounded, ties to even on the exact binary value).
#[must_use]
pub fn round2(x: f64) -> f64 {
    format!("{x:.2}").parse().unwrap_or(x)
}

/// `{" " + loose_key(text) + " ": count}` of the logged read queries (empty without a log or on any read error).
#[must_use]
pub fn query_hits(path: Option<&Path>) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    let Some(path) = path else { return out };
    let Ok(text) = std::fs::read_to_string(path) else {
        return out;
    };
    for ln in text.lines() {
        if ln.trim_matches(tks_textnorm::is_py_space).is_empty() {
            continue;
        }
        let Ok(v) = tks_core::json::parse_str(ln) else {
            return BTreeMap::new();
        };
        let t = v.get("text").and_then(Value::as_str).unwrap_or("");
        *out.entry(format!(" {} ", loose_key(t, false))).or_insert(0) += 1;
    }
    out
}

/// `{document key: newest observed day}` over commitments and staged facts (`_doc_dates`).
pub fn doc_dates(store: &dyn Store) -> tks_store::Result<BTreeMap<String, String>> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let day = |r: &tks_store::Row| row_str(r, "d").unwrap_or("").chars().take(10).collect::<String>();
    if store.has_table("commitments")? {
        for r in store.query(
            "SELECT source_doc, MAX(observed_at) d FROM commitments GROUP BY source_doc ORDER BY source_doc",
            &[],
        )? {
            out.insert(doc_key(row_str(&r, "source_doc").unwrap_or("")), day(&r));
        }
    }
    for r in store.query(
        "SELECT source_doc, MAX(observed_at) d FROM staged_facts GROUP BY source_doc ORDER BY source_doc",
        &[],
    )? {
        let k = doc_key(row_str(&r, "source_doc").unwrap_or(""));
        let d = day(&r);
        let e = out.entry(k).or_default();
        if d > *e {
            *e = d;
        }
    }
    Ok(out)
}

/// Match keys of the commitment texts of the store (`commitment_texts`).
pub fn commitment_texts(store: &dyn Store) -> tks_store::Result<BTreeSet<String>> {
    if !store.has_table("commitments")? {
        return Ok(BTreeSet::new());
    }
    let rows = store.query("SELECT text FROM commitments ORDER BY rec_id", &[])?;
    Ok(tks_ontology::rules::phrases::commitment_keys(
        rows.iter().filter_map(|r| row_str(r, "text")),
    ))
}

/// The task-phrase lexicon of a policy (`phrases.lexicon(pol)`: its `task_verbs` replace the built-in verbs).
#[must_use]
pub fn lexicon(pol: &BacklogPolicy) -> tks_ontology::rules::phrases::Lexicon {
    tks_ontology::rules::phrases::Lexicon::with(Some(&pol.task_verbs), None, None)
}

/// The task-phrase shape when EVERY form of a group states an action, else `None` (GQ-1; off with `task_phrase_guard: false`).
#[must_use]
pub fn task_reason(
    members: &[String],
    pol: &BacklogPolicy,
    texts: &BTreeSet<String>,
    lex: &tks_ontology::rules::phrases::Lexicon,
) -> Option<&'static str> {
    if !pol.task_phrase_guard || members.is_empty() {
        return None;
    }
    let why: Vec<Option<&'static str>> = members
        .iter()
        .map(|m| tks_ontology::rules::phrases::task_phrase(m, Some(texts), lex))
        .collect();
    if why.iter().all(Option::is_some) {
        why[0]
    } else {
        None
    }
}

fn date_minus_days(day: &str, days: i64) -> Option<String> {
    let d = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    Some((d - chrono::Duration::days(days)).format("%Y-%m-%d").to_string())
}

/// Set `payoff`, `payoff_parts`, `task_phrase` and `dormant` on every group (`score_groups`).
pub fn score_groups(st: &mut State, store: &dyn Store, ctx: &BacklogCtx) -> tks_store::Result<()> {
    let pol = &ctx.policy;
    let closed: BTreeSet<String> = if store.has_table("commitments")? {
        store
            .query(
                "SELECT rec_id FROM commitments WHERE status='done' ORDER BY rec_id",
                &[],
            )?
            .iter()
            .filter_map(|r| row_str(r, "rec_id").map(str::to_string))
            .collect()
    } else {
        BTreeSet::new()
    };
    let hits = query_hits(ctx.query_log.as_deref());
    let texts = if pol.task_phrase_guard {
        commitment_texts(store)?
    } else {
        BTreeSet::new()
    };
    let lex = lexicon(pol);
    let dates = if pol.weight("recent", 0.0) == 0.0 {
        BTreeMap::new()
    } else {
        doc_dates(store)?
    };
    let newest = dates.values().max().cloned().unwrap_or_default();
    let cutoff = if newest.is_empty() {
        String::new()
    } else {
        date_minus_days(&newest, pol.recent_days).unwrap_or_default()
    };
    let w_closed = pol.weight("closed", 0.0);
    for g in &mut st.groups {
        let rec = |rs: &BTreeSet<String>| -> f64 {
            rs.iter()
                .map(|r| if closed.contains(r) { w_closed } else { 1.0 })
                .sum()
        };
        // D39 (digest-review): a group that blocks no record but that the extractor typed Person is a would-be owner: answering it
        // decides whether the name can own and be asked (a vendor typed Person would enter people's views), so it counts as one
        // owner and is not dormant
        let person_alone = g.facts.is_empty()
            && g.owners.is_empty()
            && g.subjects.is_empty()
            && crate::state::typed_person(Some(&g.type_guess));
        let blocked = person_alone || !(g.facts.is_empty() && g.owners.is_empty() && g.subjects.is_empty());
        let mut parts = PayoffParts {
            fact_alone: g.facts_alone,
            fact: g.facts.len() - g.facts_alone,
            owner: rec(&g.owners) + if person_alone { 1.0 } else { 0.0 },
            subject: rec(&g.subjects),
            ..PayoffParts::default()
        };
        if !hits.is_empty() {
            let keys: BTreeSet<String> = g
                .members
                .iter()
                .map(|m| format!(" {} ", loose_key(m, false)))
                .collect();
            parts.query = hits
                .iter()
                .filter(|(t, _)| keys.iter().any(|k| t.contains(k.as_str())))
                .map(|(_, n)| *n)
                .sum();
        }
        let newest_g = g
            .docs
            .iter()
            .map(|d| dates.get(d).cloned().unwrap_or_default())
            .max()
            .unwrap_or_default();
        parts.recent = usize::from(blocked && !cutoff.is_empty() && newest_g >= cutoff);
        g.task_phrase = task_reason(&g.members, pol, &texts, &lex);
        g.payoff = if (blocked || parts.query > 0) && g.task_phrase.is_none() {
            round2(parts.weighted(pol))
        } else {
            0.0
        };
        g.dormant = g.payoff == 0.0;
        g.payoff_parts = parts;
    }
    Ok(())
}

/// Order the queue by payoff (ties: impact, documents, head), then renumber and re-index (`rank`).
pub fn rank(st: &mut State, store: &dyn Store, ctx: &BacklogCtx) -> tks_store::Result<()> {
    score_groups(st, store, ctx)?;
    st.groups.sort_by_dyn(|a: &Group, b: &Group| {
        b.payoff
            .total_cmp(&a.payoff)
            .then_with(|| b.impact.cmp(&a.impact))
            .then_with(|| b.docs.len().cmp(&a.docs.len()))
            .then_with(|| a.head.to_lowercase().cmp(&b.head.to_lowercase()))
    });
    st.by_key.clear();
    for (i, g) in st.groups.iter_mut().enumerate() {
        g.rank = i + 1;
        for k in &g.keys {
            st.by_key.insert(k.clone(), i);
        }
    }
    Ok(())
}
