//! The pass state of a revision (`passes/<doc>/r<N>/`): the plan of the diff, `seed_state`, the reuse files and the relations helpers.

use super::diff::{ChunkSpan, Diff, chunk_keys, diff_chunks, map_offset};
use super::docs::state_dir;
use super::statejson::{obj_of, read_json, write_json};
use super::{Result, STAGES};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use tks_chunker::{ChunkConfig, Plan, chunk_document};
use tks_core::CollectBTree;
use tks_core::SortDyn;
use tks_store::sha256_hex;
use tks_workspace::Workspace;

/// The state directory of a revision under the document's directory `passes/<doc>/`.
#[must_use]
pub fn dir_of(doc_dir: &Path, revision: i64) -> PathBuf {
    if revision <= 1 {
        doc_dir.to_path_buf()
    } else {
        doc_dir.join(format!("r{revision}"))
    }
}

/// `{chunk id: (from_revision, from_chunk)}` of the chunks of this revision whose answers were copied (unchanged chunks); empty for revision 1.
#[must_use]
pub fn reused_chunks(doc_dir: &Path, revision: i64) -> BTreeMap<String, (Option<i64>, Option<String>)> {
    let mut out = BTreeMap::new();
    if revision <= 1 {
        return out;
    }
    let r = obj_of(read_json(&dir_of(doc_dir, revision).join("reuse.json")));
    if let Some(Value::Object(chunks)) = r.get("chunks") {
        for (cid, v) in chunks {
            if v.get("change").and_then(Value::as_str) == Some("unchanged") {
                out.insert(
                    cid.clone(),
                    (
                        v.get("from_revision").and_then(Value::as_i64),
                        v.get("from_chunk").and_then(Value::as_str).map(str::to_string),
                    ),
                );
            }
        }
    }
    out
}

/// Chunk ids of a new revision that REUSE answers of the previous revision but get no relations answer with them
/// (`docs/DOCUMENT_REVISIONS.md` 4b): an unchanged chunk whose source chunk has no answer and either the previous revision never had relations
/// steps (`old_started` false) or the source chunk was itself missing there.
#[must_use]
pub fn relations_missing_reused(
    mapping: &BTreeMap<String, super::MapEntry>,
    old_started: bool,
    old_answered: &[String],
    old_missing: &[String],
) -> Vec<String> {
    let answered: BTreeSet<&str> = old_answered.iter().map(String::as_str).collect();
    let missing: BTreeSet<&str> = old_missing.iter().map(String::as_str).collect();
    let mut out = Vec::new();
    for (cid, m) in mapping {
        let Some(src) = m.from_chunk.as_deref() else {
            continue;
        };
        if m.change != "unchanged" || answered.contains(src) {
            continue;
        }
        if !old_started || missing.contains(src) {
            out.push(cid.clone());
        }
    }
    out
}

/// The chunk ids that get a relations step: every chunk, except (revision >= 2, switch 1) the reused chunks listed in `missing` that have no
/// answer. Switch 2 (every document, old ones too) asks for every chunk.
#[must_use]
pub fn relations_chunk_ids(
    ids: &[String],
    revision: i64,
    mode: i64,
    missing: &[String],
    answered: &[String],
) -> Vec<String> {
    if revision < 2 || mode >= 2 || missing.is_empty() {
        return ids.to_vec();
    }
    let skip: BTreeSet<&str> = {
        let ans: BTreeSet<&str> = answered.iter().map(String::as_str).collect();
        missing
            .iter()
            .map(String::as_str)
            .filter(|c| !ans.contains(c))
            .collect()
    };
    ids.iter()
        .filter(|c| !skip.contains(c.as_str()))
        .cloned()
        .collect()
}

/// The saved `chunks.json` of a revision (the adopted chunking its answers are keyed by) and `true`, else a fresh deterministic chunking
/// of `text` and `false` (no state to reuse).
pub(crate) fn old_chunks_of(
    ws: &Workspace,
    doc_id: &str,
    revision: i64,
    text: &str,
    cfg: &ChunkConfig,
) -> (Value, bool) {
    if let Some(saved) = read_json(&state_dir(ws, doc_id, revision).join("chunks.json"))
        && saved
            .get("chunks")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
    {
        return (saved, true);
    }
    (plan_value(&chunk_document(text, cfg, &[])), false)
}

fn plan_value(plan: &Plan) -> Value {
    serde_json::to_value(plan).unwrap_or(Value::Null)
}

/// The chunk diff of revision `old_rev` -> `old_rev + 1` without writing anything.
pub(crate) struct PlanDiff {
    pub old: Value,
    pub new_chunking: Plan,
    pub diff: Diff,
    pub from_state: bool,
    pub new_keys: Vec<super::ChunkKey>,
}

pub(crate) fn plan_diff(
    ws: &Workspace,
    doc_id: &str,
    old_rev: i64,
    old_text: &str,
    new_text: &str,
    cfg: &ChunkConfig,
) -> PlanDiff {
    let (old_ck, from_state) = old_chunks_of(ws, doc_id, old_rev, old_text, cfg);
    let mut forced: BTreeSet<i64> = BTreeSet::new();
    if let Some(offs) = old_ck.get("adopted_breaks").and_then(Value::as_array) {
        for off in offs {
            if let Some(o) = off.as_i64().filter(|_| !off.is_boolean())
                && let Some(m) = map_offset(old_text, new_text, o)
            {
                forced.insert(m);
            }
        }
    }
    let forced: Vec<i64> = forced.into_iter().collect();
    let new_ck = chunk_document(new_text, cfg, &forced);
    let old_spans: Vec<ChunkSpan> = old_ck
        .get("chunks")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(ChunkSpan::from_value).collect())
        .unwrap_or_default();
    let new_spans: Vec<ChunkSpan> = new_ck.chunks.iter().map(ChunkSpan::from_chunk).collect();
    let ok = chunk_keys(old_text, &old_spans);
    let nk = chunk_keys(new_text, &new_spans);
    PlanDiff {
        diff: diff_chunks(&ok, &nk),
        old: old_ck,
        new_chunking: new_ck,
        from_state,
        new_keys: nk,
    }
}

fn us(v: Option<&Value>) -> i64 {
    v.and_then(Value::as_i64).unwrap_or(0)
}

/// Pass 1 of the new revision: the topics of the old one re-mapped to the new chunk ids by span overlap (a new chunk joins the topic of the
/// nearest preceding chunk).
fn remap_topics(
    p1: &Value,
    old_text: &str,
    new_text: &str,
    new_chunks: &[Value],
    mapping: &BTreeMap<String, super::MapEntry>,
) -> Value {
    let mut p1 = p1.clone();
    let prev_by_from: BTreeMap<&str, &str> = mapping
        .iter()
        .filter_map(|(cid, v)| v.from_chunk.as_deref().map(|f| (f, cid.as_str())))
        .collect_btree();
    let mut covered: BTreeSet<String> = BTreeSet::new();
    if let Some(topics) = p1.get_mut("topics").and_then(Value::as_array_mut) {
        for t in topics.iter_mut() {
            let Some(tm) = t.as_object_mut() else { continue };
            let mut spans: Vec<(i64, i64)> = Vec::new();
            if let Some(sp) = tm.get("spans").and_then(Value::as_array) {
                for ab in sp {
                    let (a, b) = (us(ab.get(0)), us(ab.get(1)));
                    let ma = map_offset(old_text, new_text, a);
                    let mb = map_offset(old_text, new_text, a.max(b - 1));
                    if let (Some(ma), Some(mb)) = (ma, mb) {
                        spans.push((ma, mb + 1));
                    }
                }
            }
            let mut ids: BTreeSet<String> = BTreeSet::new();
            for c in new_chunks {
                let (cs, ce) = (us(c.get("own_start")), us(c.get("end")));
                if spans.iter().any(|&(a, b)| cs < b && a < ce)
                    && let Some(id) = c.get("id").and_then(Value::as_str)
                {
                    ids.insert(id.to_string());
                }
            }
            if ids.is_empty()
                && let Some(old_chunks) = tm.get("chunks").and_then(Value::as_array)
            {
                for c in old_chunks.iter().filter_map(Value::as_str) {
                    if let Some(n) = prev_by_from.get(c) {
                        ids.insert((*n).to_string());
                    }
                }
            }
            covered.extend(ids.iter().cloned());
            tm.insert(
                "chunks".into(),
                Value::Array(ids.into_iter().map(Value::String).collect()),
            );
            tm.insert(
                "spans".into(),
                Value::Array(spans.into_iter().map(|(a, b)| json!([a, b])).collect()),
            );
        }
        if !topics.is_empty() {
            for c in new_chunks {
                let Some(cid) = c.get("id").and_then(Value::as_str) else {
                    continue;
                };
                if covered.contains(cid) {
                    continue;
                }
                // `prior = [t for t in topics if t["chunks"] and min(t["chunks"]) < c["id"]]`; target = the last one, else the first topic
                let prior = topics
                    .iter()
                    .rposition(|t| {
                        t.get("chunks").and_then(Value::as_array).is_some_and(|a| {
                            a.iter().filter_map(Value::as_str).min().is_some_and(|m| m < cid)
                        })
                    })
                    .unwrap_or(0);
                if let Some(tgt) = topics[prior].as_object_mut() {
                    let mut set: BTreeSet<String> = tgt
                        .get("chunks")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                        .unwrap_or_default();
                    set.insert(cid.to_string());
                    tgt.insert(
                        "chunks".into(),
                        Value::Array(set.into_iter().map(Value::String).collect()),
                    );
                    let mut spans = tgt
                        .get("spans")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    spans.push(json!([us(c.get("own_start")), us(c.get("end"))]));
                    tgt.insert("spans".into(), Value::Array(spans));
                }
            }
        }
    }
    p1
}

/// What [`seed_state`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Seeded {
    pub seeded: bool,
    pub existing: bool,
    pub answers_copied: usize,
    pub relations_missing_reused: usize,
    /// XF-6: the first reader is asked again for the new text
    pub recategorize: bool,
}

fn stems_of(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(std::result::Result::ok)
                .filter_map(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    n.strip_suffix(".json").map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_dyn();
    out
}

/// Write `passes/<doc>/r<new_rev>/`: the chunking of the new text, pass 1 (reused), the answers of every unchanged chunk (copied under the
/// new chunk id with `reused_from_*`) and `reuse.json`. A no-op when the old revision has no state. Idempotent: an existing directory that
/// already holds this text and a pass 1 is left alone.
#[allow(clippy::too_many_lines, clippy::too_many_arguments)] // the seeding of one directory, step by step as `seed_state` of the reference
pub(crate) fn seed_state(
    ws: &Workspace,
    doc_id: &str,
    old_rev: i64,
    new_rev: i64,
    old_text: &str,
    new_text: &str,
    plan: &PlanDiff,
    recategorize_revisions: bool,
) -> Result<Seeded> {
    let (old_dir, new_dir) = (state_dir(ws, doc_id, old_rev), state_dir(ws, doc_id, new_rev));
    let p1 = read_json(&old_dir.join("pass1.json")).filter(tks_core::pyval::truthy);
    let Some(p1) = p1.filter(|_| plan.from_state) else {
        return Ok(Seeded::default());
    };
    let mapping = &plan.diff.map;
    let sha = sha256_hex(new_text.as_bytes())[..16].to_string();
    if let Some(existing) = read_json(&new_dir.join("chunks.json")).filter(tks_core::pyval::truthy)
        && existing.get("text_sha").and_then(Value::as_str) == Some(sha.as_str())
        && (new_dir.join("pass1.json").exists() || new_dir.join(super::REUSED_PASS1).exists())
    {
        return Ok(Seeded {
            existing: true,
            ..Seeded::default()
        });
    }
    if new_dir.exists() {
        std::fs::remove_dir_all(&new_dir)
            .map_err(|e| super::internal(format!("cannot clear a state directory: {}", e.kind())))?;
    }
    let cfg_dict = plan
        .old
        .get("config")
        .filter(|v| tks_core::pyval::truthy(v))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let mut ck = plan_value(&plan.new_chunking);
    if let Some(m) = ck.as_object_mut() {
        m.insert("doc_id".into(), json!(doc_id));
        m.insert("text_sha".into(), json!(sha));
        m.insert("config".into(), cfg_dict);
        m.insert("adoption".into(), json!("done"));
    }
    write_json(&new_dir.join("chunks.json"), &ck)?;
    let new_chunks: Vec<Value> = ck
        .get("chunks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut p1n = remap_topics(&p1, old_text, new_text, &new_chunks, mapping);
    if let Some(m) = p1n.as_object_mut() {
        m.insert("reused_from_revision".into(), json!(old_rev));
    }
    // XF-6: a revision with a new or changed chunk asks the first reader again; the previous pass 1 is kept as provenance
    let recat = recategorize_revisions && mapping.values().any(|m| m.change != "unchanged");
    write_json(
        &new_dir.join(if recat { super::REUSED_PASS1 } else { "pass1.json" }),
        &p1n,
    )?;
    let mut copied = 0usize;
    for stage in STAGES {
        for (cid, m) in mapping {
            if m.change != "unchanged" {
                continue;
            }
            let Some(from) = m.from_chunk.as_deref() else {
                continue;
            };
            let Some(Value::Object(mut rec)) =
                read_json(&old_dir.join(stage).join(format!("{from}.json"))).filter(tks_core::pyval::truthy)
            else {
                continue;
            };
            rec.insert("chunk".into(), json!(cid));
            rec.insert("reused_from_revision".into(), json!(old_rev));
            rec.insert("reused_from_chunk".into(), json!(from));
            write_json(
                &new_dir.join(stage).join(format!("{cid}.json")),
                &Value::Object(rec),
            )?;
            copied += 1;
        }
    }
    let mut reuse = Map::new();
    for (cid, m) in mapping {
        reuse.insert(
            cid.clone(),
            json!({"change": m.change, "from_revision": if m.from_chunk.is_some() { json!(old_rev) } else { Value::Null }, "from_chunk": m.from_chunk}),
        );
    }
    let old_answered = if old_dir.join("relations").is_dir() {
        stems_of(&old_dir.join("relations"))
    } else {
        Vec::new()
    };
    let old_reuse = obj_of(read_json(&old_dir.join("reuse.json")));
    let old_missing: Vec<String> = old_reuse
        .get("relations_missing_reused")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    let started = p1.get("relations").is_some_and(tks_core::pyval::truthy) || !old_answered.is_empty();
    let miss = relations_missing_reused(mapping, started, &old_answered, &old_missing);
    write_json(
        &new_dir.join("reuse.json"),
        &json!({
            "revision": new_rev,
            "from_revision": old_rev,
            "chunks": Value::Object(reuse),
            "removed": plan.diff.removed,
            "relations_missing_reused": miss,
        }),
    )?;
    Ok(Seeded {
        seeded: true,
        existing: false,
        answers_copied: copied,
        relations_missing_reused: miss.len(),
        recategorize: recat,
    })
}
