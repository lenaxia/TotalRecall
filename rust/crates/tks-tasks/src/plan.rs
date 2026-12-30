//! `tks.passes.plan_doc` / `pick_docs`: what a document costs in prompts (chunk counts and prompt sizes). Read-only: nothing is stored,
//! no model is called. Sizes are characters (code points) of the real prompts with an empty rolling state, in full and in compact mode.

use crate::config::{PassConfig, estimated_tokens};
use crate::guide;
use crate::prompt::{build_pass1_prompt, build_pass2_prompt, build_pass3_prompt, chunk_block, pass3_info};
use crate::prompt_compact::build_compact;
use crate::session::{Env, Result, Session, Step};
use serde_json::{Map, Value, json};
use tks_core::SortDyn;
use tks_store::Store;
use tks_workspace::Workspace;

fn clen(s: &str) -> i64 {
    i64::try_from(s.chars().count()).unwrap_or(i64::MAX)
}

fn min_max(v: &[i64]) -> (i64, i64) {
    (
        v.iter().copied().min().unwrap_or(0),
        v.iter().copied().max().unwrap_or(0),
    )
}

/// `passes_compact.overhead(prompt, sess, step)`: the characters of a compact prompt that are not chunk material.
fn overhead(prompt: &str, sess: &Session<'_>, step: &Step) -> Result<i64> {
    let chunk = sess.chunk(step.chunk.as_deref().unwrap_or_default())?;
    let info = (step.stage == "pass3").then(|| pass3_info(sess, &chunk, true));
    let mut block = chunk_block(sess, &chunk, info.as_ref())?;
    if let Some(i) = info.as_ref().filter(|i| !i.listing.is_empty()) {
        block = format!("{}\n{block}", i.listing);
    }
    Ok(clen(prompt) - clen(&block))
}

/// `plan_doc(env, doc_id, cfg, store)`.
#[allow(clippy::too_many_lines)] // one report, in the reference's order
pub fn plan_doc(ws: &Workspace, doc_id: &str, cfg: &PassConfig, store: &dyn Store) -> Result<Value> {
    let (meta, text) = Env { ws }.doc(doc_id)?;
    let base = ws.passes_base();
    let sess = Session::new(
        doc_id,
        meta.clone(),
        text.clone(),
        store,
        &base,
        cfg.clone(),
        false,
    )
    .with_corpus_dir(&ws.corpus_dir);
    let ch = sess.chunking()?;
    let p1_prompt = build_pass1_prompt(&sess)?;
    let fake_p1 = json!({"category": "x", "category_type": "other", "purpose": "x", "topics": [], "expected_item_kinds": [], "reading_notes": ""});
    let (terms, records) = (Map::new(), Vec::<Value>::new());
    let (mut sizes2, mut sizes3) = (Vec::new(), Vec::new());
    for c in &ch.chunks {
        sizes2.push(clen(&build_pass2_prompt(&sess, c, &fake_p1, &terms, &records)?.0));
        sizes3.push(clen(&build_pass3_prompt(&sess, c, &fake_p1, &terms, &records)?.0));
    }
    let rolling_max = cfg.rolling_terms_cap * 130 + cfg.rolling_records_chars;
    // compact mode: guide once + compact steps (empty rolling state, and an upper bound with a full overhead budget)
    let compact_cfg = PassConfig {
        compact: 1,
        ..cfg.clone()
    };
    let cs = Session::new(doc_id, meta, text, store, &base, compact_cfg.clone(), false)
        .with_corpus_dir(&ws.corpus_dir);
    let guide_chars = clen(&guide::build_guide(&guide::digest_rules(&ws.corpus_dir), None));
    let n = ch.chunks.len();
    let c1 = clen(&build_compact(&cs, &Step::probe_at("pass1", None, 1, 1), None, &terms, &records)?.0);
    let (mut c2, mut c3, mut up2, mut up3, mut ov2) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (i, c) in ch.chunks.iter().enumerate() {
        for stage in ["pass2", "pass3"] {
            let step = Step::probe_at(stage, Some(&c.id), i + 1, n);
            let pr = build_compact(&cs, &step, Some(&fake_p1), &terms, &records)?.0;
            let ov = overhead(&pr, &cs, &step)?;
            let (lst, ups) = if stage == "pass2" {
                (&mut c2, &mut up2)
            } else {
                (&mut c3, &mut up3)
            };
            lst.push(clen(&pr));
            ups.push(clen(&pr) - ov + ov.max(compact_cfg.compact_budget_chars));
            if stage == "pass2" {
                ov2.push(ov);
            }
        }
    }
    let max_chunk_chars = ch.value.get("chunks").and_then(Value::as_array).map_or(0, |a| {
        a.iter()
            .filter_map(|c| c.get("chars").and_then(Value::as_i64))
            .max()
            .unwrap_or(0)
    });
    let (min2, max2) = min_max(&sizes2);
    let (min3, max3) = min_max(&sizes3);
    let (cmin2, cmax2) = min_max(&c2);
    let (cmin3, cmax3) = min_max(&c3);
    let worst = max2 + rolling_max;
    let calls = 1
        + 2 * i64::try_from(n).unwrap_or(0)
        + if cfg.relations != 0 {
            i64::try_from(n).unwrap_or(0)
        } else {
            0
        };
    Ok(json!({
        "doc": doc_id, "chars": sess.n_chars(), "chunks": n, "kinds": ch.value["stats"]["kinds"].clone(),
        "max_chunk_chars": max_chunk_chars,
        "pass1_prompt_chars": clen(&p1_prompt), "pass2_prompt_chars": {"min": min2, "max": max2},
        "pass3_prompt_chars": {"min": min3, "max": max3},
        "pass2_worst_case_chars": worst,
        "worst_case_tokens": estimated_tokens(usize::try_from(worst).unwrap_or(0)),
        "llm_calls": calls,
        "full_total_chars": clen(&p1_prompt) + sizes2.iter().sum::<i64>() + sizes3.iter().sum::<i64>(),
        "compact": {
            "guide_chars": guide_chars, "pass1_chars": c1,
            "pass2_chars": {"min": cmin2, "max": cmax2}, "pass3_chars": {"min": cmin3, "max": cmax3},
            "pass2_overhead_max": ov2.iter().copied().max().unwrap_or(0),
            "read_total_empty_state": guide_chars + c1 + c2.iter().sum::<i64>() + c3.iter().sum::<i64>(),
            "read_total_upper_bound": guide_chars + c1 + up2.iter().sum::<i64>() + up3.iter().sum::<i64>(),
            "steps": calls,
        },
    }))
}

/// `pick_docs(env, n)`: N documents spread over the size distribution (largest, then evenly down to the smallest).
pub fn pick_docs(ws: &Workspace, n: i64) -> Result<Vec<String>> {
    let env = Env { ws };
    let man = env.manifest()?;
    let mut sizes: Vec<(usize, String)> = Vec::new();
    for (d, m) in &man {
        let text = tks_engine::extract::doc_text(ws, m)?;
        sizes.push((text.chars().count(), d.clone()));
    }
    sizes.sort_dyn();
    sizes.reverse();
    let len = i64::try_from(sizes.len()).unwrap_or(0);
    if n >= len {
        return Ok(sizes.into_iter().map(|(_, d)| d).collect());
    }
    let idx: Vec<usize> = if n > 1 {
        let mut v: Vec<usize> = (0..n).map(|i| round_div(i * (len - 1), n - 1)).collect();
        v.sort_unstable();
        v.dedup();
        v
    } else {
        vec![0]
    };
    Ok(idx
        .into_iter()
        .filter_map(|i| sizes.get(i).map(|(_, d)| d.clone()))
        .collect())
}

/// Python's `round(num / den)` for non-negative integers: halves go to the even integer.
fn round_div(num: i64, den: i64) -> usize {
    let (q, r) = (num / den, num % den);
    let up = 2 * r > den || (2 * r == den && q % 2 == 1);
    usize::try_from(q + i64::from(up)).unwrap_or(0)
}
