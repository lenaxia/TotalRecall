//! The drivers of the sidecar commands (`passes inferowners | statedby | dueresolve | fixowners`): what the rules would do to the
//! reconciled records of ONE document (`owner_infer.analyse_doc`, `stated_by.analyse_doc`, `due_resolve.analyse_doc`,
//! `owner_fix.analyse_doc`), plus the sidecar writers. Nothing is written by the analysis functions.

use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use tks_chunker::{locate, norm_ws};
use tks_engine::registry::StoreRegistry;
use tks_owner_rule::analyse::{ChunkSpan, section_items};
use tks_owner_rule::{fix_key, infer, stated};
use tks_core::pyval::{clip_chars, truthy};
use tks_tasks::Session;
use tks_tasks::json::{read_json, write_json};

/// `passes_config.INFER_SKIP_CATEGORIES` (= `STATED_SKIP_CATEGORIES`).
pub const SKIP_CATEGORIES: [&str; 1] = ["meeting_notes"];

/// `owner_infer._skip_document(sess)`.
#[must_use]
pub fn skip_document(sess: &Session<'_>) -> Option<String> {
    let cat = sess.pass1().and_then(|p| p.get("category_type").and_then(Value::as_str).map(str::to_string))?;
    SKIP_CATEGORIES.contains(&cat.as_str()).then(|| format!("category:{cat}"))
}

/// `owner_infer._span_of(sess, rec)`: where the quote sits (the chunks named in `sources` first, then the whole text).
#[must_use]
pub fn span_of(sess: &Session<'_>, chunks: &[tks_tasks::session::ChunkInfo], rec: &Value) -> Option<(usize, usize)> {
    let q = norm_ws(rec.get("quote").and_then(Value::as_str).unwrap_or(""));
    if q.is_empty() {
        return None;
    }
    let srcs = rec.get("sources").and_then(Value::as_array).cloned().unwrap_or_default();
    for s in &srcs {
        let id = tks_core::pyval::py_str(s);
        let id = id.rsplit_once(':').map_or(id.as_str(), |(_, r)| r).to_string();
        if let Some(c) = chunks.iter().find(|c| c.id == id)
            && let Some(sp) = locate(&sess.text, &q, i64::try_from(c.start).unwrap_or(0)) {
                return Some(sp);
            }
    }
    locate(&sess.text, &q, 0)
}

fn spans(sess: &Session<'_>) -> Vec<ChunkSpan> {
    sess.chunks()
        .unwrap_or_default()
        .iter()
        .map(|c| ChunkSpan { id: c.id.clone(), start: c.start, end: c.end })
        .collect()
}

fn counter(m: &BTreeMap<String, usize>) -> Value {
    Value::Object(m.iter().filter(|(_, v)| **v > 0).map(|(k, v)| (k.clone(), json!(v))).collect())
}

/// `owner_infer._tbd_from_layout(sess, records)`: `{fix_key: item text}` of records with owner null whose item line carries a TBD tail.
fn tbd_from_layout(sess: &Session<'_>, records: &[Value]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let sections = section_items(&sess.text, &spans(sess));
    let mut items = Vec::new();
    for (_, sec) in &sections {
        for it in &sec.items {
            items.push((it.clone(), tks_owner_rule::tokens(&it.text)));
        }
    }
    if items.is_empty() {
        return out;
    }
    for rec in records {
        if tks_owner_rule::shapes::problem(rec, "record").is_some() || rec.get("owner").is_some_and(truthy) {
            continue;
        }
        let quote = norm_ws(rec.get("quote").and_then(Value::as_str).unwrap_or(""));
        let qclean = tks_owner_rule::tokens(&tks_chunker::layouts::strip_tail(&quote));
        let tclean = tks_owner_rule::tokens(rec.get("text").and_then(Value::as_str).unwrap_or(""));
        let qfull = tks_owner_rule::tokens(&quote).join(" ");
        let mut cands: Vec<(&tks_chunker::layouts::TItem, f64)> = Vec::new();
        for (it, itok) in &items {
            if itok.is_empty() {
                continue;
            }
            let contains = qfull.contains(&itok.join(" "));
            let near = tks_owner_rule::overlap(&qclean, itok).max(tks_owner_rule::overlap(&tclean, itok));
            if contains || near >= tks_owner_rule::analyse::NEAR_EXACT {
                cands.push((it, near));
            }
        }
        if cands.len() == 1 && cands[0].1 >= tks_owner_rule::analyse::NEAR_EXACT {
            let it = cands[0].0;
            if it.has_tail && it.owner.as_deref().is_some_and(tks_owner_rule::is_placeholder)
                && let Ok(k) = fix_key(rec) {
                    out.insert(k, clip_chars(&it.text, 100));
                }
        }
    }
    out
}

/// `owner_infer.analyse_doc(sess, records, store)`.
pub fn infer_analyse(sess: &Session<'_>, records: &[Value]) -> Result<Value, tks_core::Fault> {
    use tks_chunker::correspondence::{author_at, correspondence_blocks};
    let reg = StoreRegistry::new(sess.store);
    let chunks = sess.chunks().unwrap_or_default();
    let skip_doc = skip_document(sess);
    let blocks = if skip_doc.is_some() { Vec::new() } else { correspondence_blocks(&sess.text, &sess.meta) };
    let n_blocks = blocks.iter().filter(|b| !b.quoted).count();
    let (mut action, mut inferred, mut tbd, mut due_anchored) = (0usize, 0usize, 0usize, 0usize);
    let mut sk: BTreeMap<String, usize> = BTreeMap::new();
    let (mut fixes, mut samples): (Vec<Value>, Vec<String>) = (Vec::new(), Vec::new());
    let tbd_layout = tbd_from_layout(sess, records);
    let is_kind = |k: &Value| k.as_str().is_some_and(|k| tks_owner_rule::infer::INFER_KINDS.contains(&k));
    for rec in records {
        if tks_owner_rule::shapes::problem(rec, "record").is_some() {
            continue;
        }
        let kind = rec.get("kind").cloned().unwrap_or(Value::Null);
        if is_kind(&kind) {
            action += 1;
        }
        let key = fix_key(rec)?;
        let owner = rec.get("owner").cloned().unwrap_or(Value::Null);
        if owner.as_str().is_some_and(tks_owner_rule::is_placeholder) {
            tbd += 1;
            fixes.push(json!({"key": key, "kind": "tbd", "old_owner": owner, "source": "owner_field"}));
            continue;
        }
        if tbd_layout.contains_key(&key) && is_kind(&kind) {
            tbd += 1;
            fixes.push(json!({"key": key, "kind": "tbd", "old_owner": null, "source": "layout_tail", "item": tbd_layout[&key]}));
            continue;
        }
        let owner_given = truthy(&owner) && owner.as_str().is_none_or(|s| !s.trim().is_empty());
        if blocks.is_empty() && is_kind(&kind) && !owner_given {
            *sk.entry("no_blocks".into()).or_default() += 1;
        }
        let span = if blocks.is_empty() { None } else { span_of(sess, &chunks, rec) };
        if let (false, Some(sp), Some(due_raw)) = (blocks.is_empty(), span, rec.get("due_raw").and_then(Value::as_str))
            && !due_raw.trim().is_empty()
                && let Some(a) = author_at(&blocks, sp.0, Some(sp.1))
                    && let Some(bd) = a.block_date.as_deref().filter(|d| !d.is_empty())
                        && a.confidence >= infer::INFER_MIN_BLOCK_CONFIDENCE
                            && a.author_kind == "person"
                            && tks_dates::resolve_relative(&json!(due_raw), &json!(bd)).ok().flatten().is_some_and(|r| r.end.is_none())
                        {
                            due_anchored += 1;
                            fixes.push(json!({"key": key, "kind": "due_anchor", "due_anchor": bd, "due_raw": due_raw,
                                              "old_due": rec.get("due").cloned().unwrap_or(Value::Null), "header": a.header}));
                        }
        if blocks.is_empty() || !is_kind(&kind) || owner_given {
            continue;
        }
        let quote = rec.get("quote").and_then(Value::as_str).unwrap_or("");
        let d = infer::decide(span, quote, &kind, &owner, &blocks, Some(&reg));
        reg.check().map_err(|e| tks_core::Fault::invalid_value(e.to_string()))?;
        if d["infer"] != json!(true) {
            *sk.entry(d["reason"].as_str().unwrap_or("").to_string()).or_default() += 1;
            continue;
        }
        inferred += 1;
        let item = clip_chars(&norm_ws(quote), 100);
        fixes.push(json!({"key": key, "kind": "infer", "owner": d["author"], "basis": {
            "owner_basis": "correspondence_block_author", "owner_rule": infer::INFER_RULE, "owner_rule_version": infer::INFER_BASIS_VERSION,
            "owner_header": d["header"], "owner_block_date": d["block_date"], "owner_block_style": d["style"],
            "owner_block_confidence": d["confidence"], "owner_wording": d["wording"]}, "item": item}));
        if samples.len() < 3 {
            samples.push(format!("{} <- {}", d["author"].as_str().unwrap_or(""), clip_chars(&norm_ws(quote), 60)));
        }
    }
    Ok(json!({"blocks": n_blocks, "records": records.len(), "action_records": action, "inferred": inferred, "tbd": tbd,
              "due_anchored": due_anchored, "skipped": counter(&sk), "skipped_document": skip_doc, "fixes": fixes, "samples": samples}))
}

/// `stated_by.analyse_doc(sess, records)`.
#[must_use]
pub fn stated_analyse(sess: &Session<'_>, records: &[Value]) -> Value {
    use tks_chunker::correspondence::correspondence_blocks;
    let chunks = sess.chunks().unwrap_or_default();
    let mut skip_doc = skip_document(sess);
    let mut blocks = correspondence_blocks(&sess.text, &sess.meta);
    if skip_doc.is_some() && blocks.iter().any(|b| !b.quoted && b.author.as_ref().is_some_and(|a| !a.is_empty()) && b.author_kind == "person") {
        skip_doc = None; // meeting notes SENT by a person (a message block of their own): that person wrote them (CF-2)
    }
    if skip_doc.is_some() {
        blocks.clear();
    }
    if skip_doc.is_none() && blocks.is_empty() {
        blocks.extend(stated::single_message_block(&sess.text, &sess.meta)); // a single-message mail is one block (CF-2)
    }
    let n_blocks = blocks.iter().filter(|b| !b.quoted).count();
    let (mut stated_n, mut sk, mut fixes) = (0usize, BTreeMap::<String, usize>::new(), Vec::<Value>::new());
    for rec in records {
        if tks_owner_rule::shapes::problem(rec, "record").is_some() {
            continue;
        }
        if blocks.is_empty() {
            *sk.entry("no_blocks".into()).or_default() += 1;
            continue;
        }
        let d = stated::decide(span_of(sess, &chunks, rec), &blocks);
        if d["set"] != json!(true) {
            *sk.entry(d["reason"].as_str().unwrap_or("").to_string()).or_default() += 1;
            continue;
        }
        stated_n += 1;
        let Ok(key) = fix_key(rec) else { continue };
        let item = clip_chars(&norm_ws(rec.get("quote").and_then(Value::as_str).unwrap_or("")), 100);
        fixes.push(json!({"key": key, "kind": "stated_by", "stated_by": d["stated_by"], "stated_at": d["stated_at"], "basis": {
            "stated_by_rule": stated::STATED_RULE, "stated_by_rule_version": stated::STATED_BASIS_VERSION, "stated_by_header": d["header"],
            "stated_by_block_style": d["style"], "stated_by_block_confidence": d["confidence"]}, "item": item}));
    }
    json!({"blocks": n_blocks, "records": records.len(), "stated": stated_n, "skipped": counter(&sk), "skipped_document": skip_doc, "fixes": fixes})
}

/// `due_resolve.analyse_doc(sess, records)` (the document context of the session).
pub fn due_analyse(sess: &Session<'_>, records: &[Value]) -> Result<tks_owner_rule::due_resolve::Analysis, tks_core::Fault> {
    let chunks = sess.chunks().unwrap_or_default();
    let is_meeting = skip_document(sess).is_some();
    let span = |rec: &Value| span_of(sess, &chunks, rec);
    let ctx = tks_owner_rule::due_resolve::DocContext { text: &sess.text, meta: &sess.meta, is_meeting, span_of: &span };
    tks_owner_rule::due_resolve::analyse_doc(&ctx, records)
}

/// `owner_fix.analyse_doc(sess, records, store)`.
pub fn fix_analyse(sess: &Session<'_>, records: &[Value]) -> Result<tks_owner_rule::analyse::Analysis, tks_core::Fault> {
    let reg = StoreRegistry::new(sess.store);
    let r = tks_owner_rule::analyse::analyse_doc(&sess.text, &spans(sess), &sess.meta, records, Some(&reg));
    reg.check().map_err(|e| tks_core::Fault::invalid_value(e.to_string()))?;
    r
}

/// The sidecar writers: `{"doc", "rule", "version", "fixes"}` (indent 1, atomic).
pub fn write_sidecar(sess: &Session<'_>, file: &str, rule: Option<(&str, i64)>, fixes: &[Value]) -> std::io::Result<()> {
    let mut m = Map::new();
    m.insert("doc".into(), json!(sess.doc_id));
    if let Some((r, v)) = rule {
        m.insert("rule".into(), json!(r));
        m.insert("version".into(), json!(v));
    }
    m.insert("fixes".into(), Value::Array(fixes.to_vec()));
    write_json(&sess.p(&[file]), &Value::Object(m), &[]).map_err(|e| std::io::Error::other(e.to_string()))
}

/// `owner_fix.write_sidecar(sess, fixes, replace_kinds)`: entries of the kinds in `replace_kinds` are replaced, the other kinds kept.
pub fn write_owner_fixes(sess: &Session<'_>, fixes: &[Value], replace_kinds: &[&str]) -> std::io::Result<()> {
    let old = read_json(&sess.p(&["owner_fixes.json"])).filter(truthy).unwrap_or_else(|| json!({"fixes": []}));
    let mut keep: Vec<Value> = old
        .get("fixes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|f| !f.get("kind").and_then(Value::as_str).is_some_and(|k| replace_kinds.contains(&k)))
        .cloned()
        .collect();
    keep.extend(fixes.iter().cloned());
    write_sidecar(sess, "owner_fixes.json", None, &keep)
}
