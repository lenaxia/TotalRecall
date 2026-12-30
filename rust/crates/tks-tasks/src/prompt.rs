//! The prompt of a step (`tks/passes.py` `prompt_for` and the full-mode builders, byte for byte).
//!
//! * pass 1: [`build_pass1_prompt`]; passes 2 and 3 (and the independent pass 3): [`contextual`] with its trimming loop
//!   ([`fit`]), the response format, the chunk block (with the layout hints) and the "already extracted" listing;
//! * compact mode, the relations step and the independent compact prompt: [`crate::prompt_compact`].
//!
//! The only inputs are the session (its step files and its glossary), the step and the scope. Nothing here reads the clock, the
//! environment or a random source, so the same state serves the same bytes.

use crate::prompt_compact as pc;
use crate::prompt_text::{
    PASS1_PROMPT, Scoped, TERM_SPEC, clen, fact_head, fill, hints_for_chunk, ps, py_splitlines, record_head,
    render_block, render_records, render_term, select_terms, us,
};
use crate::session::{ChunkInfo, Chunking, Result, Session, Step};
use crate::util::{head_chars, py_strip};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use tks_chunker::{locate, norm_ws};
use tks_core::pyval::{py_str, truthy};
use tks_owner_rule::shapes::{listed, readable};

use crate::config::{CATEGORY_TYPES, ITEM_KINDS};

/// The raw JSON object of the chunk with `id` (the stored plan keeps fields the protocol does not read).
pub(crate) fn chunk_json<'a>(ch: &'a Chunking, id: &str) -> &'a Value {
    ch.value
        .get("chunks")
        .and_then(Value::as_array)
        .and_then(|a| a.iter().find(|c| c.get("id").and_then(Value::as_str) == Some(id)))
        .unwrap_or(&Value::Null)
}

/// What pass 3 shows about the chunk: the records already extracted from it and, for table chunks, the row index.
#[derive(Debug, Clone)]
pub(crate) struct Pass3Info {
    pub listing: String,
    pub block: Option<String>,
}

// ---------------------------------------------------------------------------------------------
// pieces
// ---------------------------------------------------------------------------------------------

/// `passes._summary(p1)` (full mode).
fn summary(p1: &Value) -> String {
    let topics: Vec<String> = p1
        .get("topics")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|t| {
                    let chunks: Vec<String> = t
                        .get("chunks")
                        .and_then(Value::as_array)
                        .map(|c| c.iter().map(py_str).collect())
                        .unwrap_or_default();
                    format!("{} [{}]", ps(t.get("name")), chunks.join(", "))
                })
                .collect()
        })
        .unwrap_or_default();
    let exp: Vec<String> = p1
        .get("expected_item_kinds")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|e| format!("{} {}-{}", ps(e.get("kind")), ps(e.get("min")), ps(e.get("max"))))
                .collect()
        })
        .unwrap_or_default();
    let notes = match p1.get("reading_notes") {
        Some(n) if truthy(n) => py_str(n),
        _ => "(none)".to_string(),
    };
    let topics = topics.join("; ");
    let exp = exp.join(", ");
    format!(
        "- category: {} ({})\n- purpose: {}\n- topics [chunks]: {}\n- expected items (whole document): {}\n- reading notes (from the first reader, verbatim): {notes}",
        ps(p1.get("category")),
        ps(p1.get("category_type")),
        ps(p1.get("purpose")),
        if topics.is_empty() { "(none)" } else { &topics },
        if exp.is_empty() { "(not given)" } else { &exp },
    )
}

/// `passes._chunk_block(sess, chunk, with_rows)`.
pub(crate) fn chunk_block(
    sess: &Session<'_>,
    chunk: &ChunkInfo,
    with_rows: Option<&Pass3Info>,
) -> Result<String> {
    let ch = sess.chunking()?;
    let cj = chunk_json(&ch, &chunk.id);
    let n = ch.chunks.len();
    let idx = ch
        .chunks
        .iter()
        .position(|c| c.id == chunk.id)
        .map_or(0, |i| i + 1);
    let mut lines = vec![format!(
        "## CHUNK {} ({idx} of {n}) — kind: {}; characters {}-{} of {}",
        chunk.id,
        chunk.kind,
        chunk.start,
        chunk.end,
        sess.n_chars()
    )];
    if let Some(h) = cj.get("context_header").filter(|v| truthy(v)) {
        lines.push(format!("Where you are in the document: {}", py_str(h)));
    }
    if let Some(l) = cj.get("lead_in").filter(|v| truthy(v)) {
        lines.push(format!(
            "Context only (the paragraph just before this table; extract nothing from it):\n\"\"\"{}\"\"\"",
            py_str(l)
        ));
    }
    let mut body = sess.sl(chunk.start, chunk.end).to_string();
    if chunk.kind == "table" {
        if cj.get("header_repeat").is_some_and(truthy) {
            lines.push(format!(
                "This is a later part of a table. Its header row (repeated here so the columns make sense):\n{}",
                ps(cj.get("header_text"))
            ));
        }
        let (first, last) = (chunk.rows.first(), chunk.rows.last());
        lines.push(format!(
            "Table rows in this chunk: {}-{} of {} (one data row per line / <tr>). Every row can carry an item; do not summarise rows as 'key rows'.",
            first.map_or(0, |r| r.n),
            last.map_or(0, |r| r.n),
            ps(cj.get("table_rows_total"))
        ));
    }
    if chunk.own_start > chunk.start {
        let cut = chunk.own_start - chunk.start;
        let head: String = body.chars().take(cut).collect();
        let tail: String = body.chars().skip(cut).collect();
        body = format!(
            "{head}\n----- (context above repeats the end of the previous chunk; new material starts below) -----\n{tail}"
        );
    }
    lines.push(format!("\"\"\"{body}\"\"\""));
    if let Some(b) = with_rows.and_then(|w| w.block.as_ref()).filter(|b| !b.is_empty()) {
        lines.push(b.clone());
    }
    let hb = render_block(&hints_for_chunk(cj, &sess.ctext(chunk)), 2400);
    if !hb.is_empty() {
        lines.push(hb);
    }
    Ok(lines.join("\n"))
}

/// `passes.doc_layout_block(sess)`: pass 1 sees the layout hints of every chunk.
fn doc_layout_block(sess: &Session<'_>) -> Result<String> {
    let ch = sess.chunking()?;
    let mut items: Vec<Value> = Vec::new();
    for c in &ch.chunks {
        let cj = chunk_json(&ch, &c.id);
        for h in hints_for_chunk(cj, &sess.ctext(c)) {
            let mut h = h;
            if let Some(m) = h.as_object_mut() {
                let k = format!("{} @ {}", ps(m.get("kind")), c.id);
                m.insert("kind".into(), Value::String(k));
            }
            items.push(h);
        }
    }
    let block = render_block(&items, 3200);
    Ok(if block.is_empty() {
        String::new()
    } else {
        format!("{block}\nIf one of these applies, state the rule in `reading_notes`.")
    })
}

/// `passes._response_format(stage, chunk, independent)`.
fn response_format(stage: &str, chunk: &ChunkInfo, independent: bool) -> String {
    let table = chunk.kind == "table";
    let base = "{\"facts\": [ ...fact items (PART A)... ], \"records\": [ ...record items (PART B)... ], \"entities\": [ ...entity items (PART B)... ], \"new_terms\": [ ...term items... ], \"unresolved_mentions\": [\"...\"]";
    let mut extra = if stage == "pass3" && table {
        ", \"no_item\": [{\"row\": 12, \"reason\": \"why this table row carries no item\"}]".to_string()
    } else {
        String::new()
    };
    let proof_key = if table {
        "\"rows_checked\" (the row numbers you checked)"
    } else {
        "\"paragraphs_checked\" (the number of paragraphs you read)"
    };
    if independent {
        extra.push_str(", \"corrections\": [...], \"rejects\": [...]");
        extra.push_str(if table {
            ", \"rows_checked\": [row numbers]"
        } else {
            ", \"paragraphs_checked\": 0"
        });
    }
    format!(
        "# RESPONSE FORMAT (this overrides any earlier \"Output\" instruction)\nReply with ONE strict JSON object and nothing else (no markdown):\n{base}{extra}}}\nEvery key may be an empty array, but an answer with NO item at all is accepted only with the coverage proof: add \"nothing_missing\": true and {proof_key}. Every `quote` must be a verbatim substring of the CHUNK TEXT above (the repeated table header counts as part of it). Never quote the marker lines that I added (\"-----\" separators, row labels).\n`new_terms` items:\n{TERM_SPEC}\n{}",
        if independent {
            format!("{}\n", pc::EDITS_HELP)
        } else {
            String::new()
        }
    )
}

/// `passes._fit(sess, build)`: shrinks the optional parts until the prompt fits.
fn fit(
    sess: &Session<'_>,
    build: &mut dyn FnMut(i64, i64, i64) -> Result<String>,
) -> Result<(String, Vec<String>)> {
    let cfg = &sess.cfg;
    let mut caps = (
        cfg.rolling_terms_cap,
        cfg.rolling_records_cap,
        cfg.rolling_records_chars,
    );
    let mut notes = Vec::new();
    let mut prompt = build(caps.0, caps.1, caps.2)?;
    while clen(&prompt) > us(cfg.prompt_budget_chars) {
        let (t, r, c) = caps;
        if r > 10 {
            caps = (t, r / 2, c / 2);
        } else if t > 10 {
            caps = (t / 2, r, c);
        } else {
            break;
        }
        prompt = build(caps.0, caps.1, caps.2)?;
        notes.push(format!(
            "trimmed rolling context (terms<={}, records<={})",
            caps.0, caps.1
        ));
    }
    Ok((prompt, notes))
}

/// `passes.pass1_doc_part(sess)` -> (chunk list lines, document part).
#[allow(clippy::too_many_lines)] // the whole text or the outline + samples, as one function in the reference
pub(crate) fn pass1_doc_part(sess: &Session<'_>) -> Result<(Vec<String>, String)> {
    let cfg = &sess.cfg;
    let ch = sess.chunking()?;
    let mut lines = Vec::new();
    for c in &ch.chunks {
        let cj = chunk_json(&ch, &c.id);
        let extra = if c.rows.is_empty() {
            String::new()
        } else {
            format!(
                ", rows {}-{}",
                c.rows.first().map_or(0, |r| r.n),
                c.rows.last().map_or(0, |r| r.n)
            )
        };
        let hdr = match cj.get("context_header") {
            Some(h) if truthy(h) => py_str(h),
            _ => "-".to_string(),
        };
        lines.push(format!(
            "{}  {:<6} chars {}-{}{extra}  | {}",
            c.id,
            c.kind,
            c.start,
            c.end,
            head_chars(&hdr, 90)
        ));
    }
    let n_chars = sess.n_chars();
    let mut doc_part = if n_chars <= us(cfg.pass1_fulltext_max) {
        format!(
            "## The whole document ({n_chars} characters)\n\"\"\"{}\"\"\"",
            sess.text
        )
    } else {
        let mut out = vec!["## Outline".to_string()];
        let outline = ch
            .value
            .get("outline")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for o in outline.iter().take(200) {
            match o.get("kind").and_then(Value::as_str) {
                Some("heading") => {
                    let level = o.get("level").and_then(Value::as_u64).unwrap_or(1);
                    out.push(format!(
                        "{}# {}  (at {})",
                        "  ".repeat(usize::try_from(level.saturating_sub(1)).unwrap_or(0)),
                        ps(o.get("text")),
                        ps(o.get("start"))
                    ));
                }
                Some("table") => out.push(format!(
                    "[table, {} data rows, at {}]",
                    ps(o.get("rows")),
                    ps(o.get("start"))
                )),
                _ => {
                    let n = o.get("n").and_then(Value::as_i64).unwrap_or(0);
                    if n <= 60 || n % 10 == 0 {
                        let ts = match o.get("ts") {
                            Some(t) if truthy(t) => py_str(t),
                            _ => "?".to_string(),
                        };
                        out.push(format!(
                            "[message {n}: {} @ {ts} at {}]",
                            ps(o.get("author")),
                            ps(o.get("start"))
                        ));
                    }
                }
            }
        }
        let per = 300
            .min(cfg.pass1_sample_budget / i64::try_from(ch.chunks.len().max(1)).unwrap_or(1))
            .max(60);
        let mut samples = Vec::new();
        for c in &ch.chunks {
            let first: Vec<String> = py_splitlines(&sess.ctext(c))
                .into_iter()
                .map(py_strip)
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect();
            samples.push(format!("{}: {}", c.id, head_chars(&first.join(" / "), us(per))));
        }
        let tail_n = us(cfg.pass1_tail_chars);
        let text_chars: Vec<char> = sess.text.chars().collect();
        let tail: String = text_chars[text_chars.len().saturating_sub(tail_n)..]
            .iter()
            .collect();
        let tail = if tail_n == 0 { String::new() } else { tail };
        format!(
            "{}\n\n## First part of the document\n\"\"\"{}\"\"\"\n\n## Last part of the document\n\"\"\"{}\"\"\"\n\n## The first lines of every chunk\n{}\n\n(The document is {n_chars} characters; you are shown an outline, its beginning and end, and the opening of every chunk, not the whole text.)",
            out.join("\n"),
            head_chars(&sess.text, us(cfg.pass1_head_chars)),
            tail,
            samples.join("\n"),
        )
    };
    let lb = doc_layout_block(sess)?;
    if !lb.is_empty() {
        doc_part.push_str("\n\n");
        doc_part.push_str(&lb);
    }
    Ok((lines, doc_part))
}

/// `passes.build_pass1_prompt(sess)`.
pub(crate) fn build_pass1_prompt(sess: &Session<'_>) -> Result<String> {
    let (lines, doc_part) = pass1_doc_part(sess)?;
    Ok(fill(
        PASS1_PROMPT,
        &[
            ("DOC_ID", &sess.doc_id),
            ("TYPE", &ps(sess.meta.get("type"))),
            ("DATE", &ps(sess.meta.get("date"))),
            ("LINES", &lines.join("\n")),
            ("CATEGORY_TYPES", &CATEGORY_TYPES.join("|")),
            ("ITEM_KINDS", &ITEM_KINDS.join("|")),
            ("TERM_SPEC", TERM_SPEC),
            ("DOC_PART", &doc_part),
        ],
    ))
}

// ---------------------------------------------------------------------------------------------
// pass 3 information
// ---------------------------------------------------------------------------------------------

/// `passes.row_coverage`: `{row number: [item labels]}` for the rows of a table chunk that the items' quotes fall in.
fn row_coverage(
    sess: &Session<'_>,
    chunk: &ChunkInfo,
    items: &[(String, Option<String>)],
) -> BTreeMap<i64, Vec<String>> {
    let mut cov: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    for (label, quote) in items {
        let q = norm_ws(quote.as_deref().unwrap_or(""));
        let span = locate(&sess.text, &q, i64::try_from(chunk.start).unwrap_or(0))
            .or_else(|| locate(&sess.text, &q, 0));
        let Some((s0, s1)) = span else { continue };
        for r in &chunk.rows {
            if r.start < s1 && s0 < r.end + 1 {
                cov.entry(r.n).or_default().push(label.clone());
            }
        }
    }
    cov
}

/// `passes._p2_labelled(p2)`: `(label, kind, text, quote)` of the readable items of the stored pass-2 answer.
fn p2_labelled(p2: Option<&Value>) -> Vec<(String, String, Option<Value>, Option<String>)> {
    let mut out = Vec::new();
    let Some(r) = p2.filter(|p| truthy(p)).and_then(|p| p.get("response")) else {
        return out;
    };
    for (k, f) in readable(listed(r, "facts"), "fact") {
        out.push((
            format!("F{}", k + 1),
            "fact".to_string(),
            Some(Value::String(format!(
                "{} {} {}",
                ps(f.get("subject")),
                ps(f.get("predicate")),
                ps(f.get("object"))
            ))),
            f.get("quote").and_then(Value::as_str).map(str::to_string),
        ));
    }
    for (k, x) in readable(listed(r, "records"), "record") {
        out.push((
            format!("R{}", k + 1),
            ps(x.get("kind")),
            x.get("text").cloned(),
            x.get("quote").and_then(Value::as_str).map(str::to_string),
        ));
    }
    out
}

/// `passes.pass3_info(sess, chunk, compact)`.
pub(crate) fn pass3_info(sess: &Session<'_>, chunk: &ChunkInfo, compact: bool) -> Pass3Info {
    let lab = p2_labelled(sess.load_resp("pass2", &chunk.id).as_ref());
    let (qn, tn) = if compact { (60, 70) } else { (90, 100) };
    let mut lines = vec![format!(
        "## RECORDS ALREADY EXTRACTED FROM THIS CHUNK ({})",
        lab.len()
    )];
    if lab.is_empty() {
        lines.push("(none)".into());
    }
    for (l, k, t, q) in &lab {
        lines.push(format!(
            "- {l}: {k}: {}   [quote: \"{}\"]",
            head_chars(
                &t.as_ref()
                    .map(|v| if truthy(v) { py_str(v) } else { String::new() })
                    .unwrap_or_default(),
                tn
            ),
            head_chars(&norm_ws(q.as_deref().unwrap_or("")), qn)
        ));
    }
    let listing = format!("{}\n", lines.join("\n"));
    let mut block = None;
    if chunk.kind == "table" {
        let items: Vec<(String, Option<String>)> =
            lab.iter().map(|(l, _, _, q)| (l.clone(), q.clone())).collect();
        let cov = row_coverage(sess, chunk, &items);
        let rl: Vec<String> = chunk
            .rows
            .iter()
            .map(|r| {
                let first = head_chars(&norm_ws(sess.sl(r.start, r.end)), if compact { 50 } else { 70 });
                let status = match cov.get(&r.n) {
                    Some(c) => format!("covered by {}", c.join(", ")),
                    None => "NO RECORD".to_string(),
                };
                format!("  Row {} [{status}]: {first}", r.n)
            })
            .collect();
        block = Some(format!(
            "\nRow index (the rows of this chunk; numbers are the table's own row numbers):\n{}\nFor EVERY row marked NO RECORD you must either add a record/fact whose quote lies in that row, or list the row in `no_item` with a short reason (e.g. \"blank row\", \"heading only\"). Rows that already have a record need nothing.",
            rl.join("\n")
        ));
    }
    Pass3Info { listing, block }
}

// ---------------------------------------------------------------------------------------------
// contextual prompts (pass 2, pass 3, independent pass 3)
// ---------------------------------------------------------------------------------------------

/// `passes._contextual(...)`.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn contextual(
    sess: &Session<'_>,
    stage: &str,
    chunk: &ChunkInfo,
    p1: &Value,
    terms: &Map<String, Value>,
    records: &[Value],
    row_info: Option<&Pass3Info>,
    independent: bool,
) -> Result<(String, Vec<String>)> {
    let ctext = sess.ctext(chunk);
    let ch = sess.chunking()?;
    let scoped = Scoped::new(sess.store, &ctext, us(sess.cfg.entity_lines_cap))?;
    let rules = crate::guide::digest_rules(&sess.corpus_dir);
    let ids = sess.chunk_ids()?;
    let mut build = |terms_cap: i64, rec_cap: i64, rec_chars: i64| -> Result<String> {
        let sel = select_terms(terms, &ctext, &ids, us(terms_cap));
        let mut meta_part = String::new();
        let mt = ch
            .value
            .get("meta_text")
            .map(|v| if truthy(v) { py_str(v) } else { String::new() })
            .unwrap_or_default();
        if !mt.is_empty() && chunk.start > 0 && !sess.sl(chunk.start, chunk.end).contains(&mt) {
            meta_part = format!(
                "\n- document metadata (top of the document): {}",
                head_chars(&norm_ws(&mt), us(sess.cfg.meta_text_max))
            );
        }
        let (task, ctx_records) = if stage == "pass2" {
            (
                "You are doing PASS 2 of a multi-pass extraction: extract EVERY fact and commitment/record that this one CHUNK states, completely. Earlier chunks have already been processed; the records they produced are listed so you do not duplicate them and can resolve references (\"that item\", \"the same issue\"). Later you will be asked what you missed, so do not summarise: one record per distinct item.".to_string(),
                format!(
                    "## RECORDS ALREADY EXTRACTED FROM EARLIER CHUNKS (do not repeat them)\n{}\n",
                    render_records(records, us(rec_cap), us(rec_chars))
                ),
            )
        } else if independent {
            let mut c = pc::pi_listing(sess, chunk);
            if let Some(b) = row_info.and_then(|r| r.block.as_ref()).filter(|b| !b.is_empty()) {
                c.push('\n');
                c.push_str(b);
                c.push('\n');
            }
            c.push('\n');
            c.push_str(&pc::pi_coverage_ask(chunk));
            c.push('\n');
            (crate::prompt_text::PI_PREAMBLE.to_string(), c)
        } else {
            (
                "You are doing PASS 3 (omissions) of a multi-pass extraction. The records below were already extracted from this chunk. Find what is MISSING: which commitments or facts in this chunk are NOT in the list? Quote them. Reply with ADDITIONS ONLY (an empty array when nothing is missing); never repeat an existing record.".to_string(),
                row_info.map(|r| r.listing.clone()).unwrap_or_default(),
            )
        };
        let gl = if scoped.total_matching > scoped.allowed.len() {
            format!(
                "(only the {} of {} matching entities are shown)\n",
                scoped.allowed.len(),
                scoped.total_matching
            )
        } else {
            String::new()
        };
        let rolling: Vec<String> = sel.iter().map(|e| render_term(e)).collect();
        let rolling = if rolling.is_empty() {
            "(none yet)".to_string()
        } else {
            rolling.join("\n")
        };
        Ok(format!(
            "{task}\n{}\n\n# PART A — FACTS\n{}\n# PART B — COMMITMENTS / RECORDS\n{}\n# THIS DOCUMENT\n- id: {}; type={}; date={} (observed_at; resolve relative dates against it){meta_part}\n## Summary from the first reader (pass 1)\n{}\n## ROLLING TERMS (established earlier in this document, plus pass-1 key terms)\n{rolling}\n\nGlossary note: {gl}the known-entity list in PART A is limited to entities named in this chunk; any other surface is an unknown entity (give it as written).\n\n{ctx_records}\n# THIS CHUNK\n{}\n\n{}",
            crate::prompt_text::DATA_RULE,
            fact_head(sess.store, &scoped, &sess.meta, &rules)?,
            record_head(),
            sess.doc_id,
            ps(sess.meta.get("type")),
            ps(sess.meta.get("date")),
            summary(p1),
            chunk_block(sess, chunk, if independent { None } else { row_info })?,
            response_format(stage, chunk, independent),
        ))
    };
    fit(sess, &mut build)
}

/// `(prompt | None, notes)` for the step (`passes.prompt_for`): `None` for done / blocked steps.
pub fn prompt_for_notes(
    sess: &Session<'_>,
    step: &Step,
    scope: &str,
) -> Result<(Option<String>, Vec<String>)> {
    if !step.is_work() {
        return Ok((None, Vec::new()));
    }
    let independent = scope == "3" && step.stage == "pass3";
    let compact = sess.cfg.compact != 0;
    if independent && compact {
        let p1 = sess.pass1();
        let (terms, _) = sess.indexes()?;
        let (p, n) = pc::pi_build_compact(sess, step, p1.as_ref(), &terms)?;
        return Ok((Some(p), n));
    }
    if step.stage == crate::relations::STAGE && !compact {
        let (terms, _records) = sess.indexes()?;
        let (p, n) = pc::relations_compact(sess, step, sess.pass1().as_ref(), &terms, true)?;
        return Ok((Some(p), n));
    }
    if compact {
        let p1 = sess.pass1();
        let (terms, records) = if p1.is_some() {
            sess.indexes()?
        } else {
            (Map::new(), Vec::new())
        };
        let (p, n) = pc::build_compact(sess, step, p1.as_ref(), &terms, &records)?;
        return Ok((Some(p), n));
    }
    if step.stage == "pass1" {
        return Ok((Some(build_pass1_prompt(sess)?), Vec::new()));
    }
    let p1 = sess.pass1().unwrap_or(Value::Null);
    let (terms, records) = sess.indexes()?;
    let chunk = sess.chunk(step.chunk.as_deref().unwrap_or_default())?;
    let (p, n) = if independent {
        let info = pass3_info(sess, &chunk, false);
        contextual(sess, "pass3", &chunk, &p1, &terms, &records, Some(&info), true)?
    } else if step.stage == "pass2" {
        contextual(sess, "pass2", &chunk, &p1, &terms, &records, None, false)?
    } else {
        let info = pass3_info(sess, &chunk, false);
        contextual(sess, "pass3", &chunk, &p1, &terms, &records, Some(&info), false)?
    };
    Ok((Some(p), n))
}

/// `prompt_for(sess, step, scope)`: the prompt of a step that asks for an answer (`None` for done / blocked steps).
pub fn prompt_for(sess: &Session<'_>, step: &Step, scope: &str) -> Result<Option<String>> {
    Ok(prompt_for_notes(sess, step, scope)?.0)
}

/// `passes.build_pass2_prompt(sess, chunk, p1, terms, records)` (used by `passes plan`; added by the T stream).
pub(crate) fn build_pass2_prompt(
    sess: &Session<'_>,
    chunk: &ChunkInfo,
    p1: &Value,
    terms: &Map<String, Value>,
    records: &[Value],
) -> Result<(String, Vec<String>)> {
    contextual(sess, "pass2", chunk, p1, terms, records, None, false)
}

/// `passes.build_pass3_prompt(sess, chunk, p1, terms, records)` with `independent=False` (used by `passes plan`; added by the T stream).
pub(crate) fn build_pass3_prompt(
    sess: &Session<'_>,
    chunk: &ChunkInfo,
    p1: &Value,
    terms: &Map<String, Value>,
    records: &[Value],
) -> Result<(String, Vec<String>)> {
    let info = pass3_info(sess, chunk, false);
    contextual(sess, "pass3", chunk, p1, terms, records, Some(&info), false)
}
