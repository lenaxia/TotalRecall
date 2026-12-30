//! `tks --workspace DIR extract ...` = `tools/tks_ws.py extract ...` = `tks.cli.extract.main`: prompts, apply, promote, staged (and
//! `run`, the model call of the reference, which this engine does not make). The parser is the reference's (`data/extract.json`,
//! `rust/tools/gen_cli_spec.py`), so usage, help and error texts and exit codes are byte-identical.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;
use tks_core::CollectBTree;
use tks_core::SortDyn;

use serde_json::{Map, Value};
use tks_core::pyval::{py_repr, py_repr_str, py_str, truthy};
use tks_store::{Store, row_str};
use tks_workspace::Workspace;

const SPEC: &str = include_str!(concat!(env!("OUT_DIR"), "/extract.json"));

fn say(o: &mut impl std::io::Write, s: &str) {
    let _ = writeln!(o, "{s}");
}

fn text(r: &tks_store::Row, k: &str) -> String {
    r.get(k).map(py_str).unwrap_or_default()
}

/// `build_batch_prompt(docs, store)`: N documents in one prompt, the head of the single-document prompt.
fn batch_prompt(
    docs: &[(String, Value, String)],
    store: &dyn Store,
    corpus_dir: &Path,
) -> Result<String, String> {
    let sections: Vec<String> = docs
        .iter()
        .map(|(id, meta, t)| {
            let g = |k: &str| meta.get(k).map_or_else(|| "None".to_string(), py_str);
            format!(
                "### Document id: {id}  (type={}, date={})\n\"\"\"{t}\"\"\"",
                g("type"),
                g("date")
            )
        })
        .collect();
    let one = tks_engine::prompt::build_prompt(
        "PLACEHOLDER",
        &serde_json::json!({"file": "x", "type": "x", "date": "x"}),
        store,
        corpus_dir,
    )
    .map_err(|e| e.message)?;
    let head = one.split("## Document (").next().unwrap_or_default().replace(
        "## Time rules (observed_at for this document: x)",
        "## Time rules (observed_at = the date shown in each Document header; resolve relative phrases against THAT date)",
    );
    Ok(format!(
        "{head}## Documents — extract facts for EACH document separately, keyed by its document id\n{}\n\n## Output\nSTRICT JSON only: {{\"<doc_id>\": {{\"facts\": [ ... same per-fact schema as before ... ]}}}} with one entry per document id above (empty facts array if a document yields none).\n",
        sections.join("\n\n")
    ))
}

/// `cmd_prompts(batch)`: one prompt file per document (or per batch of documents), in manifest order.
fn prompts(ws: &Workspace, store: &dyn Store, batch: i64) -> Result<(), String> {
    let dir = ws.corpus_out().join("prompts");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let manifest: Map<String, Value> =
        serde_json::from_str(&std::fs::read_to_string(ws.manifest_path()).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let mut o = std::io::stdout().lock();
    let text_of = |meta: &Value| tks_engine::extract::doc_text(ws, meta).map_err(|e| e.message);
    if batch <= 1 {
        for (doc_id, meta) in &manifest {
            let p = dir.join(format!("{doc_id}.txt"));
            let prompt = tks_engine::prompt::build_prompt(&text_of(meta)?, meta, store, &ws.corpus_dir)
                .map_err(|e| e.message)?;
            std::fs::write(&p, prompt).map_err(|e| e.to_string())?;
            say(&mut o, &format!("wrote {}", p.display()));
        }
        return Ok(());
    }
    let items: Vec<(&String, &Value)> = manifest.iter().collect();
    let n = usize::try_from(batch).unwrap_or(1);
    for (bi, chunk) in items.chunks(n).enumerate() {
        let docs: Vec<(String, Value, String)> = chunk
            .iter()
            .map(|(d, m)| Ok(((*d).clone(), (*m).clone(), text_of(m)?)))
            .collect::<Result<_, String>>()?;
        let p = dir.join(format!("batch-{:02}.txt", bi + 1));
        std::fs::write(&p, batch_prompt(&docs, store, &ws.corpus_dir)?).map_err(|e| e.to_string())?;
        say(&mut o, &format!("wrote {} ({} docs)", p.display(), docs.len()));
    }
    Ok(())
}

/// One (entity, endpoint) group of `type_conflict_groups`.
struct G {
    ty: String,
    expected: BTreeSet<String>,
    predicates: BTreeSet<String>,
    facts: usize,
}

/// `print_type_conflicts(store, top)`: the open type-conflict staged facts grouped by entity.
fn type_conflicts(store: &dyn Store, top: usize, o: &mut impl std::io::Write) -> Result<(), String> {
    static RX: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let rx = RX.get_or_init(|| {
        regex::Regex::new(r"(subject|object) is (\w+), (\w+) expects ([^;]+)")
            .unwrap_or_else(|_| unreachable!())
    });
    // (entity, endpoint) -> group, in first-seen order of the entities
    let mut groups: BTreeMap<(String, String), G> = BTreeMap::new();
    for r in store.staged_facts(Some("open")).map_err(|e| e.message)? {
        let reason = text(&r, "reject_reason");
        if !reason.starts_with("type_conflict:") {
            continue;
        }
        for c in rx.captures_iter(&reason) {
            let endpoint = c[1].to_string();
            let eid = text(
                &r,
                if endpoint == "subject" {
                    "subject_entity_id"
                } else {
                    "object_entity_id"
                },
            );
            if eid.is_empty() || eid == "None" {
                continue;
            }
            let g = groups.entry((eid, endpoint)).or_insert_with(|| G {
                ty: c[2].to_string(),
                expected: BTreeSet::new(),
                predicates: BTreeSet::new(),
                facts: 0,
            });
            g.expected.extend(c[4].split(',').map(|x| x.trim().to_string()));
            g.predicates.insert(c[3].to_string());
            g.facts += 1;
        }
    }
    if groups.is_empty() {
        return Ok(());
    }
    let mut by_entity: BTreeMap<&str, Vec<(&str, &G)>> = BTreeMap::new();
    for ((eid, ep), g) in &groups {
        by_entity.entry(eid.as_str()).or_default().push((ep.as_str(), g));
    }
    say(
        o,
        &format!(
            "\n{} entit(ies) with type conflicts (staged facts stay open; retype this entity, or confirm the fact is invalid):",
            by_entity.len()
        ),
    );
    let mut ranked: Vec<(&str, Vec<(&str, &G)>)> = by_entity.into_iter().collect();
    ranked.sort_by_dyn(|a, b| {
        let n = |v: &Vec<(&str, &G)>| v.iter().map(|x| x.1.facts).sum::<usize>();
        n(&b.1).cmp(&n(&a.1)).then_with(|| a.0.cmp(b.0))
    });
    for (eid, gs) in ranked.into_iter().take(top) {
        let name = store
            .query(
                "SELECT name FROM entities WHERE entity_id=?",
                &[Value::String(eid.to_string())],
            )
            .map_err(|e| e.message)?
            .first()
            .map_or_else(|| eid.to_string(), |r| text(r, "name"));
        let n: usize = gs.iter().map(|x| x.1.facts).sum();
        let parts: Vec<String> = gs
            .iter()
            .map(|(ep, g)| {
                format!(
                    "as {ep} of {} (expects {})",
                    g.predicates.iter().cloned().collect::<Vec<_>>().join(", "),
                    g.expected.iter().cloned().collect::<Vec<_>>().join(", ")
                )
            })
            .collect();
        say(
            o,
            &format!(
                "  {n:3} fact(s)  {} ({name}) is {}: {}",
                py_repr_str(eid),
                gs[0].1.ty,
                parts.join("; ")
            ),
        );
        say(
            o,
            &format!(
                "       -> tks clarify retype {eid} <Type>   then: tks --workspace <ws> extract promote"
            ),
        );
    }
    Ok(())
}

/// `cmd_staged(top, show_all)`.
#[allow(clippy::too_many_lines)] // `cmd_staged`, section by section
fn staged(store: &dyn Store, show_all: bool) -> Result<(), String> {
    let top = 25usize;
    let e = |x: tks_core::Error| x.message;
    let mut o = std::io::stdout().lock();
    let mut by = Map::new();
    for r in store
        .query(
            "SELECT status, COUNT(*) n FROM staged_facts GROUP BY status ORDER BY status",
            &[],
        )
        .map_err(e)?
    {
        by.insert(text(&r, "status"), r.get("n").cloned().unwrap_or(Value::Null));
    }
    say(
        &mut o,
        &format!(
            "staged facts by status: {}",
            if by.is_empty() {
                "none".to_string()
            } else {
                py_repr(&Value::Object(by))
            }
        ),
    );
    let mut flagged: BTreeMap<String, usize> = BTreeMap::new();
    for r in store
        .query(
            "SELECT flags FROM staged_facts WHERE status='open' AND flags IS NOT NULL",
            &[],
        )
        .map_err(e)?
    {
        for fl in text(&r, "flags").split(',') {
            *flagged.entry(fl.to_string()).or_insert(0) += 1;
        }
    }
    let n_flagged = store
        .query(
            "SELECT COUNT(*) n FROM staged_facts WHERE status='open' AND flags IS NOT NULL",
            &[],
        )
        .map_err(e)?
        .first()
        .and_then(|r| r.get("n").and_then(Value::as_i64))
        .unwrap_or(0);
    if n_flagged > 0 {
        let parts: Vec<String> = flagged.iter().map(|(k, v)| format!("{k}={v}")).collect();
        say(
            &mut o,
            &format!("flagged (open): {n_flagged}  {}", parts.join(", ")),
        );
    }
    let held = store
        .query(
            "SELECT fact_id, predicate, subject_surface, subject, object, reject_reason FROM staged_facts WHERE status='open' AND reject_reason LIKE ? ORDER BY fact_id",
            &[Value::String(format!("{}%", tks_triage::promote_gate::HELD))],
        )
        .map_err(e)?;
    if !held.is_empty() {
        let sum = tks_triage::promote_gate::summary(held.iter().map(|r| row_str(r, "reject_reason")));
        let parts: Vec<String> = sum.iter().map(|(k, v)| format!("{k}={v}")).collect();
        say(
            &mut o,
            &format!(
                "held by the promotion gate (open, PG-1): {}  {}",
                held.len(),
                parts.join(", ")
            ),
        );
        let shown = if show_all { held.len() } else { top };
        for r in held.iter().take(shown) {
            let subj = row_str(r, "subject_surface")
                .filter(|s| !s.is_empty())
                .map_or_else(|| text(r, "subject"), str::to_string);
            let reason = text(r, "reject_reason");
            say(
                &mut o,
                &format!(
                    "  {}  {subj} {} {}: {}",
                    text(r, "fact_id"),
                    text(r, "predicate"),
                    text(r, "object"),
                    reason
                        .get(tks_triage::promote_gate::HELD.len()..)
                        .unwrap_or_default()
                ),
            );
        }
    }
    // surface -> (docs, type guess), in first-seen order
    let mut order: Vec<String> = Vec::new();
    let mut items: BTreeMap<String, (BTreeSet<String>, Option<String>)> = BTreeMap::new();
    for r in store.staged_surface_rows("open").map_err(e)? {
        let s = text(&r, "surface");
        if !items.contains_key(&s) {
            order.push(s.clone());
        }
        let it = items.entry(s).or_insert_with(|| (BTreeSet::new(), None));
        it.0.insert(text(&r, "doc"));
        let tg = row_str(&r, "type_guess")
            .filter(|t| !t.is_empty())
            .unwrap_or("unknown");
        if tg != "unknown" {
            it.1 = Some(tg.to_string());
        }
    }
    if !show_all {
        let generic: Vec<String> = order
            .iter()
            .filter(|k| tks_candidates::is_generic(k))
            .cloned()
            .collect();
        for k in &generic {
            items.remove(k);
        }
        order.retain(|k| items.contains_key(k));
        if !generic.is_empty() {
            say(
                &mut o,
                &format!(
                    "({} generic surface(s) hidden: determiners, pronouns, numbers, dates, URLs; --all lists them)",
                    generic.len()
                ),
            );
        }
    }
    if !items.is_empty() {
        let reg = tks_engine::registry::matcher_registry(store).map_err(e)?;
        let idx = tks_matcher::Index::new(&reg);
        say(
            &mut o,
            &format!(
                "\n{} distinct unresolved surfaces; top by document count:",
                items.len()
            ),
        );
        let mut ranked: Vec<&String> = order.iter().collect();
        ranked.sort_by_dyn(|a, b| items[*b].0.len().cmp(&items[*a].0.len()).then_with(|| a.cmp(b)));
        for s in ranked.into_iter().take(top) {
            let (docs, tg) = &items[s];
            let hint = tks_matcher::best_suggestion(s, &idx, tg.as_deref()).map_or(String::new(), |sg| {
                format!(
                    "  -> {} ({} {})",
                    sg.entity_id,
                    tks_core::numeric::fmt(sg.score, 2).unwrap_or_default(),
                    sg.band
                )
            });
            say(
                &mut o,
                &format!(
                    "  {:3} doc(s)  {}  [{}]{hint}",
                    docs.len(),
                    py_repr_str(s),
                    tg.as_deref().unwrap_or("unknown")
                ),
            );
        }
        let citems: BTreeMap<String, tks_matcher::Item> = items
            .iter()
            .map(|(k, (d, tg))| {
                (
                    k.clone(),
                    tks_matcher::Item {
                        docs: tks_matcher::Docs::Set(d.clone()),
                        type_guess: tg.clone(),
                    },
                )
            })
            .collect_btree();
        let multi: Vec<tks_matcher::Cluster> =
            tks_matcher::cluster_surfaces(&citems, Some(&reg), tks_candidates::LIKELY)
                .into_iter()
                .filter(|c| c.members.len() > 1)
                .collect();
        if !multi.is_empty() {
            say(
                &mut o,
                &format!(
                    "\n{} cluster(s) of surface variants (possibly one new concept):",
                    multi.len()
                ),
            );
            for c in multi.iter().take(top) {
                let others: Vec<String> = c
                    .members
                    .iter()
                    .filter(|m| m.surface != c.head)
                    .map(|m| py_repr_str(&m.surface))
                    .collect();
                say(
                    &mut o,
                    &format!(
                        "  {} doc(s)  {}  <- {}",
                        c.doc_count,
                        py_repr_str(&c.head),
                        others.join(", ")
                    ),
                );
            }
        }
    }
    type_conflicts(store, top, &mut o)
}

fn go(root: &Path, args: &[String]) -> Result<u8, String> {
    static TREE: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    let tree = TREE.get_or_init(|| tks_core::json::parse_str(SPEC).unwrap_or(Value::Null));
    let ns = match crate::argparse::parse(tree, args) {
        crate::argparse::Parsed::Exit { code, stdout, stderr } => {
            let _ = std::io::stdout().lock().write_all(stdout.as_bytes());
            let _ = std::io::stderr().lock().write_all(stderr.as_bytes());
            return Ok(code);
        }
        crate::argparse::Parsed::Args(ns) => ns,
    };
    let cmd = ns
        .get("cmd")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if cmd == "run" {
        // the reference's model call (wrapper code, SPEC_GAPS G02): the engine never calls a model
        if std::env::var_os("OPENAI_API_KEY").is_none() {
            return Err("set OPENAI_API_KEY (and optionally OPENAI_BASE_URL, TKS_MODEL)".into());
        }
        return Err("extract run calls a model: not available in the Rust engine (answer the prompts and run `extract apply`)".into());
    }
    let e = |x: tks_core::Error| x.message;
    let readonly = matches!(cmd.as_str(), "prompts" | "staged");
    let ws = Workspace::open(root, readonly, None).map_err(e)?;
    let store = ws.open_store_raw(readonly).map_err(e)?;
    match cmd.as_str() {
        "prompts" => prompts(&ws, &store, ns.get("batch").and_then(Value::as_i64).unwrap_or(1))?,
        "apply" => {
            let sum = tks_engine::extract::apply(&ws, &store).map_err(e)?;
            say(&mut std::io::stdout().lock(), &sum.line());
        }
        "promote" => {
            store.begin().map_err(e)?;
            let c = match tks_triage::promote::promote_in(&store, Some(&ws.corpus_dir)) {
                Ok(c) => c,
                Err(x) => {
                    let _ = store.rollback();
                    return Err(x.message);
                }
            };
            store.commit().map_err(e)?;
            let mut extra = if c.conflicts > 0 {
                format!(" ({} with a type conflict)", c.conflicts)
            } else {
                String::new()
            };
            if c.held > 0 {
                let _ = std::fmt::Write::write_fmt(
                    &mut extra,
                    format_args!(" ({} held by the promotion gate)", c.held),
                );
            }
            say(
                &mut std::io::stdout().lock(),
                &format!(
                    "promoted {}, rejected {}, still open {}{extra}",
                    c.promoted, c.rejected, c.still_open
                ),
            );
        }
        _ => staged(&store, ns.get("all").is_some_and(truthy))?,
    }
    Ok(0)
}

/// Run `extract ARGS` on the workspace `root`; a refusal is the reference's `SystemExit(text)` (stderr, exit 1).
pub fn run(root: &Path, args: &[String]) -> ExitCode {
    match go(root, args) {
        Ok(c) => ExitCode::from(c),
        Err(m) => {
            eprintln!("{m}");
            ExitCode::from(1)
        }
    }
}
