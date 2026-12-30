//! `owner_fix.section_items` and `owner_fix.analyse_doc`: the layout walk of `passes fixowners`. The trailing-metadata lists of a
//! document (`tks_chunker::layouts::parse_trailing_sections`) are compared with the reconciled records whose quote equals or
//! contains an item line; owner and due of a disagreeing record are patched (D68: also the tail shift: a due that sits on a record whose
//! own item has a tail WITHOUT a due and equals ANOTHER item's tail due is cleared). Pure: the chunk spans and the manifest date come
//! in as arguments; the sidecar file is the engine's.

use crate::fix::{due_iso, fix_key, overlap, same_person, unreadable_record};
use crate::tokens;
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use tks_chunker::layouts::{FIX_CONFIDENCE, TSection, parse_trailing_sections, strip_tail};
use tks_core::Fault;
use tks_core::pyval::clip_chars;
use tks_ontology::{EntityRegistry, truthy};
use tks_textnorm::collapse_ws;

/// `owner_fix.NEAR_EXACT`.
pub const NEAR_EXACT: f64 = 0.9;
/// `owner_fix.RULE`.
pub const RULE: &str = "trailing_metadata:tail-at-end-of-line-N-belongs-to-item-N+1";

/// A chunk of the document: id and code point span (`chunks.json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkSpan {
    pub id: String,
    pub start: usize,
    pub end: usize,
}

/// `[(chunk id, TSection)]` for every `trailing_metadata` list of the DOCUMENT with confidence >= `FIX_CONFIDENCE`. The document is
/// parsed as a whole (a header that a chunk boundary cut off from its list must not hide the list); the chunk id is the chunk that
/// contains the first item (the first chunk when none does; `None` without chunks).
#[must_use]
pub fn section_items(text: &str, chunks: &[ChunkSpan]) -> Vec<(Option<String>, TSection)> {
    parse_trailing_sections(text)
        .into_iter()
        .filter(|sec| sec.confidence >= FIX_CONFIDENCE)
        .map(|sec| {
            let cid = chunks
                .iter()
                .find(|c| c.start <= sec.start && sec.start < c.end)
                .or_else(|| chunks.first())
                .map(|c| c.id.clone());
            (cid, sec)
        })
        .collect()
}

/// What [`analyse_doc`] found (nothing is written).
#[derive(Debug, Clone, PartialEq)]
pub struct Analysis {
    pub sections: usize,
    pub items: usize,
    pub mapped: usize,
    pub corrected: usize,
    pub unverified: usize,
    pub fixes: Vec<Value>,
    pub samples: Vec<String>,
}

fn opt_str(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str)
}

fn tokens_of(v: Option<&Value>) -> Vec<String> {
    opt_str(v).map(tokens).unwrap_or_default()
}

fn set_of(t: &[String]) -> BTreeSet<&String> {
    t.iter().collect()
}

/// `owner_fix.analyse_doc(sess, records, store)`: `text`, `chunks` and the manifest `meta` of the session, the reconciled `records`,
/// and the entity registry (`store`) for the owner comparison.
#[allow(clippy::too_many_lines)] // follows `analyse_doc` of the reference step by step
pub fn analyse_doc(
    text: &str,
    chunks: &[ChunkSpan],
    meta: &Value,
    records: &[Value],
    reg: Option<&dyn EntityRegistry>,
) -> Result<Analysis, Fault> {
    let secs = section_items(text, chunks);
    // (section index, item index, chunk id, tokens of the item text)
    let mut items = Vec::new();
    for (si, (cid, sec)) in secs.iter().enumerate() {
        for (ii, it) in sec.items.iter().enumerate() {
            items.push((si, ii, cid.clone(), tokens(&it.text)));
        }
    }
    let mut res = Analysis {
        sections: secs.len(),
        items: items.len(),
        mapped: 0,
        corrected: 0,
        unverified: 0,
        fixes: Vec::new(),
        samples: Vec::new(),
    };
    if items.is_empty() {
        return Ok(res);
    }
    let null = Value::Null;
    let doc_date = if truthy(meta) {
        meta.get("date").unwrap_or(&null)
    } else {
        &null
    };
    let mut mapped_keys: BTreeSet<String> = BTreeSet::new();
    for rec in records {
        if unreadable_record(rec) {
            continue;
        }
        let quote = opt_str(rec.get("quote")).map(collapse_ws).unwrap_or_default();
        let qclean = tokens(&strip_tail(&quote));
        let tclean = tokens_of(rec.get("text"));
        let qfull = tokens(&quote).join(" ");
        let mut cands = Vec::new();
        for (si, ii, cid, itok) in &items {
            if itok.is_empty() {
                continue;
            }
            let joined = itok.join(" ");
            let contains = !joined.is_empty() && qfull.contains(&joined);
            let near = overlap(&qclean, itok).max(overlap(&tclean, itok));
            if contains || near >= NEAR_EXACT {
                cands.push((*si, *ii, cid, itok, near));
            }
        }
        if cands.is_empty() {
            continue;
        }
        let key = fix_key(rec)?;
        mapped_keys.insert(key.clone());
        if cands.len() > 1 {
            continue; // the quote spans several item lines: ambiguous, never touched
        }
        let (si, ii, cid, itok, near) = cands[0];
        if near < NEAR_EXACT {
            continue; // only a long quote that contains the line: no correction
        }
        let sec = &secs[si].1;
        let it = &sec.items[ii];
        let cur_owner = rec.get("owner").cloned().unwrap_or(Value::Null);
        let cur_owner_s = cur_owner.as_str().filter(|s| !s.is_empty());
        let mut patch = Map::new();
        let it_owner = it.owner.as_deref().filter(|o| !o.is_empty());
        if it.has_tail && it_owner.is_some_and(|o| o.to_uppercase() != "TBD") {
            let o = it_owner.unwrap_or("");
            if cur_owner_s.is_none_or(|c| !same_person(c, o, reg)) {
                patch.insert("owner".into(), json!(o));
            }
        } else if it.has_tail
            && it_owner.is_some_and(|o| o.to_uppercase() == "TBD")
            && cur_owner_s.is_some_and(|c| !crate::is_placeholder(c))
        {
            // the item's own label says TBD: the extracted owner came from another item's label
            patch.insert("owner".into(), Value::Null);
            patch.insert("owner_tbd".into(), json!(true));
        } else if let Some(cur) = cur_owner_s {
            res.unverified += 1;
            res.fixes.push(json!({
                "key": key, "chunk": cid, "kind": "unverified", "old_owner": cur,
                "item": clip_chars(&it.text, 100),
                "reason": if it.has_tail { "tail TBD" } else { "no tail reached this item" },
            }));
        }
        let it_due = it.due.as_deref().filter(|d| !d.is_empty());
        let rec_raw = rec.get("due_raw");
        if let (true, Some(due)) = (it.has_tail, it_due) {
            let raw_s = opt_str(rec_raw).filter(|s| !s.is_empty());
            if raw_s.is_none_or(|r| tokens(r) != tokens(due)) {
                patch.insert("due_raw".into(), json!(due));
                let iso = doc_date
                    .as_str()
                    .and_then(|d| due_iso(due, d))
                    .map_or(Value::Null, Value::String);
                patch.insert("due".into(), iso);
                let low = due.to_lowercase();
                patch.insert(
                    "date_direction".into(),
                    json!(if low == "today" || low == "tomorrow" {
                        "future"
                    } else {
                        "unknown"
                    }),
                );
            }
        } else if it.has_tail
            && it_due.is_none()
            && (rec_raw.is_some_and(truthy) || rec.get("due").is_some_and(truthy))
        {
            // the item has a tail WITHOUT a due, and the extracted due_raw is the due of ANOTHER item's tail in the same list and does
            // not occur in this item's own words: the tail shifted onto the wrong record. The due is cleared.
            let raw_t = tokens_of(rec_raw);
            let own = set_of(itok);
            let rt = set_of(&raw_t);
            let shifted = !raw_t.is_empty()
                && !rt.is_subset(&own)
                && sec.items.iter().enumerate().any(|(oi, o)| {
                    oi != ii
                        && o.due
                            .as_deref()
                            .is_some_and(|d| !d.is_empty() && tokens(d) == raw_t)
                });
            if shifted {
                patch.insert("due_raw".into(), Value::Null);
                patch.insert("due".into(), Value::Null);
                patch.insert("date_direction".into(), Value::Null);
            }
        }
        if !patch.is_empty() {
            res.corrected += 1;
            let new_owner = patch.get("owner").unwrap_or(&cur_owner);
            let sample = format!(
                "{} -> {}: {}",
                cur_owner_s.unwrap_or("-"),
                new_owner.as_str().filter(|s| !s.is_empty()).unwrap_or("-"),
                clip_chars(&it.text, 60)
            );
            res.fixes.push(json!({
                "key": key, "chunk": cid, "kind": "layout", "patch": Value::Object(patch),
                "old": {"owner": cur_owner, "due": rec.get("due").cloned().unwrap_or(Value::Null),
                        "due_raw": rec_raw.cloned().unwrap_or(Value::Null)},
                "rule": RULE, "item": clip_chars(&it.text, 100),
                "tail": it.tail_raw, "item_full": it.text,
            }));
            if res.samples.len() < 3 {
                res.samples.push(sample);
            }
        }
    }
    res.mapped = mapped_keys.len();
    Ok(res)
}
