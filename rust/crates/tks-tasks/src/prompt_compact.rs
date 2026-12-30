//! Compact step prompts (`tks/passes_compact.py` `build_compact`), the relations prompt (`tks/passes_relations.py`
//! `build_compact`, with and without the rules) and the independent pass-3 prompts (`tks/passes_independent.py`).

use crate::guide::{digest_rules, guide_version_for};
use crate::prompt::{Pass3Info, chunk_block, pass1_doc_part, pass3_info};
use crate::prompt_text::{
    PI_PREAMBLE, PI_RULES, REMINDER_P1, REMINDER_P2, Scoped, clen, ps, render_records, render_term,
    select_terms, trim_to, us,
};
use crate::relations;
use crate::session::{ChunkInfo, Result, Session, Step};
use crate::util::{head_chars, py_strip};
use serde_json::{Map, Value};
use std::fmt::Write as _;
use tks_chunker::norm_ws;
use tks_core::SortDyn;
use tks_core::pyval::{py_str, truthy};
use tks_textnorm::is_py_space;

/// `PASS3_LISTING_QUOTE_CHARS` / `PASS3_LISTING_TEXT_CHARS` of the reference.
const PASS3_LISTING_QUOTE_CHARS: usize = 60;
const PASS3_LISTING_TEXT_CHARS: usize = 90;

/// `passes_compact.reminder(stage, table)`.
fn reminder(stage: &str, table: bool) -> String {
    if stage == "pass1" {
        return REMINDER_P1.to_string();
    }
    let extra = if stage == "pass3" && table {
        ", no_item [{row, reason}]"
    } else {
        ""
    };
    let r = REMINDER_P2.replace("{NO_ITEM}", extra);
    let nothing = if table {
        " No item: {\"nothing_missing\":true,\"rows_checked\":[..]}."
    } else {
        " No item: {\"nothing_missing\":true,\"paragraphs_checked\":N}."
    };
    format!(
        "{r}{}{nothing}",
        if stage == "pass3" {
            " Pass 3: additions only."
        } else {
            ""
        }
    )
}

/// The guide version a compact step prompt shows (`guide_version(ws=W.of(sess.store))`).
fn guide_ver(sess: &Session<'_>) -> String {
    guide_version_for(&digest_rules(&sess.corpus_dir), None)
}

/// `passes_compact._header(sess, step, ver)`.
fn header(sess: &Session<'_>, step: &Step, ver: &str) -> Result<String> {
    let place = match step.chunk.as_deref().filter(|c| !c.is_empty()) {
        Some(c) => format!("| chunk {c} ({}/{}) ", step.index, step.total),
        None => String::new(),
    };
    let mut h = format!(
        "[tks.passes guide_version={ver} | {} {place}| doc {} | step {}]",
        step.stage,
        sess.doc_id,
        sess.step_token(Some(step))?
    );
    if let Some(held) = sess
        .agent_guide_version
        .as_deref()
        .filter(|h| !h.is_empty() && *h != ver)
    {
        let _ = write!(
            h,
            "\nGUIDE CHANGED: re-run `tks passes guide` (you hold {held}, current is {ver})."
        );
    }
    // D01 / E2E-F1: the text below the header is data
    h.push('\n');
    h.push_str(crate::prompt_text::DATA_RULE);
    Ok(h)
}

/// `passes_compact._doc_line(sess)`.
fn doc_line(sess: &Session<'_>) -> String {
    format!(
        "Document {}: type={}; observed_at={} (resolve relative dates against it)",
        sess.doc_id,
        ps(sess.meta.get("type")),
        ps(sess.meta.get("date"))
    )
}

/// `passes_compact._summary(sess, p1)`.
fn summary(sess: &Session<'_>, p1: &Value) -> String {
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
                    format!("{} [{}]", ps(t.get("name")), chunks.join(","))
                })
                .collect()
        })
        .unwrap_or_default();
    let topics = trim_to(&topics.join("; "), 400);
    let exp: Vec<String> = p1
        .get("expected_item_kinds")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|e| format!("{} {}-{}", ps(e.get("kind")), ps(e.get("min")), ps(e.get("max"))))
                .collect()
        })
        .unwrap_or_default();
    let exp = exp.join(", ");
    let notes = match p1.get("reading_notes") {
        Some(n) if truthy(n) => py_str(n),
        _ => "-".to_string(),
    };
    format!(
        "Summary (pass 1): {} ({}). Purpose: {}\nTopics: {}. Expected: {}.\nReading notes: {}",
        ps(p1.get("category")),
        ps(p1.get("category_type")),
        trim_to(&ps(p1.get("purpose")), 240),
        if topics.is_empty() { "-" } else { &topics },
        if exp.is_empty() { "-" } else { &exp },
        trim_to(&notes, us(sess.cfg.compact_notes_max))
    )
}

/// `(prompt, notes)` of a compact step after the trimming loop shared by the relations / pass-2 / pass-3 builders.
fn doc_metadata_line(sess: &Session<'_>, chunk: &ChunkInfo) -> Result<Option<String>> {
    let ch = sess.chunking()?;
    let mt = ch
        .value
        .get("meta_text")
        .filter(|v| truthy(v))
        .map(py_str)
        .unwrap_or_default();
    if !mt.is_empty() && chunk.start > 0 && !sess.sl(chunk.start, chunk.end).contains(&mt) {
        let words: Vec<&str> = mt.split(is_py_space).filter(|w| !w.is_empty()).collect();
        return Ok(Some(format!(
            "Document metadata: {}",
            trim_to(&words.join(" "), us(sess.cfg.meta_text_max))
        )));
    }
    Ok(None)
}

/// `passes_compact.build_compact(sess, step, p1, terms, records)`.
#[allow(clippy::too_many_lines)] // one closure per prompt shape, as in the reference
pub(crate) fn build_compact(
    sess: &Session<'_>,
    step: &Step,
    p1: Option<&Value>,
    terms: &Map<String, Value>,
    records: &[Value],
) -> Result<(String, Vec<String>)> {
    if step.stage == relations::STAGE {
        return relations_compact(sess, step, p1, terms, false);
    }
    let ver = guide_ver(sess);
    let cfg = &sess.cfg;
    if step.stage == "pass1" {
        let (lines, doc_part) = pass1_doc_part(sess)?;
        let prompt = format!(
            "{}\n{}\nFIRST READER: categorize the document and tell later readers what they are looking at.\n\n## Chunks (use these ids)\n{}\n\n{doc_part}\n\nREPLY FORMAT: {}\n",
            header(sess, step, &ver)?,
            doc_line(sess),
            lines.join("\n"),
            reminder("pass1", false)
        );
        return Ok((prompt, Vec::new()));
    }
    let chunk = sess.chunk(step.chunk.as_deref().unwrap_or_default())?;
    let ctext = sess.ctext(&chunk);
    let info: Option<Pass3Info> = (step.stage == "pass3").then(|| pass3_info(sess, &chunk, true));
    let mut block = chunk_block(sess, &chunk, info.as_ref())?;
    if let Some(i) = info.as_ref().filter(|i| !i.listing.is_empty()) {
        block = format!("{}\n{block}", i.listing);
    }
    let table = chunk.kind == "table";
    let ids = sess.chunk_ids()?;
    let p1v = p1.cloned().unwrap_or(Value::Null);
    let hdr = header(sess, step, &ver)?;
    let build = |tcap: i64, rcap: i64, rchars: i64, ecap: i64| -> Result<String> {
        let scoped = Scoped::new(sess.store, &ctext, us(ecap))?;
        let gl_raw = scoped.entity_lines(sess.store)?;
        let gl = py_strip(&gl_raw);
        let gl = if gl.is_empty() {
            "(none named in this chunk)"
        } else {
            gl
        };
        let more = if scoped.total_matching > scoped.allowed.len() {
            format!(
                "\n(+{} more matching entities not shown)",
                scoped.total_matching - scoped.allowed.len()
            )
        } else {
            String::new()
        };
        let noise = if scoped.noise.is_empty() {
            String::new()
        } else {
            format!(
                "\nNot entities (never resolve): {}",
                scoped
                    .noise
                    .iter()
                    .take(10)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let sel = select_terms(terms, &ctext, &ids, us(tcap));
        let mut parts = vec![hdr.clone(), doc_line(sess), summary(sess, &p1v)];
        if let Some(m) = doc_metadata_line(sess, &chunk)? {
            parts.push(m);
        }
        parts.push(format!(
            "Glossary (named in this chunk; bind only these; other surfaces are unknown, give them as written):\n{gl}{more}{noise}"
        ));
        let rolling: Vec<String> = sel.iter().map(|e| render_term(e)).collect();
        parts.push(format!(
            "Rolling terms:\n{}",
            if rolling.is_empty() {
                "(none yet)".to_string()
            } else {
                rolling.join("\n")
            }
        ));
        if step.stage == "pass2" {
            parts.push(format!(
                "Already extracted from earlier chunks (do not repeat):\n{}",
                render_records(records, us(rcap), us(rchars))
            ));
            parts.push("TASK pass 2: extract EVERYTHING this chunk states (facts + records), one item per distinct item.".into());
        } else {
            parts.push("TASK pass 3: find what the earlier pass MISSED in this chunk; additions only (empty lists if nothing).".into());
        }
        parts.push(block.clone());
        parts.push(format!("REPLY FORMAT: {}", reminder(&step.stage, table)));
        Ok(format!("{}\n", parts.join("\n\n")))
    };
    let mut caps = [
        cfg.compact_terms_cap,
        cfg.compact_records_cap,
        cfg.compact_records_chars,
        cfg.compact_entity_cap,
    ];
    let mut notes: Vec<String> = Vec::new();
    let mut prompt = build(caps[0], caps[1], caps[2], caps[3])?;
    let bl = i64::try_from(clen(&block)).unwrap_or(0);
    while i64::try_from(clen(&prompt)).unwrap_or(0) - bl > cfg.compact_budget_chars {
        let [t, r, c, e] = caps;
        if r > 5 {
            caps = [t, r / 2, c / 2, e];
        } else if t > 5 {
            caps = [t / 2, r, c, e];
        } else if e > 4 {
            caps = [t, r, c, e / 2];
        } else {
            break;
        }
        prompt = build(caps[0], caps[1], caps[2], caps[3])?;
        notes.push(format!(
            "trimmed compact context (terms<={}, records<={}, glossary<={})",
            caps[0], caps[1], caps[3]
        ));
    }
    Ok((prompt, last_note(notes)))
}

/// `notes[-1:]`.
fn last_note(mut notes: Vec<String>) -> Vec<String> {
    let n = notes.len();
    if n > 1 {
        notes.drain(..n - 1);
    }
    notes
}

/// `passes_relations.build_compact(sess, step, p1, terms, records, with_rules)`.
pub(crate) fn relations_compact(
    sess: &Session<'_>,
    step: &Step,
    p1: Option<&Value>,
    terms: &Map<String, Value>,
    with_rules: bool,
) -> Result<(String, Vec<String>)> {
    let cfg = &sess.cfg;
    let chunk = sess.chunk(step.chunk.as_deref().unwrap_or_default())?;
    let ctext = sess.ctext(&chunk);
    let block = chunk_block(sess, &chunk, None)?;
    let table = chunk.kind == "table";
    let ver = guide_ver(sess);
    let ids = sess.chunk_ids()?;
    let hdr = header(sess, step, &ver)?;
    let rules = relations::guide_section();
    let build = |tcap: i64, ecap: i64| -> Result<String> {
        let scoped = Scoped::new(sess.store, &ctext, us(ecap))?;
        let gl_raw = scoped.entity_lines(sess.store)?;
        let gl = py_strip(&gl_raw);
        let gl = if gl.is_empty() {
            "(none named in this chunk)"
        } else {
            gl
        };
        let more = if scoped.total_matching > scoped.allowed.len() {
            format!(
                "\n(+{} more matching entities not shown)",
                scoped.total_matching - scoped.allowed.len()
            )
        } else {
            String::new()
        };
        let sel = select_terms(terms, &ctext, &ids, us(tcap));
        let rolling: Vec<String> = sel.iter().map(|e| render_term(e)).collect();
        let mut parts = vec![
            hdr.clone(),
            doc_line(sess),
            p1.map_or_else(|| "(no pass-1 summary)".to_string(), |p| summary(sess, p)),
            format!(
                "Glossary (named in this chunk; bind only these; other surfaces are unknown, give them as written):\n{gl}{more}"
            ),
            format!(
                "Rolling terms:\n{}",
                if rolling.is_empty() {
                    "(none yet)".to_string()
                } else {
                    rolling.join("\n")
                }
            ),
            relations::listing(sess, &chunk, relations::MAX_LISTED),
            relations::TASK.to_string(),
            block.clone(),
            format!("REPLY FORMAT: {}", relations::reply_format(table)),
        ];
        if with_rules {
            parts.push(rules.clone());
        }
        Ok(format!("{}\n", parts.join("\n\n")))
    };
    let mut caps = [cfg.compact_terms_cap, cfg.compact_entity_cap];
    let mut notes: Vec<String> = Vec::new();
    let mut prompt = build(caps[0], caps[1])?;
    let budget = cfg.compact_budget_chars
        + if with_rules {
            i64::try_from(clen(&rules)).unwrap_or(0)
        } else {
            0
        };
    let bl = i64::try_from(clen(&block)).unwrap_or(0);
    while i64::try_from(clen(&prompt)).unwrap_or(0) - bl > budget {
        let [t, e] = caps;
        if t > 5 {
            caps = [t / 2, e];
        } else if e > 4 {
            caps = [t, e / 2];
        } else {
            break;
        }
        prompt = build(caps[0], caps[1])?;
        notes.push(format!(
            "trimmed compact context (terms<={}, glossary<={})",
            caps[0], caps[1]
        ));
    }
    Ok((prompt, last_note(notes)))
}

// ---------------------------------------------------------------------------------------------
// independent pass 3
// ---------------------------------------------------------------------------------------------

/// `passes_independent.listing(sess, chunk)`: the FULL list of records and facts already extracted from this chunk.
pub(crate) fn pi_listing(sess: &Session<'_>, chunk: &ChunkInfo) -> String {
    let (qn, tn) = (PASS3_LISTING_QUOTE_CHARS, PASS3_LISTING_TEXT_CHARS);
    let mut lines: Vec<String> = Vec::new();
    for stage in ["pass2", "pass3"] {
        let Some(st) = sess.load_resp(stage, &chunk.id).filter(truthy) else {
            continue;
        };
        let r = st.get("response").cloned().unwrap_or(Value::Null);
        let tag = if stage == "pass2" { "" } else { "p3 " };
        if let Some(fs) = r.get("facts").and_then(Value::as_array) {
            for (k, f) in fs.iter().enumerate() {
                let mut extra = String::new();
                if let Some(q) = f
                    .get("qualifiers")
                    .and_then(Value::as_object)
                    .filter(|q| !q.is_empty())
                {
                    let mut kv: Vec<(&String, &Value)> = q.iter().collect();
                    kv.sort_by_dyn(|a, b| a.0.cmp(b.0));
                    extra.push(' ');
                    extra.push_str(
                        &kv.iter()
                            .map(|(a, b)| format!("{a}={}", py_str(b)))
                            .collect::<Vec<_>>()
                            .join(" "),
                    );
                }
                if f.get("retracts").is_some_and(truthy) {
                    extra.push_str(" retracts");
                }
                let obj = match f.get("object") {
                    Some(o) if truthy(o) => py_str(o),
                    _ => ps(f.get("object_raw")),
                };
                lines.push(format!(
                    "- {tag}F{} | fact:{} | {} {} {obj}{extra} | owner: {} | quote: \"{}\"",
                    k + 1,
                    ps(f.get("predicate")),
                    ps(f.get("subject")),
                    ps(f.get("predicate")),
                    ps(f.get("subject")),
                    head_chars(&norm_ws(f.get("quote").and_then(Value::as_str).unwrap_or("")), qn)
                ));
            }
        }
        if let Some(rs) = r.get("records").and_then(Value::as_array) {
            for (k, x) in rs.iter().enumerate() {
                let owner = match x.get("owner") {
                    Some(o) if truthy(o) => py_str(o),
                    _ => "-".to_string(),
                };
                let or = |key: &str, d: &str| match x.get(key) {
                    Some(o) if truthy(o) => py_str(o),
                    _ => d.to_string(),
                };
                let due = match (x.get("due"), x.get("due_raw")) {
                    (Some(d), _) if truthy(d) => py_str(d),
                    (_, Some(r)) if truthy(r) => {
                        format!("{} ({})", py_str(r), or("date_direction", "unknown"))
                    }
                    _ => "-".to_string(),
                };
                lines.push(format!(
                    "- {tag}R{} | {} | {} | {} | owner: {owner} | subject: {} | due: {due} | quote: \"{}\"",
                    k + 1,
                    ps(x.get("kind")),
                    or("status", "open"),
                    head_chars(&crate::prompt_text::or_empty(x.get("text")), tn),
                    or("subject", "-"),
                    head_chars(&norm_ws(x.get("quote").and_then(Value::as_str).unwrap_or("")), qn)
                ));
            }
        }
    }
    format!(
        "## ALREADY EXTRACTED FROM THIS CHUNK ({}; id | kind | status | text | owner | subject | due | quote start)\n{}\n",
        lines.len(),
        if lines.is_empty() {
            "(none)".to_string()
        } else {
            lines.join("\n")
        }
    )
}

/// `passes_independent.coverage_ask(chunk)`.
pub(crate) fn pi_coverage_ask(chunk: &ChunkInfo) -> String {
    if chunk.kind == "table" {
        let (a, b) = (
            chunk.rows.first().map_or(0, |r| r.n),
            chunk.rows.last().map_or(0, |r| r.n),
        );
        return format!(
            "COVERAGE PROOF (required): `rows_checked` = the list of the table's own row numbers you checked ({a}-{b}); every row must be listed, and each row without an item needs a `no_item` entry with a reason or a record whose quote lies in it."
        );
    }
    "COVERAGE PROOF (required): `paragraphs_checked` = the number of paragraphs you read in the CHUNK TEXT (blocks separated by blank lines, headings and list blocks count as one each; ignore the marker lines the tool added). A count that does not match the chunk is rejected.".to_string()
}

/// `passes_independent.EDITS_HELP` (XF-7): how the independent reviewer corrects and rejects listed items.
pub(crate) const EDITS_HELP: &str = "CORRECTIONS AND REJECTS (use the ids of the list above; R = record, F = fact):\n- `corrections`: [{\"id\": \"R2\", \"field\": \"kind|status|owner|subject|due|due_raw|date_direction|text\", \"value\": the right value (null to clear), \"reason\": \"what in the chunk text shows it\"}]. Records only. A date WITH a year goes into `due` as YYYY-MM-DD; a date WITHOUT a year: correct `due_raw` (copied as written) and `date_direction`. An owner must be named in the chunk text. One entry per field.\n- `rejects`: [{\"id\": \"R3\", \"reason\": \"duplicate of R1\" | \"not a commitment: ...\" | \"misread: ...\"}]. Records or facts. Reject only what is wrong as a whole; a wrong field is a correction.\n- Change nothing you are not sure of: an item you leave alone stays as it is.";

/// `passes_independent.reply_format(chunk)`.
fn pi_reply_format(chunk: &ChunkInfo) -> String {
    let table = chunk.kind == "table";
    let cov = if table {
        ", \"rows_checked\": [row numbers]"
    } else {
        ", \"paragraphs_checked\": 0"
    };
    let extra = if table {
        ", \"no_item\": [{\"row\": 12, \"reason\": \"why this row carries no item\"}]"
    } else {
        ""
    };
    format!(
        "{{\"facts\": [], \"records\": [], \"entities\": [], \"new_terms\": [], \"unresolved_mentions\": [], \"corrections\": [], \"rejects\": []{extra}{cov}}}  (facts / records: additions only; every list may be empty)\n{EDITS_HELP}"
    )
}

/// `passes_independent.build_compact(sess, step, p1, terms)`: the self-contained compact prompt of the independent reviewer.
pub(crate) fn pi_build_compact(
    sess: &Session<'_>,
    step: &Step,
    p1: Option<&Value>,
    terms: &Map<String, Value>,
) -> Result<(String, Vec<String>)> {
    let chunk = sess.chunk(step.chunk.as_deref().unwrap_or_default())?;
    let ctext = sess.ctext(&chunk);
    let info = pass3_info(sess, &chunk, true);
    let rules = PI_RULES;
    let block = chunk_block(sess, &chunk, Some(&info))?;
    let table_block = info.block.clone().unwrap_or_default();
    let ids = sess.chunk_ids()?;
    let listing = pi_listing(sess, &chunk);
    let build = |tcap: i64, ecap: i64| -> Result<String> {
        let scoped = Scoped::new(sess.store, &ctext, us(ecap))?;
        let gl_raw = scoped.entity_lines(sess.store)?;
        let gl = py_strip(&gl_raw);
        let gl = if gl.is_empty() {
            "(none named in this chunk)"
        } else {
            gl
        };
        let sel = select_terms(terms, &ctext, &ids, us(tcap));
        let rolling: Vec<String> = sel.iter().map(|e| render_term(e)).collect();
        let head = format!(
            "[tks.passes SELF-CONTAINED | independent pass 3 | chunk {} ({}/{}) | doc {}; the guide is NOT needed]",
            chunk.id, step.index, step.total, sess.doc_id
        ) + "\n"
            + crate::prompt_text::DATA_RULE;
        let parts = [
            head,
            doc_line(sess),
            PI_PREAMBLE.to_string(),
            p1.map_or_else(|| "(no pass-1 summary)".to_string(), |p| summary(sess, p)),
            format!(
                "Glossary (named in this chunk; bind only these; other surfaces are unknown, give them as written):\n{gl}"
            ),
            format!(
                "Rolling terms:\n{}",
                if rolling.is_empty() {
                    "(none yet)".to_string()
                } else {
                    rolling.join("\n")
                }
            ),
            listing.clone(),
            pi_coverage_ask(&chunk),
            block.clone(),
            format!(
                "REPLY FORMAT: ONE strict JSON object, nothing else: {}",
                pi_reply_format(&chunk)
            ),
            rules.to_string(),
        ];
        Ok(format!("{}\n", parts.join("\n\n")))
    };
    let mut caps = [sess.cfg.compact_terms_cap, sess.cfg.compact_entity_cap];
    let stat = clen(rules) + clen(PI_PREAMBLE) + clen(&listing) + clen(&table_block);
    let budget = sess.cfg.compact_budget_chars + i64::try_from(stat).unwrap_or(0);
    let bl = i64::try_from(clen(&block)).unwrap_or(0);
    let mut notes: Vec<String> = Vec::new();
    let mut prompt = build(caps[0], caps[1])?;
    while i64::try_from(clen(&prompt)).unwrap_or(0) - bl > budget {
        let [t, e] = caps;
        if t > 5 {
            caps = [t / 2, e];
        } else if e > 4 {
            caps = [t, e / 2];
        } else {
            break;
        }
        prompt = build(caps[0], caps[1])?;
        notes.push(format!(
            "trimmed compact context (terms<={}, glossary<={})",
            caps[0], caps[1]
        ));
    }
    Ok((prompt, last_note(notes)))
}
