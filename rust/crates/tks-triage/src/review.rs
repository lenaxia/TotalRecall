//! The interactive one-key review (`run_review`): a `BufRead` in, a `Write` out, never stdin directly.

use crate::bulk::PageOpts;
use crate::decide::{DecideOpts, decide, undo_audit};
use crate::error::{Result, TriageError};
use crate::evidence::suggest;
use crate::promote::counts;
use crate::queue::{format_group, head_chars, io};
use crate::state::{AnalyzeOpts, Group, analyze, filter_groups};
use crate::text::{Counts, format_counts, type_letters};
use crate::util::unique_id;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Write};
use std::path::Path;
use tks_store::{Store, row_str};

const LEGEND_KEYS: &str = "a accept top suggestion | 1-3 pick suggestion | {types} NEW entity (asks id, definition) | \
x noise | m merge variants into one new concept | k skip | u undo | ? more evidence | q quit";

/// The transcript reader of the reference (`Reader` with a non-tty input): it echoes the prompt and the line it read.
struct Reader<'a> {
    inp: &'a mut dyn BufRead,
}

impl Reader<'_> {
    fn read(&mut self, out: &mut dyn Write, prompt: &str) -> Result<Option<String>> {
        write!(out, "{prompt}").map_err(|e| io(&e))?;
        let mut ln = String::new();
        let n = self.inp.read_line(&mut ln).map_err(|e| io(&e))?;
        if n == 0 {
            writeln!(out).map_err(|e| io(&e))?;
            return Ok(None);
        }
        let ln = ln.strip_suffix('\n').unwrap_or(&ln).to_string();
        writeln!(out, "{ln}").map_err(|e| io(&e))?;
        Ok(Some(ln))
    }
}

/// The arguments of [`run_review`].
#[derive(Debug, Clone)]
pub struct ReviewOpts<'a> {
    pub n: usize,
    pub resume: bool,
    pub log_dir: Option<&'a Path>,
    pub min_docs: usize,
    pub kind: String,
    pub show_all: bool,
    pub actor: Option<&'a str>,
    /// The workspace's backlog policy and query log (the queue order); `None` = the default policy.
    pub backlog: Option<crate::backlog::BacklogCtx>,
    /// The pair-score file of the analysis; `None` = memory only.
    pub score_cache: Option<std::path::PathBuf>,
}

impl Default for ReviewOpts<'_> {
    fn default() -> Self {
        Self {
            n: 30,
            resume: false,
            log_dir: None,
            min_docs: 1,
            kind: "any".into(),
            show_all: false,
            actor: None,
            backlog: None,
            score_cache: None,
        }
    }
}

fn counts_of(v: &Value) -> Counts {
    let n = |k: &str| v.get(k).and_then(Value::as_i64).unwrap_or(0);
    Counts {
        open_clarifications: n("open_clarifications"),
        staged_open: n("staged_open"),
        owners_unresolved: n("owners_unresolved"),
    }
}

/// Returns `{tally, promoted, owners, subjects, before, after}`.
#[allow(clippy::too_many_lines)]
pub fn run_review(
    store: &dyn Store,
    inp: &mut dyn BufRead,
    out: &mut dyn Write,
    o: &ReviewOpts<'_>,
) -> Result<Value> {
    let mut rd = Reader { inp };
    if !o.resume {
        store.execute("DELETE FROM review_skips", &[])?;
    }
    let letters = type_letters();
    let legend = letters
        .iter()
        .map(|(k, t)| format!("{k}={t}"))
        .collect::<Vec<_>>()
        .join(", ");
    let st = analyze(
        store,
        &AnalyzeOpts {
            include_generic: o.show_all,
            backlog: o.backlog.clone(),
            score_cache: o.score_cache.clone(),
            ..AnalyzeOpts::default()
        },
    )?;
    let skips: BTreeSet<String> = store
        .query("SELECT surface_key FROM review_skips", &[])?
        .iter()
        .map(|r| row_str(r, "surface_key").unwrap_or_default().to_string())
        .collect();
    let mut queue: Vec<&Group> = filter_groups(&st, o.min_docs, &o.kind)
        .into_iter()
        .filter(|g| !g.keys.iter().all(|k| skips.contains(k)))
        .take(o.n)
        .collect();
    let before = counts(store)?;
    let mut tally: BTreeMap<String, i64> = BTreeMap::new();
    let (mut promoted, mut owners, mut subjects) = (0_u64, 0_u64, 0_u64);
    let mut stack: Vec<(&Group, Option<String>)> = Vec::new();
    let total = queue.len();
    writeln!(
        out,
        "review: {total} group(s). keys: {}",
        LEGEND_KEYS.replace("{types}", &legend)
    )
    .map_err(|e| io(&e))?;
    let mut more = false;
    let keys_prompt: Vec<String> = ["a".to_string(), "1-3".to_string()]
        .into_iter()
        .chain(letters.iter().map(|(k, _)| k.to_string()))
        .chain(["x", "m", "k", "u", "?", "q"].map(String::from))
        .collect();
    while let Some(&g) = queue.first() {
        let mut all_bound = true;
        for m in &g.members {
            if store.resolve_entity(m)?.is_none() {
                all_bound = false;
                break;
            }
        }
        if all_bound {
            queue.remove(0);
            continue;
        }
        let done = total - queue.len() + 1;
        writeln!(
            out,
            "\n{}",
            format_group(store, &st, g, if more { 6 } else { 2 }, Some(done))?
        )
        .map_err(|e| io(&e))?;
        if more {
            let docs = g.docs.iter().cloned().collect::<Vec<_>>().join(", ");
            writeln!(out, "       docs: {}", head_chars(&docs, 300)).map_err(|e| io(&e))?;
            for s in suggest(store, &st, g, 3)? {
                writeln!(
                    out,
                    "       {}: {}",
                    s.entity_id
                        .clone()
                        .or(s.ext_id.clone())
                        .unwrap_or_else(|| "None".into()),
                    s.reasons.join("; ")
                )
                .map_err(|e| io(&e))?;
            }
        }
        more = false;
        let Some(line) = rd.read(
            out,
            &format!("[{done}/{total}] answer ({}): ", keys_prompt.join("/")),
        )?
        else {
            break;
        };
        let cmd = line.trim().to_lowercase();
        if cmd == "q" {
            break;
        }
        if cmd.is_empty() {
            continue;
        }
        let sg = suggest(store, &st, g, 3)?;
        let step: std::result::Result<Option<Value>, TriageError> = (|| {
            match cmd.as_str() {
                "?" => {
                    more = true;
                    return Ok(None);
                }
                "u" => {
                    let Some((gg, aid)) = stack.pop() else {
                        writeln!(out, "nothing to undo in this session").map_err(|e| io(&e))?;
                        return Ok(None);
                    };
                    if let Some(aid) = aid {
                        writeln!(out, "{}", undo_audit(store, &aid, o.log_dir)?).map_err(|e| io(&e))?;
                        *tally.entry("undone".into()).or_insert(0) += 1;
                    } else {
                        for k in &gg.keys {
                            store.execute("DELETE FROM review_skips WHERE surface_key=?", &[json!(k)])?;
                        }
                        *tally.entry("skipped".into()).or_insert(0) -= 1;
                    }
                    queue.insert(0, gg);
                    return Ok(None);
                }
                "k" => {
                    for k in &g.keys {
                        store.execute(
                            &store
                                .dialect()
                                .insert_ignore("review_skips", &["surface_key", "created_at"]),
                            &[json!(k), json!(store.now_iso())],
                        )?;
                    }
                    stack.push((g, None));
                    *tally.entry("skipped".into()).or_insert(0) += 1;
                    queue.remove(0);
                    return Ok(None);
                }
                _ => {}
            }
            let ans: Value = if matches!(cmd.as_str(), "a" | "1" | "2" | "3") {
                let i = if cmd == "a" {
                    0
                } else {
                    cmd.parse::<usize>().unwrap_or(1) - 1
                };
                let Some(s) = sg.get(i) else {
                    writeln!(out, "no such suggestion").map_err(|e| io(&e))?;
                    return Ok(None);
                };
                json!({"action": "alias", "entity_id": s.entity_id})
            } else if let Some((_, t)) = letters.iter().find(|(k, _)| k.to_string() == cmd) {
                let default = unique_id(store, &g.head)?;
                let eid = rd
                    .read(out, &format!("entity id [{default}]: "))?
                    .unwrap_or_default();
                let eid = eid.trim();
                let eid = if eid.is_empty() { default } else { eid.to_string() };
                let defn = rd
                    .read(out, "one-line definition (optional): ")?
                    .unwrap_or_default();
                let defn = defn.trim();
                json!({"action": "new", "type": t, "entity_id": eid, "definition": if defn.is_empty() { Value::Null } else { json!(defn) }})
            } else if cmd == "x" {
                json!({"action": "noise"})
            } else if cmd == "m" {
                json!({"action": "merge"})
            } else {
                writeln!(
                    out,
                    "unknown key {}; keys: {}",
                    crate::text::py_repr(&cmd),
                    LEGEND_KEYS.replace("{types}", &legend)
                )
                .map_err(|e| io(&e))?;
                return Ok(None);
            };
            let res = decide(
                store,
                &g.members,
                &ans,
                &DecideOpts {
                    source: "review",
                    actor: o.actor,
                    log_dir: o.log_dir,
                    type_guess: Some(g.type_guess.as_str()),
                    dry_run: false,
                    auto: false,
                },
            )?;
            Ok(Some(res))
        })();
        match step {
            Ok(None) => {}
            Ok(Some(res)) => {
                writeln!(out, "  -> {}", res["message"].as_str().unwrap_or("")).map_err(|e| io(&e))?;
                stack.push((g, res["audit_id"].as_str().map(str::to_string)));
                *tally
                    .entry(res["action"].as_str().unwrap_or("").to_string())
                    .or_insert(0) += 1;
                promoted += res["promoted"].as_u64().unwrap_or(0);
                owners += res["owners"].as_u64().unwrap_or(0);
                subjects += res["subjects"].as_u64().unwrap_or(0);
                queue.remove(0);
            }
            Err(TriageError::Decision(e)) => {
                writeln!(out, "NOT applied: {e}").map_err(|e| io(&e))?;
            }
            Err(TriageError::Store(e)) => return Err(e),
        }
    }
    let after = counts(store)?;
    let summary = if tally.is_empty() {
        "no decisions".to_string()
    } else {
        tally
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    writeln!(out, "\nsummary: {summary}").map_err(|e| io(&e))?;
    writeln!(
        out,
        "moved {promoted} facts, bound {owners} owners{}",
        if subjects > 0 {
            format!(" and {subjects} subjects")
        } else {
            String::new()
        }
    )
    .map_err(|e| io(&e))?;
    let n = |x: u64| i64::try_from(x).unwrap_or(0);
    writeln!(
        out,
        "{}",
        format_counts(
            &counts_of(&before),
            &counts_of(&after),
            n(promoted),
            n(owners),
            n(subjects)
        )
    )
    .map_err(|e| io(&e))?;
    let _ = PageOpts::default;
    Ok(
        json!({"tally": tally, "promoted": promoted, "owners": owners, "subjects": subjects, "before": before, "after": after}),
    )
}
