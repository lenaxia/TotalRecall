//! `facts.timeline` (`entity_view.timeline`, `timeline_history`, `values_headline`): every `status` / `target_date` value and the records
//! about a surface or entity, by document in date order, with the slot histories and decision chains of an entity.

use crate::util::{Obj, check_date, check_limit, truthy};
use crate::views::{DecisionArgs, SlotArgs, decision_chains, slot_history};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tks_candidates::make_form;
use tks_core::CollectBTree;
use tks_core::Error;
use tks_core::SortDyn;
use tks_engine::ask::{AskArgs, Scope, answer_with_unconfirmed};
use tks_engine::quotes::compact_tree;
use tks_engine::read::{Retriever, fact_row};
use tks_engine::retrieve::{resolve_subject, slot_view, value_entry};
use tks_search::doccat::doc_key;
use tks_search::tokens::stems;
use tks_textnorm::loose_key;

type R<T> = Result<T, Error>;

pub const TIMELINE_DOCS: i64 = 10;
pub const TIMELINE_PER_DOC: i64 = 5;
pub const TIMELINE_HISTORY_EPISODES: i64 = 8;
pub const TIMELINE_HISTORY_DECISIONS: i64 = 8;

fn gs<'a>(m: &'a Obj, k: &str) -> Option<&'a str> {
    m.get(k).and_then(Value::as_str)
}

fn gt<'a>(m: &'a Obj, k: &str) -> Option<&'a str> {
    gs(m, k).filter(|x| !x.is_empty())
}

fn f(m: &Obj, k: &str) -> f64 {
    m.get(k).and_then(Value::as_f64).unwrap_or(0.0)
}

/// `_vrow(v)` of the entity view (a value entry reduced to what the timeline shows).
fn vrow(v: &Obj) -> Obj {
    let g = |k: &str| v.get(k).cloned().unwrap_or(Value::Null);
    let mut out = Obj::new();
    out.insert("value".into(), g("value"));
    out.insert("role".into(), g("role"));
    out.insert("confirmed".into(), json!(v.get("confirmed").is_some_and(truthy)));
    out.insert("valid_from".into(), g("valid_from"));
    out.insert("doc_id".into(), json!(doc_key(gs(v, "source_doc"))));
    out.insert("doc_date".into(), g("doc_date"));
    out.insert("doc_title".into(), g("doc_title"));
    out.insert("fact_id".into(), g("fact_id"));
    out.insert("mode".into(), g("mode"));
    out.insert("quote".into(), g("quote"));
    out.insert(
        "quote_truncated".into(),
        json!(v.get("quote_truncated").is_some_and(truthy)),
    );
    if v.get("qualifiers").is_some_and(truthy) {
        out.insert("qualifiers".into(), g("qualifiers"));
    }
    if v.get("flags").is_some_and(truthy) {
        out.insert("flags".into(), g("flags"));
    }
    if v.get("stated_on").is_some_and(truthy) {
        out.insert("stated_on".into(), g("stated_on")); // RX-10
    }
    out
}

/// `values_headline(values)` of the timeline: how many `target_date` (else `status`) values, the fold's current one, the newest statement.
#[must_use]
pub fn values_headline(values: &[&Obj]) -> Option<String> {
    let (pred, mut vs) = ["target_date", "status"].iter().find_map(|p| {
        let vs: Vec<&Obj> = values
            .iter()
            .copied()
            .filter(|v| gs(v, "predicate") == Some(p))
            .collect();
        (!vs.is_empty()).then_some((*p, vs))
    })?;
    let when = |v: &Obj| {
        gt(v, "valid_from")
            .or_else(|| gt(v, "doc_date"))
            .unwrap_or("")
            .to_string()
    };
    vs.sort_by_dyn(|a, b| {
        (when(b), gs(b, "fact_id").unwrap_or("")).cmp(&(when(a), gs(a, "fact_id").unwrap_or("")))
    });
    let newest = vs[0];
    let cur: Vec<&Obj> = vs
        .iter()
        .copied()
        .filter(|v| gs(v, "role") == Some("current"))
        .collect();
    let n = format!(
        "{} {pred} value{}",
        vs.len(),
        if vs.len() == 1 { "" } else { "s" }
    );
    let py = tks_core::pyval::py_str;
    let show = |v: &Obj| {
        let w = when(v);
        format!(
            "{} ({} {}, {})",
            py(v.get("value").unwrap_or(&Value::Null)),
            gt(v, "doc_id").unwrap_or("-"),
            if w.is_empty() { "undated" } else { &w },
            py(v.get("role").unwrap_or(&Value::Null))
        )
    };
    if let Some(c) = cur.first() {
        let mut out = format!("{n}; current {}", show(c));
        if !std::ptr::eq(newest, *c) {
            out.push_str(&format!("; newest statement {}", show(newest)));
        }
        return Some(out);
    }
    Some(format!("{n}; newest {}", show(newest)))
}

/// `timeline_history(store, eid, as_of, include_unconfirmed)`: per slot the current value and the episodes, then the decision records.
pub fn timeline_history(
    rt: &Retriever<'_>,
    eid: &str,
    as_of: Option<&str>,
    include_unconfirmed: bool,
) -> R<Obj> {
    let mut out = Obj::new();
    for pred in ["target_date", "status", "owner"] {
        let a = SlotArgs {
            as_of: as_of.map_or(Value::Null, |x| json!(x)),
            include_unconfirmed,
            limit: json!(TIMELINE_HISTORY_EPISODES),
            restated_shown: 0,
            ..SlotArgs::default()
        };
        let h = slot_history(rt, eid, &json!(pred), &a)?;
        let eps_in = h["episodes"].as_array().cloned().unwrap_or_default();
        if eps_in.is_empty() {
            continue;
        }
        let mut eps = Vec::new();
        for e in &eps_in {
            let si = &e["stated_in"];
            let mut row = Obj::new();
            row.insert("value".into(), e["value"].clone());
            row.insert("since".into(), e["since"].clone());
            row.insert("until".into(), e.get("until").cloned().unwrap_or(Value::Null));
            row.insert("doc_id".into(), si["doc_id"].clone());
            row.insert("quote".into(), si.get("quote").cloned().unwrap_or(Value::Null));
            row.insert("restated".into(), e["restated"].clone());
            for k in ["name", "contested", "stale_restatements"] {
                if let Some(v) = e.get(k).filter(|v| truthy(v)) {
                    row.insert(
                        k.into(),
                        if k == "stale_restatements" {
                            json!(v.as_array().map_or(0, Vec::len))
                        } else {
                            v.clone()
                        },
                    );
                }
            }
            if let Some(r) = si.get("revision").filter(|v| truthy(v)) {
                row.insert("revision".into(), r.clone());
            }
            eps.push(Value::Object(row));
        }
        out.insert(
            pred.into(),
            json!({"current": h["current"], "changes": h["counts"]["changes"], "episodes": eps, "truncated": h["truncated"]}),
        );
    }
    let da = DecisionArgs {
        as_of: as_of.map_or(Value::Null, |x| json!(x)),
        limit: json!(TIMELINE_HISTORY_DECISIONS),
        ..DecisionArgs::default()
    };
    let d = decision_chains(rt, Some(eid), &da)?;
    if d["decisions"].as_array().is_some_and(|v| !v.is_empty()) {
        let rows: Vec<Value> = d["decisions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| {
                let m: Obj = [
                    "rec_id",
                    "text",
                    "stated_on",
                    "doc_id",
                    "state",
                    "superseded_by",
                    "supersedes",
                    "revision",
                ]
                .iter()
                .filter_map(|k| {
                    r.get(*k)
                        .filter(|v| !v.is_null())
                        .map(|v| ((*k).to_string(), v.clone()))
                })
                .collect();
                Value::Object(m)
            })
            .collect();
        out.insert(
            "decisions".into(),
            json!({"total": d["total"], "superseded": d["counts"]["superseded"], "rows": rows, "truncated": d["truncated"]}),
        );
    }
    Ok(out)
}

/// `(document date, document id, due, words)` of a dated record of the timeline.
type Later = (String, String, Value, BTreeSet<String>);

struct Doc {
    score: f64,
    best: f64,
    records: Vec<Obj>,
    slot_hits: Vec<Obj>,
    nvalues: usize,
    date: Value,
    title: Value,
    kind: Value,
}

fn new_doc() -> Doc {
    Doc {
        score: 0.0,
        best: 0.0,
        records: Vec::new(),
        slot_hits: Vec::new(),
        nvalues: 0,
        date: Value::Null,
        title: Value::Null,
        kind: Value::Null,
    }
}

fn words(h: &Obj) -> BTreeSet<String> {
    stems(gs(h, "text").unwrap_or(""))
        .into_iter()
        .filter(|t| !t.chars().any(|c| crate::util::py_isdigit(&c.to_string())))
        .collect()
}

/// A value of the timeline (`values`, deduplicated by fact id) with the predicate and the subject it was found for.
fn add_value(v: &Obj, pred: &str, subject: &str, values: &mut Vec<(String, Obj)>) {
    let Some(fid) = gt(v, "fact_id").map(str::to_string) else {
        return;
    };
    if values.iter().any(|(k, _)| *k == fid) {
        return;
    }
    let mut row = vrow(v);
    row.insert("predicate".into(), json!(pred));
    row.insert("subject".into(), json!(subject));
    values.push((fid, row));
}

/// The search hits of a timeline by document, in first-hit order: slot rows (`target_date`, `status`) are kept for their values,
/// records scored by kind, a due date and completeness.
fn hits_by_doc(hits: &Value) -> R<(Vec<String>, BTreeMap<String, Doc>)> {
    let mut order: Vec<String> = Vec::new();
    let mut by_doc: BTreeMap<String, Doc> = BTreeMap::new();
    for h in hits.get("rows").and_then(Value::as_array).into_iter().flatten() {
        let Some(h) = h.as_object() else { continue };
        let k = gs(h, "doc_id").unwrap_or("").to_string();
        if !by_doc.contains_key(&k) {
            order.push(k.clone());
            by_doc.insert(k.clone(), new_doc());
        }
        let d = by_doc
            .get_mut(&k)
            .ok_or_else(|| crate::util::bad("internal", "doc"))?;
        let sc = f(h, "score");
        if matches!(gs(h, "kind"), Some("fact" | "staged")) {
            if matches!(gs(h, "predicate"), Some("target_date" | "status")) {
                d.score += sc;
                d.best = d.best.max(sc);
                d.slot_hits.push(h.clone());
            }
            continue;
        }
        let dated = h.get("due").is_some_and(truthy);
        #[allow(clippy::cast_precision_loss)]
        let bonus = 1.0
            + 0.15 * crate::entity::kind_rank(gs(h, "record_kind").unwrap_or("")) as f64 / 6.0
            + if dated { 0.1 } else { 0.0 };
        let complete = h.get("complete").is_none_or(truthy);
        let s = sc * bonus * if complete { 1.0 } else { 0.7 };
        d.score += s;
        d.best = d.best.max(s);
        let mut rec = h.clone();
        rec.insert("_s".into(), json!(s));
        d.records.push(rec);
    }
    Ok((order, by_doc))
}

/// The values of the slot rows the search found (an open staged fact as an unconfirmed value, a fact through its slot's fold), in
/// document order, after the subject's own values.
fn add_slot_hit_values(
    rt: &Retriever<'_>,
    order: &[String],
    by_doc: &BTreeMap<String, Doc>,
    values: &mut Vec<(String, Obj)>,
) -> R<()> {
    let mut folds: BTreeMap<(String, String), BTreeMap<String, Obj>> = BTreeMap::new();
    for k in order {
        let slot_hits = by_doc[k].slot_hits.clone();
        for h in slot_hits {
            let hid = gs(&h, "id").unwrap_or("").to_string();
            if values.iter().any(|(x, _)| *x == hid) {
                continue;
            }
            let pred = gs(&h, "predicate").unwrap_or("").to_string();
            if gs(&h, "kind") == Some("staged") {
                if let Some(r) = rt
                    .store
                    .query(
                        "SELECT * FROM staged_facts WHERE fact_id=? ORDER BY fact_id",
                        &[json!(hid)],
                    )?
                    .first()
                {
                    let ve = value_entry(rt, &fact_row(rt, r, false)?, "unconfirmed");
                    let subj = crate::util::t(r, "subject_entity_id")
                        .or_else(|| crate::util::t(r, "subject_surface"))
                        .or_else(|| crate::util::s(r, "subject"))
                        .unwrap_or("")
                        .to_string();
                    add_value(&ve, &pred, &subj, values);
                }
                continue;
            }
            let Some(r) = rt
                .store
                .query(
                    "SELECT * FROM facts WHERE fact_id=? ORDER BY fact_id",
                    &[json!(hid)],
                )?
                .into_iter()
                .next()
            else {
                continue;
            };
            let subj = crate::util::s(&r, "subject").unwrap_or("").to_string();
            let fk = (
                subj.clone(),
                crate::util::s(&r, "predicate").unwrap_or("").to_string(),
            );
            if !folds.contains_key(&fk) {
                let view = slot_view(
                    rt,
                    Scope {
                        store: rt.store,
                        docs: None,
                        ids: None,
                    },
                    &fk.0,
                    &fk.1,
                    None,
                    &[],
                )?;
                let m: BTreeMap<String, Obj> = view
                    .get("values")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|v| {
                        v.as_object()
                            .map(|o| (gs(o, "fact_id").unwrap_or("").to_string(), o.clone()))
                    })
                    .collect_btree();
                folds.insert(fk.clone(), m);
            }
            if let Some(v) = folds[&fk].get(&hid) {
                add_value(v, &pred, &subj, values);
            }
        }
    }
    Ok(())
}

/// `facts.timeline` (`TKS.timeline`): `text`, and `docs`, `per_doc`, `include_unconfirmed`, `since`, `until`, `compact`, `as_of`, `history`.
#[allow(clippy::too_many_lines)] // one function in the reference
pub fn facts_timeline(rt: &Retriever<'_>, kw: &Map<String, Value>) -> R<Value> {
    let arg = |k: &str| kw.get(k).cloned().unwrap_or(Value::Null);
    let since = check_date("since", &arg("since"))?;
    let mut until = check_date("until", &arg("until"))?;
    let as_of = check_date("as_of", &arg("as_of"))?;
    if let Some(a) = &as_of {
        until = Some(match until {
            Some(u) if u < *a => u,
            _ => a.clone(),
        });
    }
    let n_docs = usize::try_from(check_limit(&arg("docs"), TIMELINE_DOCS)?.min(50)).unwrap_or(10);
    let n_per = usize::try_from(check_limit(&arg("per_doc"), TIMELINE_PER_DOC)?.min(20)).unwrap_or(5);
    let include_unconfirmed = kw.get("include_unconfirmed").is_none_or(truthy);
    let compact = kw.get("compact").is_some_and(truthy);
    let history = kw.get("history").is_none_or(truthy);
    let text = match kw.get("text") {
        Some(Value::String(t)) if !tks_dates::items::py::strip(t).is_empty() => t.clone(),
        _ => {
            return Err(crate::util::bad(
                "timeline needs a text (an entity or a surface)",
                "text",
            ));
        }
    };
    let q = tks_dates::items::py::strip(&text).to_string();
    let sres = resolve_subject(rt, &q)?;
    let mut eid = if sres.status == "resolved" {
        sres.entity_id.clone()
    } else {
        None
    };
    if eid.is_some()
        && tks_dates::items::py::split_ws(&text).len() > 1
        && !matches!(
            sres.how.as_deref(),
            Some("id" | "name" | "alias" | "surface_match")
        )
    {
        eid = None;
    }
    let key = eid.clone().unwrap_or_else(|| q.clone());

    // 1. values of the recency-first slots of the subject, then of every slot row the search finds
    let mut values: Vec<(String, Obj)> = Vec::new();
    for pred in ["target_date", "status"] {
        let mut a = AskArgs::new(&key, pred);
        a.as_of.clone_from(&as_of);
        a.include_unconfirmed = include_unconfirmed;
        a.retriever_given = true;
        let got = answer_with_unconfirmed(rt, &a)?;
        for v in got.get("values").and_then(Value::as_array).into_iter().flatten() {
            if let Some(v) = v.as_object() {
                add_value(v, pred, &key, &mut values);
            }
        }
    }
    let mut skw = Map::new();
    skw.insert("kind".into(), json!(["fact", "staged", "commitment"]));
    skw.insert("limit".into(), json!(200));
    skw.insert("match".into(), json!("auto"));
    if !include_unconfirmed {
        skw.insert("unconfirmed".into(), json!(false));
    }
    let hits = tks_engine::read::search(rt, &q, &Value::Object(skw))?;
    // 2. records and slot rows the search found, by document
    let (mut order, mut by_doc) = hits_by_doc(&hits)?;
    add_slot_hit_values(rt, &order, &by_doc, &mut values)?;
    // documents that hold a value always count, and a value is worth as much as the best search hit
    let top_hit = {
        let m = by_doc.values().map(|d| d.best).fold(f64::NEG_INFINITY, f64::max);
        if by_doc.is_empty() || m == 0.0 { 1.0 } else { m }
    };
    for (_, v) in &values {
        let k = gs(v, "doc_id").unwrap_or("").to_string();
        if !by_doc.contains_key(&k) {
            order.push(k.clone());
            by_doc.insert(k.clone(), new_doc());
        }
        if let Some(d) = by_doc.get_mut(&k) {
            d.nvalues += 1;
        }
    }
    for d in by_doc.values_mut() {
        if d.nvalues > 0 {
            #[allow(clippy::cast_precision_loss)]
            let b = top_hit * (1.0 + 0.25 * d.nvalues.min(4) as f64);
            d.best = d.best.max(b);
        }
    }
    for (k, d) in &mut by_doc {
        let it = rt.catalog.item(k, false);
        d.date = it["date"].clone();
        d.title = it["title"].clone();
        d.kind = it["kind"].clone();
    }
    let has_value = |k: &str| values.iter().any(|(_, v)| gs(v, "doc_id") == Some(k));
    let cand: Vec<String> = order
        .iter()
        .filter(|k| {
            let d = &by_doc[*k];
            let date = d.date.as_str().filter(|x| !x.is_empty());
            since.as_deref().is_none_or(|s| date.is_some_and(|x| x >= s))
                && until.as_deref().is_none_or(|u| date.is_some_and(|x| x <= u))
                && (!d.records.is_empty() || has_value(k))
        })
        .cloned()
        .collect();
    let rank = |k: &String| {
        let d = &by_doc[k];
        #[allow(clippy::cast_precision_loss)]
        let denom = (d.records.len() as f64).sqrt().max(1.0);
        crate::entity::round_n(d.best * 0.6 + d.score * 0.4 / denom, 4)
    };
    let mut top: Vec<String> = cand.clone();
    top.sort_by_dyn(|a, b| rank(b).total_cmp(&rank(a)).then_with(|| a.cmp(b)));
    top.truncate(n_docs);
    top.sort_by_dyn(|a, b| {
        let (da, db) = (by_doc[a].date.as_str(), by_doc[b].date.as_str());
        (by_doc[a].date.is_null(), da.unwrap_or(""), a.as_str()).cmp(&(
            by_doc[b].date.is_null(),
            db.unwrap_or(""),
            b.as_str(),
        ))
    });
    let chosen: BTreeSet<&String> = top.iter().collect();

    // superseded records: the same subject dated differently by a LATER document of the timeline
    let ids: Vec<String> = top
        .iter()
        .flat_map(|k| {
            by_doc[k]
                .records
                .iter()
                .filter_map(|h| gs(h, "id").map(str::to_string))
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut subj: BTreeMap<String, Option<String>> = BTreeMap::new();
    for part in ids.chunks(500) {
        let marks = vec!["?"; part.len()].join(",");
        let params: Vec<Value> = part.iter().map(|x| json!(x)).collect();
        for r in rt.store.query(
            &format!("SELECT rec_id, subject_entity_id, subject_surface FROM commitments WHERE rec_id IN ({marks}) ORDER BY rec_id"),
            &params,
        )? {
            let k = crate::util::t(&r, "subject_entity_id")
                .map(str::to_string)
                .or_else(|| Some(make_form(crate::util::s(&r, "subject_surface").unwrap_or("")).key).filter(|x| !x.is_empty()));
            subj.insert(crate::util::s(&r, "rec_id").unwrap_or("").to_string(), k);
        }
    }
    let mut latest: BTreeMap<(String, String), Vec<Later>> = BTreeMap::new();
    let vkey = |v: &Value| tks_core::pyval::py_repr(v);
    for k in &top {
        let d = &by_doc[k];
        for h in &d.records {
            if let Some(Some(sk)) = subj.get(gs(h, "id").unwrap_or(""))
                && h.get("due").is_some_and(truthy)
            {
                let rk = h.get("record_kind").cloned().unwrap_or(Value::Null);
                latest.entry((sk.clone(), vkey(&rk))).or_default().push((
                    d.date.as_str().unwrap_or("").to_string(),
                    k.clone(),
                    h["due"].clone(),
                    words(h),
                ));
            }
        }
    }
    let mut documents: Vec<Value> = Vec::new();
    for k in &top {
        let d = &by_doc[k];
        let mut vs: Vec<&Obj> = values
            .iter()
            .map(|(_, v)| v)
            .filter(|v| gs(v, "doc_id") == Some(k))
            .collect();
        vs.sort_by_dyn(|a, b| {
            (gs(a, "predicate").unwrap_or(""), gt(a, "value").unwrap_or(""))
                .cmp(&(gs(b, "predicate").unwrap_or(""), gt(b, "value").unwrap_or("")))
        });
        let mut recs: Vec<&Obj> = d.records.iter().collect();
        recs.sort_by_dyn(|a, b| {
            f(b, "_s")
                .total_cmp(&f(a, "_s"))
                .then_with(|| gs(a, "id").cmp(&gs(b, "id")))
        });
        recs.truncate(n_per);
        recs.sort_by_dyn(|a, b| {
            let due = |x: &Obj| {
                x.get("due")
                    .filter(|v| !v.is_null())
                    .and_then(Value::as_str)
                    .map(str::to_string)
            };
            (
                due(a).is_none(),
                due(a).unwrap_or_default(),
                gs(a, "id").unwrap_or(""),
            )
                .cmp(&(
                    due(b).is_none(),
                    due(b).unwrap_or_default(),
                    gs(b, "id").unwrap_or(""),
                ))
        });
        let mut rows: Vec<Value> = Vec::new();
        for h in recs {
            let g = |x: &str| h.get(x).cloned().unwrap_or(Value::Null);
            let mut row = Obj::new();
            row.insert("rec_id".into(), g("id"));
            row.insert("kind".into(), g("record_kind"));
            row.insert("status".into(), g("status"));
            row.insert("text".into(), g("text"));
            row.insert("due".into(), g("due"));
            row.insert(
                "owner".into(),
                crate::util::js(gt(h, "owner_entity_id").or_else(|| gs(h, "owner_surface"))),
            );
            row.insert("quote".into(), g("quote"));
            row.insert(
                "quote_truncated".into(),
                json!(h.get("quote_truncated").is_some_and(truthy)),
            );
            if let Some(Some(sk)) = subj.get(gs(h, "id").unwrap_or(""))
                && h.get("due").is_some_and(truthy)
            {
                let me = words(h);
                let rk = vkey(&g("record_kind"));
                let here = (d.date.as_str().unwrap_or("").to_string(), k.clone());
                let later: Vec<&Later> = latest
                    .get(&(sk.clone(), rk))
                    .into_iter()
                    .flatten()
                    .filter(|x| {
                        #[allow(clippy::cast_precision_loss)]
                        let need = 0.5 * me.len().min(x.3.len()).max(1) as f64;
                        #[allow(clippy::cast_precision_loss)]
                        let common = me.intersection(&x.3).count() as f64;
                        (x.0.clone(), x.1.clone()) > here && x.2 != h["due"] && common >= need
                    })
                    .collect();
                if let Some(best) = later.iter().max_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1))) {
                    row.insert("superseded_by".into(), json!(best.1));
                }
            }
            rows.push(Value::Object(row));
        }
        documents.push(json!({"doc_id": k, "date": d.date, "title": d.title, "kind": d.kind,
            "values": vs.iter().map(|v| Value::Object((*v).clone())).collect::<Vec<_>>(), "records": rows, "records_total": d.records.len()}));
    }
    let mut vals: Vec<&Obj> = values
        .iter()
        .map(|(_, v)| v)
        .filter(|v| chosen.is_empty() || chosen.contains(&gs(v, "doc_id").unwrap_or("").to_string()))
        .collect();
    vals.sort_by_dyn(|a, b| {
        let w = |v: &Obj| {
            gt(v, "valid_from")
                .or_else(|| gt(v, "doc_date"))
                .unwrap_or("")
                .to_string()
        };
        (
            w(a),
            gs(a, "predicate").unwrap_or(""),
            gt(a, "fact_id").unwrap_or(""),
        )
            .cmp(&(
                w(b),
                gs(b, "predicate").unwrap_or(""),
                gt(b, "fact_id").unwrap_or(""),
            ))
    });
    let me = loose_key(&key, false);
    let own: Vec<&Obj> = values
        .iter()
        .map(|(_, v)| v)
        .filter(|v| {
            loose_key(
                &tks_core::pyval::py_str(v.get("subject").filter(|x| truthy(x)).unwrap_or(&json!(""))),
                false,
            ) == me
        })
        .collect();
    let all: Vec<&Obj> = values.iter().map(|(_, v)| v).collect();
    let headline = values_headline(if own.is_empty() { &all } else { &own });
    let mut out = Obj::new();
    out.insert("query".into(), json!(text));
    out.insert(
        "entity".into(),
        eid.as_ref()
            .map_or(Value::Null, |e| json!({"entity_id": e, "name": rt.names.get(e)})),
    );
    out.insert("headline".into(), headline.map_or(Value::Null, Value::String));
    out.insert(
        "values".into(),
        Value::Array(vals.iter().map(|v| Value::Object((*v).clone())).collect()),
    );
    out.insert("documents".into(), Value::Array(documents));
    out.insert(
        "counts".into(),
        json!({"documents": cand.len(), "values": values.len(), "records": cand.iter().map(|k| by_doc[k].records.len()).sum::<usize>()}),
    );
    out.insert("truncated".into(), json!(cand.len() > top.len()));
    if let Some(a) = &as_of {
        out.insert("as_of".into(), json!(a));
    }
    if history && let Some(e) = &eid {
        out.insert(
            "history".into(),
            Value::Object(timeline_history(rt, e, as_of.as_deref(), include_unconfirmed)?),
        );
    }
    let mut v = Value::Object(out);
    tks_engine::read::mark_doc_flags(rt, &mut v); // RAS-4: every value, record and document of a flagged document says so
    if compact {
        compact_tree(&mut v);
    }
    Ok(v)
}
