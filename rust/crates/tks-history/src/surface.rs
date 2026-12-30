//! The surface page (EV-10, `entity_view.surface_page`): what the knowledge base says about a phrase that is not an entity.

use crate::entity::{PAGE_BYTES, neg, not_found, transcript_variants};
use crate::util::{Obj, truthy};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tks_core::Error;
use tks_core::SortDyn;
use tks_dates::items::py::{chars, join_ws, re_escape, rx};
use tks_engine::quotes::{compact_tree, quote_truncated};
use tks_engine::read::{IndexRow, Retriever, SearchIndex, quotes_of};
use tks_search::tokens::stems;
use tks_textnorm::casefold;

type R<T> = Result<T, Error>;

pub const CONCEPT_MIN_DOCS: usize = 3;
pub const PASSAGES_PER_DOC: usize = 2;
pub const PASSAGE_CHARS: usize = 300;

fn phrase_in(stem_list: &[String], phrase: &[String]) -> bool {
    let n = phrase.len();
    n > 0 && stem_list.len() >= n && (0..=stem_list.len() - n).any(|i| stem_list[i..i + n] == *phrase)
}

fn gs<'a>(m: &'a Obj, k: &str) -> Option<&'a str> {
    m.get(k).and_then(Value::as_str)
}

/// `(found through a variant, rank, -score, row id, row index)` of one row of a document.
type DocHit = (bool, u8, f64, String, usize);

struct Hit {
    variant: Option<String>,
    score: f64,
    about: bool,
    quote: Option<String>,
}

fn surface_row(rt: &Retriever<'_>, idx: &SearchIndex, row: &IndexRow, hit: &Hit) -> Obj {
    let q = hit.quote.clone().or_else(|| row.quote.clone());
    let mut out = Obj::new();
    out.insert("kind".into(), json!(row.kind));
    out.insert("id".into(), json!(row.id));
    out.insert("date".into(), row.date.as_ref().map_or(Value::Null, |d| json!(d)));
    out.insert(
        "confirmed".into(),
        idx.row_confirmed(rt, row).map_or(Value::Null, |c| json!(c)),
    );
    out.insert("text".into(), json!(row.text));
    out.insert("quote".into(), q.as_ref().map_or(Value::Null, |x| json!(x)));
    out.insert("quote_truncated".into(), json!(quote_truncated(q.as_deref())));
    let o = |x: &Option<String>| x.as_ref().map_or(Value::Null, |v| json!(v));
    if matches!(row.kind, "fact" | "staged") {
        out.insert("subject".into(), o(&row.subject));
        out.insert("predicate".into(), o(&row.predicate));
        out.insert("object".into(), o(&row.object));
        if out["quote"] == out["text"] {
            out.shift_remove("text");
        }
    } else {
        out.insert("record_kind".into(), o(&row.record_kind));
        out.insert("status".into(), o(&row.status));
        out.insert("due".into(), row.due.clone());
        out.insert(
            "owner".into(),
            o(&row
                .owner_entity
                .clone()
                .filter(|x| !x.is_empty())
                .or_else(|| row.owner_surface.clone())),
        );
    }
    let flags = idx.row_flags(rt, row);
    if !flags.is_empty() {
        out.insert("flags".into(), json!(flags));
    }
    if let Some(v) = &hit.variant {
        out.insert("variant".into(), json!(v));
    }
    out
}

fn split_by(rxp: &tks_dates::pyre::Regex, t: &[char]) -> Vec<Vec<char>> {
    let mut out = Vec::new();
    let mut last = 0;
    for m in rxp.find_all(t) {
        if m.end() == m.start() {
            continue;
        }
        out.push(t[last..m.start()].to_vec());
        last = m.end();
    }
    out.push(t[last..].to_vec());
    out
}

static PARA: std::sync::LazyLock<tks_dates::pyre::Regex> =
    std::sync::LazyLock::new(|| tks_dates::items::py::constant(r"\n\s*\n|\n(?=[#\-*|])", false));
static SENT: std::sync::LazyLock<tks_dates::pyre::Regex> =
    std::sync::LazyLock::new(|| tks_dates::items::py::constant(r"(?<=[.!?])\s+(?=[A-Z*#\[])", false));

/// `_passages(store, surface, quoted)`: up to two sentences per document that name `surface` and are no row's quote, definitions first.
fn passages(rt: &Retriever<'_>, surface: &str, quoted: &BTreeSet<String>) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    let words: Vec<String> = crate::docdiff::word_runs(surface)
        .iter()
        .map(|w| re_escape(w))
        .collect();
    if words.is_empty() {
        return out;
    }
    let j = words.join(r"[\s\-_]*");
    let srx = rx(&format!(r"(?<!\w){j}s?(?!\w)"), true);
    let dfn = rx(
        &format!(r"(?<!\w)\**{j}\**\s*(\([^)]{{0,120}}\)\s*)?(is|are|=|means|stands for)\b"),
        true,
    );
    let Some(dir) = rt.catalog.docs_dir() else {
        return out;
    };
    let long: Vec<&String> = quoted.iter().filter(|q| q.chars().count() > 30).collect();
    for (d, m) in rt.catalog.entries() {
        let Some(file) = m.get("file").and_then(Value::as_str) else {
            continue;
        };
        let Ok(bytes) = std::fs::read(dir.join(file)) else {
            continue;
        };
        let text = tks_textnorm::decode_bytes(&bytes);
        let tc = chars(&text);
        if srx.search(&tc).is_none() {
            continue;
        }
        let mut sents: Vec<(u8, usize, String)> = Vec::new();
        for para in split_by(&PARA, &tc) {
            for sent in split_by(&SENT, &para) {
                let one = join_ws(&sent.iter().collect::<String>());
                let oc = chars(&one);
                let Some(mt) = srx.search(&oc) else { continue };
                let cf = casefold(&one);
                if quoted.contains(&cf)
                    || long
                        .iter()
                        .any(|q| cf.contains(q.as_str()) || q.contains(cf.as_str()))
                {
                    continue;
                }
                let mut one = one;
                if oc.len() > PASSAGE_CHARS {
                    let a = mt.start().saturating_sub(PASSAGE_CHARS / 3);
                    let mid: String = oc[a..(a + PASSAGE_CHARS).min(oc.len())].iter().collect();
                    one = format!(
                        "{}{}...",
                        if a > 0 { "..." } else { "" },
                        tks_dates::items::py::rstrip(&mid)
                    );
                }
                let def = u8::from(dfn.search(&chars(&one)).is_none());
                let n = sents.len();
                sents.push((def, n, one));
            }
        }
        if !sents.is_empty() {
            sents.sort_dyn();
            let mut seen = BTreeSet::new();
            let mut keep = Vec::new();
            for (_, _, t) in sents {
                if seen.insert(casefold(&t)) {
                    keep.push(t);
                }
                if keep.len() >= PASSAGES_PER_DOC {
                    break;
                }
            }
            out.insert(d.clone(), keep);
        }
    }
    out
}

/// `shlex.quote` (also the provisional page's promote line, R5-3).
#[must_use]
pub fn shq(x: &str) -> String {
    if !x.is_empty()
        && x.chars()
            .all(|c| c.is_ascii_alphanumeric() || "@%+=:,./-_".contains(c))
    {
        return x.to_string();
    }
    format!("'{}'", x.replace('\'', "'\"'\"'"))
}

/// The entity id a new entity of `name` gets (lower-case words joined by `-`).
#[must_use]
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in casefold(name).chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c);
        } else {
            dash = true;
        }
    }
    if out.is_empty() { "concept".into() } else { out }
}

fn size(v: &Obj) -> usize {
    tks_core::pyval::py_json_dumps(&Value::Object(v.clone())).len()
}

/// `surface_page(store, surface, as_of, include_unconfirmed, limits, compact, resolution)`.
pub fn surface_page(
    rt: &Retriever<'_>,
    surface: &str,
    as_of: Option<&str>,
    include_unconfirmed: bool,
    limits: Option<&Obj>,
    compact: bool,
    resolution: Option<&Value>,
) -> R<Value> {
    surface_page_forms(
        rt,
        surface,
        &[],
        as_of,
        include_unconfirmed,
        limits,
        compact,
        resolution,
    )
}

/// [`surface_page`] of a phrase that has other forms of the same thing (WP3-2: the aliases of a provisional entity): a row or passage
/// that names any of `forms` is found as if it named `surface` (a literal match, not a variant).
#[allow(clippy::too_many_lines, clippy::too_many_arguments)] // one function in the reference
pub fn surface_page_forms(
    rt: &Retriever<'_>,
    surface: &str,
    forms: &[String],
    as_of: Option<&str>,
    include_unconfirmed: bool,
    limits: Option<&Obj>,
    compact: bool,
    resolution: Option<&Value>,
) -> R<Value> {
    let mut n_docs: usize = 20;
    let mut per0: usize = 5;
    let mut per_given = false;
    for (k, v) in limits.into_iter().flatten() {
        if !truthy(v) {
            continue;
        }
        let n = v.as_u64().and_then(|x| usize::try_from(x).ok());
        match (k.as_str(), n) {
            ("documents", Some(n)) => n_docs = n,
            ("rows_per_doc", Some(n)) => {
                per0 = n;
                per_given = true;
            }
            _ => {}
        }
    }
    let empty = Value::Object(Obj::new());
    let res = resolution.unwrap_or(&empty);
    let cands: Vec<Value> = res
        .get("candidates")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let midx = if rt.catalog.docs_dir().is_some() {
        Some(crate::mention::build(rt))
    } else {
        None
    };
    let mut variants: Vec<Obj> = Vec::new();
    for c in &cands {
        if c.get("how").and_then(Value::as_str) == Some("likely_variant") {
            let e = c["entity_id"].as_str().unwrap_or("");
            let form = rt.names.get(e).cloned().unwrap_or_else(|| e.to_string());
            variants.push(json_obj(
                json!({"form": form, "entity_id": e, "how": c["how"], "reasons": []}),
            ));
        }
    }
    let mut seen_v: BTreeSet<String> = variants
        .iter()
        .filter_map(|v| gs(v, "entity_id").map(str::to_string))
        .collect();
    for c in transcript_variants(rt, surface, midx.as_deref()) {
        let e = gs(&c, "entity_id").unwrap_or("").to_string();
        if seen_v.insert(e.clone()) {
            variants.push(json_obj(
                json!({"form": c["form"], "entity_id": e, "how": "likely_variant", "reasons": c["reasons"]}),
            ));
        }
    }
    let mut phrases: Vec<(Option<String>, Vec<String>)> = vec![(None, stems(surface))];
    phrases.extend(forms.iter().map(|f| (None, stems(f))));
    for v in &variants {
        let f = gs(v, "form").unwrap_or("").to_string();
        phrases.push((Some(f.clone()), stems(&f)));
    }
    phrases.retain(|(_, p)| !p.is_empty());
    let idx = rt.search_index()?;
    let mut order: Vec<usize> = Vec::new();
    let mut hits: BTreeMap<usize, Hit> = BTreeMap::new();
    for (label, ph) in &phrases {
        let set: BTreeSet<&String> = ph.iter().collect();
        let mut ids: Option<BTreeSet<usize>> = None;
        for t in &set {
            let got: BTreeSet<usize> = idx.corpus().posting(t).iter().copied().collect();
            ids = Some(match ids {
                None => got,
                Some(x) => x.intersection(&got).copied().collect(),
            });
        }
        for i in ids.unwrap_or_default() {
            let row = idx.row(i);
            if row.kind == "document" || hits.get(&i).is_some_and(|h| h.variant.is_none()) {
                continue;
            }
            if !include_unconfirmed && idx.row_confirmed(rt, row) != Some(true) {
                continue;
            }
            // WP3-1: `as_of` bounds what was known: a record by its document's observation (its `date` is the day of its message,
            // which may be earlier than the document that reports it), every other row by its date
            let known_on = if row.kind == "commitment" {
                row.src
                    .get()
                    .and_then(|r| r.get("observed_at"))
                    .and_then(Value::as_str)
                    .map(|d| d.chars().take(10).collect::<String>())
                    .or_else(|| row.date.clone())
            } else {
                row.date.clone()
            };
            if as_of.is_some_and(|a| known_on.as_deref().unwrap_or("") > a) {
                continue;
            }
            let about = row.kind != "commitment" && phrase_in(&stems(&row.summary), ph);
            let mut quotes: Vec<Option<String>> = vec![row.quote.clone(), Some(row.text.clone())];
            if row.kind != "commitment"
                && let Some(src) = row.src.get()
            {
                quotes.extend(quotes_of(src).into_iter().map(Some));
            }
            let said = quotes
                .into_iter()
                .flatten()
                .find(|t| !t.is_empty() && phrase_in(&stems(t), ph));
            if !about && said.is_none() {
                continue;
            }
            let mut score = 0.0;
            for t in &set {
                score += idx.corpus().part_at(i, t).map_err(Error::from)?;
            }
            if !hits.contains_key(&i) {
                order.push(i);
            }
            hits.insert(
                i,
                Hit {
                    variant: label.clone(),
                    score,
                    about,
                    quote: said,
                },
            );
        }
    }
    let mut doc_order: Vec<String> = Vec::new();
    let mut by_doc: BTreeMap<String, Vec<DocHit>> = BTreeMap::new();
    for &i in &order {
        let h = &hits[&i];
        let row = idx.row(i);
        let dated = matches!(row.predicate.as_deref(), Some("status" | "target_date"))
            || matches!(row.record_kind.as_deref(), Some("decision" | "milestone"));
        let rank = if h.about {
            u8::from(!dated)
        } else if dated {
            2
        } else {
            3
        };
        if !by_doc.contains_key(&row.doc) {
            doc_order.push(row.doc.clone());
        }
        by_doc.entry(row.doc.clone()).or_default().push((
            h.variant.is_some(),
            rank,
            -h.score,
            row.id.clone(),
            i,
        ));
    }
    let literal_docs: BTreeSet<String> = by_doc
        .iter()
        .filter(|(_, xs)| xs.iter().any(|x| !x.0))
        .map(|(d, _)| d.clone())
        .collect();
    let mut docs: Vec<Obj> = Vec::new();
    for d in &doc_order {
        let mut xs = by_doc[d].clone();
        xs.sort_by_dyn(|a, b| {
            a.0.cmp(&b.0)
                .then(a.1.cmp(&b.1))
                .then(a.2.total_cmp(&b.2))
                .then_with(|| a.3.cmp(&b.3))
        });
        let it = rt.catalog.item(d, false);
        let rws: Vec<Value> = xs
            .iter()
            .map(|x| Value::Object(surface_row(rt, idx, idx.row(x.4), &hits[&x.4])))
            .collect();
        docs.push(json_obj(
            json!({"doc_id": d, "date": it["date"], "title": it["title"], "kind": it["kind"],
            "possible_hr": it["possible_hr"].as_bool().unwrap_or(false), "matches": xs.len(), "rows": rws}),
        ));
    }
    let quoted: BTreeSet<String> = docs
        .iter()
        .flat_map(|d| d["rows"].as_array().cloned().unwrap_or_default())
        .map(|x| casefold(&join_ws(x.get("quote").and_then(Value::as_str).unwrap_or(""))))
        .collect();
    let mut text_docs: BTreeSet<String> = BTreeSet::new();
    let mut found = passages(rt, surface, &quoted);
    for f in forms {
        for (d, sents) in passages(rt, f, &quoted) {
            let ss = found.entry(d).or_default();
            for t in sents {
                if !ss.contains(&t) {
                    ss.push(t);
                }
            }
        }
    }
    for (d, sents) in found {
        if as_of.is_some_and(|a| rt.catalog.item(&d, false)["date"].as_str().unwrap_or("") > a) {
            continue;
        }
        text_docs.insert(d.clone());
        let pos = if let Some(p) = docs.iter().position(|e| gs(e, "doc_id") == Some(&d)) {
            p
        } else {
            let it = rt.catalog.item(&d, false);
            docs.push(json_obj(
                json!({"doc_id": d, "date": it["date"], "title": it["title"], "kind": it["kind"],
                "possible_hr": it["possible_hr"].as_bool().unwrap_or(false), "matches": 0, "rows": []}),
            ));
            docs.len() - 1
        };
        docs[pos].insert("passages".into(), json!(sents));
    }
    if docs.is_empty() && variants.is_empty() && cands.is_empty() {
        let mut det = res.as_object().cloned().unwrap_or_default();
        det.insert("surface".into(), json!(surface));
        let st = res
            .get("status")
            .filter(|v| truthy(v))
            .cloned()
            .unwrap_or(json!("unresolved"));
        det.insert("status".into(), st);
        det.insert("candidates".into(), json!([]));
        return Err(not_found(surface, Value::Object(det)));
    }
    docs.sort_by_dyn(|a, b| {
        neg(gs(a, "date").unwrap_or(""))
            .cmp(&neg(gs(b, "date").unwrap_or("")))
            .then_with(|| gs(a, "doc_id").cmp(&gs(b, "doc_id")))
    });
    let status = res
        .get("status")
        .filter(|v| truthy(v))
        .cloned()
        .unwrap_or(json!("unresolved"));
    let mut out = Obj::new();
    out.insert("page".into(), json!("surface"));
    out.insert("surface".into(), json!(surface));
    out.insert("entity".into(), Value::Null);
    out.insert(
        "resolution".into(),
        json!({"surface": surface, "status": status, "how": null}),
    );
    out.insert(
        "variants".into(),
        Value::Array(variants.iter().cloned().map(Value::Object).collect()),
    );
    out.insert(
        "candidates".into(),
        Value::Array(
            cands
                .iter()
                .filter(|c| c.get("how").and_then(Value::as_str) != Some("likely_variant"))
                .take(10)
                .cloned()
                .collect(),
        ),
    );
    out.insert("documents".into(), Value::Null);
    out.insert(
        "counts".into(),
        json!({"documents": docs.len(), "documents_literal": literal_docs.len(), "documents_text": text_docs.len(), "rows": hits.len(),
               "rows_literal": hits.values().filter(|h| h.variant.is_none()).count()}),
    );
    let name = tks_dates::items::py::strip(surface).to_string();
    let named: BTreeSet<&String> = literal_docs.iter().chain(text_docs.iter()).collect();
    if variants.len() == 1 {
        let v = &variants[0];
        let e = gs(v, "entity_id").unwrap_or("");
        let form = gs(v, "form").unwrap_or("");
        let pr = tks_core::pyval::py_repr_str;
        out.insert(
            "suggest".into(),
            json!({"operation": "poc.resolve_clarification", "args": {"surface": name, "action": format!("alias:{e}")},
                   "cli": format!("tks clarify resolve {} alias {e}", shq(&name)),
                   "why": format!("{} is likely a variant of {}; alias it if it is the same thing", pr(&name), pr(form))}),
        );
    } else if variants.is_empty() && named.len() >= CONCEPT_MIN_DOCS {
        let sl = slug(&name);
        out.insert(
            "suggest".into(),
            json!({"operation": "poc.resolve_clarification", "args": {"surface": name, "action": format!("new:Concept:{sl}")},
                   "cli": format!("tks clarify resolve {} new Concept {sl}", shq(&name)),
                   "why": format!("make this a Concept: named in {} documents and no entity has this name", named.len())}),
        );
    }
    let mut per = if per_given {
        per0
    } else {
        per0.max(20.min(40 / docs.len().min(n_docs).max(1)))
    };
    let budget = if limits.is_none_or(serde_json::Map::is_empty) {
        Some(PAGE_BYTES)
    } else {
        limits
            .and_then(|l| l.get("bytes"))
            .and_then(Value::as_u64)
            .filter(|b| *b > 0)
            .and_then(|b| usize::try_from(b).ok())
    };
    let mut cut: Vec<String> = Vec::new();
    let fill = |out: &mut Obj, n_docs: usize, per: usize| {
        let v: Vec<Value> = docs
            .iter()
            .take(n_docs)
            .map(|d| {
                let mut d = d.clone();
                if let Some(Value::Array(r)) = d.get_mut("rows") {
                    r.truncate(per);
                }
                Value::Object(d)
            })
            .collect();
        out.insert("documents".into(), Value::Array(v));
    };
    fill(&mut out, n_docs, per);
    while let Some(b) = budget {
        if size(&out) <= b.saturating_sub(400) || !(per > 1 || n_docs > 5) {
            break;
        }
        if per > 2 {
            per -= 1;
            cut.push(format!("rows_per_doc={per}"));
        } else if n_docs > 5 {
            n_docs = 5.max(n_docs / 2);
            cut.push(format!("documents={n_docs}"));
        } else {
            per -= 1;
            cut.push(format!("rows_per_doc={per}"));
        }
        fill(&mut out, n_docs, per);
    }
    let mut truncated: Vec<&str> = Vec::new();
    if docs.len() > n_docs {
        truncated.push("documents");
    }
    if docs
        .iter()
        .take(n_docs)
        .any(|d| d["rows"].as_array().map_or(0, Vec::len) > per)
    {
        truncated.push("rows");
    }
    out.insert("truncated".into(), json!(truncated));
    if !cut.is_empty() {
        out.insert("budget".into(), json!({"bytes": budget, "cut": cut}));
    }
    if let Some(a) = as_of {
        out.insert("as_of".into(), json!(a));
    }
    let mut v = Value::Object(out);
    if compact {
        compact_tree(&mut v);
    }
    Ok(v)
}

fn json_obj(v: Value) -> Obj {
    match v {
        Value::Object(m) => m,
        _ => Obj::new(),
    }
}
