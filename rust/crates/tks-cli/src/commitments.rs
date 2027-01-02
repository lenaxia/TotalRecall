//! `tks --workspace DIR commitments ...` = `tools/tks_ws.py commitments ...` = `python3 -m tks.cli.commitments ...`: prompts, apply, report,
//! eval, check and the `fix` corrections of stored rows (`tks.commitment_fix`). The parser is the reference's (`data/commitments.json`,
//! `rust/tools/gen_cli_spec.py`), so usage, help and error texts and exit codes are byte-identical.

use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;
use tks_core::CollectBTree;
use tks_core::SortDyn;

use serde_json::{Map, Value, json};
use tks_engine::commitments as cm;
use tks_store::Store as _;
use tks_workspace::Workspace;

/// The subcommands of the writer CLI (`tks.cli.commitments`): `tks --workspace W commitments <one of these> ...` runs it; any other
/// first argument is the read form (CX-8).
pub const SUBCOMMANDS: [&str; 6] = ["prompts", "apply", "report", "eval", "check", "fix"];

const SPEC: &str = include_str!(concat!(env!("OUT_DIR"), "/commitments.json"));

fn out(lines: &[String]) {
    let mut o = std::io::stdout().lock();
    for l in lines {
        let _ = writeln!(o, "{l}");
    }
}

fn s<'a>(ns: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    ns.get(k).and_then(Value::as_str)
}

/// `json.dumps(sorted(ids), indent=0)`.
fn ids_indent0(ids: &[String]) -> String {
    if ids.is_empty() {
        return "[]".into();
    }
    let items: Vec<String> = ids.iter().map(|x| tks_core::pyjson::dumps(&json!(x))).collect();
    format!("[\n{}\n]", items.join(",\n"))
}

/// The command; `Err(text)` is a `SystemExit(text)` of the reference (stderr, exit 1).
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
    let cmd = s(&ns, "cmd").unwrap_or_default().to_string();
    let e = |x: tks_core::Error| x.message;
    let readonly = match cmd.as_str() {
        "prompts" | "report" | "eval" | "check" => true,
        "fix" => {
            let f = s(&ns, "fix_cmd").unwrap_or_default();
            f == "plan"
                || f == "status"
                || (f == "import-review" && ns.get("dry_run").is_some_and(tks_core::pyval::truthy))
        }
        _ => false,
    };
    let ws = Workspace::open(root, readonly, None).map_err(e)?;
    let store = ws.open_store_raw(readonly).map_err(e)?;
    match cmd.as_str() {
        "prompts" => {
            let batch = ns.get("batch").and_then(Value::as_i64).unwrap_or(4);
            out(&cm::prompts(&ws, &store, usize::try_from(batch.max(1)).unwrap_or(4)).map_err(e)?);
        }
        "apply" => {
            let sum = cm::apply(&ws, &store).map_err(e)?;
            out(&[sum.line()]);
        }
        "report" => {
            out(&cm::report(&store, ns.get("all").is_some_and(tks_core::pyval::truthy)).map_err(e)?);
        }
        "eval" => {
            let gold_p = s(&ns, "gold").unwrap_or_default();
            let gold: Value =
                tks_core::json::parse_str(&std::fs::read_to_string(gold_p).map_err(|x| x.to_string())?)
                    .map_err(|x| x.to_string())?;
            let om = cm::OwnerMode::parse(s(&ns, "owner_mode").unwrap_or("strict")).map_err(e)?;
            let dm = cm::DueMode::parse(s(&ns, "due_mode").unwrap_or("strict")).map_err(e)?;
            out(&cm::eval_modes(&store, &gold, om, dm).map_err(e)?);
        }
        "check" => out(&cm::check(&ws, &store, Path::new(s(&ns, "path").unwrap_or_default())).map_err(e)?),
        "fix" => return fix(&ws, &store, &ns),
        _ => {}
    }
    Ok(0)
}

/// debt7-fix UNDO-1: `fix undo --run RUN`. `RUN` is the run directory (or its `postpass` directory) or a run id under
/// `<workspace>/.tks-agent/runs`; every undo file of its post-pass is undone newest first ([`ops::run_undo_files`],
/// [`ops::undo_run`]), each prune file checked to be this workspace's before anything is undone.
fn undo_run(ws: &Workspace, store: &tks_store::SqliteStore, run: &str) -> Result<Value, String> {
    use tks_commitment_fix::ops;
    let e = |x: tks_core::Error| format!("{}: {}", x.code, x.message);
    let given = Path::new(run);
    let dir = if given.is_dir() {
        given.to_path_buf()
    } else {
        ws.root
            .as_ref()
            .map(|r| r.join(".tks-agent").join("runs").join(run))
            .filter(|d| d.is_dir())
            .ok_or_else(|| format!("fix undo --run: no run directory {run} (a path, or a run id under <workspace>/.tks-agent/runs)"))?
    };
    let post = if dir.file_name().is_some_and(|n| n == "postpass") {
        dir.clone()
    } else {
        dir.join("postpass")
    };
    let files = ops::run_undo_files(&post);
    if files.is_empty() {
        return Err(format!("fix undo --run: no undo file in {}", post.display()));
    }
    let root = ws.root.clone().unwrap_or_default();
    let mut prunes = std::collections::BTreeMap::new();
    for f in files.iter().filter(|f| ops::is_prune_undo(f)) {
        let doc = crate::undo_file::read_undo(&f.to_string_lossy(), tks_commitment_fix::prune::KIND, &root)
            .map_err(|x| match x {
            crate::undo_file::Fail::Usage(m) | crate::undo_file::Fail::Refused(m) => m,
        })?;
        prunes.insert(f.clone(), doc);
    }
    let mut r = ops::undo_run(store, ws, &files, &prunes, true).map_err(e)?;
    r["run"] = json!(post.display().to_string());
    Ok(r)
}

#[allow(clippy::too_many_lines)] // `_fix` of the reference, branch for branch
fn fix(ws: &Workspace, store: &tks_store::SqliteStore, ns: &Map<String, Value>) -> Result<u8, String> {
    use tks_commitment_fix::ops;
    let e = |x: tks_core::Error| x.message;
    let fc = s(ns, "fix_cmd").unwrap_or_default();
    match fc {
        "status" => {
            let side = tks_commitment_fix::load_sidecar(&ws.corpus_out())["corrections"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            let q: Value = std::fs::read_to_string(ops::review_path(ws))
                .ok()
                .and_then(|t| tks_core::json::parse_str(&t).ok())
                .unwrap_or_else(|| json!({"items": []}));
            // `dict(Counter(...))`: first-seen order
            let bump = |m: &mut Map<String, Value>, k: String| {
                let n = m.get(&k).and_then(Value::as_i64).unwrap_or(0) + 1;
                m.insert(k, json!(n));
            };
            let mut hidden = Map::new();
            for r in store
                .query("SELECT flags FROM commitments ORDER BY rec_id", &[])
                .map_err(e)?
            {
                if let Some(h) = tks_commitment_fix::hidden_reason(r.get("flags").and_then(Value::as_str)) {
                    bump(&mut hidden, h.to_string());
                }
            }
            let mut by_rule = Map::new();
            for c in side.values() {
                for x in c["rules"].as_array().into_iter().flatten() {
                    bump(&mut by_rule, tks_core::pyval::py_str(x));
                }
            }
            let mut queue = Map::new();
            for i in q["items"].as_array().into_iter().flatten() {
                // a missing state counts under None, which json.dumps writes as the key "null"
                bump(
                    &mut queue,
                    i.get("state")
                        .filter(|v| !v.is_null())
                        .map_or_else(|| "null".into(), tks_core::pyval::py_str),
                );
            }
            let v = json!({"corrections": side.len(), "by_rule": by_rule, "hidden": hidden, "queue": queue,
                           "digest": ops::digest(store).map_err(e)?});
            out(&[tks_core::pyjson::dumps_indent(&v, 1)]);
        }
        "reapply" => out(&[tks_core::pyjson::dumps(&ops::reapply(store, ws).map_err(e)?)]),
        "undo" => match (s(ns, "run"), s(ns, "undo_file")) {
            (Some(_), Some(_)) => return Err("fix undo: give an undo file or --run RUN, not both".into()),
            (Some(run), None) => out(&[tks_core::pyjson::dumps(&undo_run(ws, store, run)?)]),
            (None, Some(f)) => out(&[tks_core::pyjson::dumps(
                &ops::undo(store, ws, Path::new(f), true).map_err(e)?,
            )]),
            (None, None) => return Err("fix undo: an undo file or --run RUN is required".into()),
        },
        "import-review" => {
            let source = s(ns, "source").unwrap_or("review");
            let res = ops::import_review(
                store,
                ws,
                Path::new(s(ns, "path").unwrap_or_default()),
                source,
                true,
            )
            .map_err(e)?;
            let prov = tks_engine::read::Provenance::default();
            let rt = tks_engine::read::Retriever::new(store, Some(&ws.corpus_dir), &prov).map_err(e)?;
            let ranked =
                ops::rank_queue(&rt, res["queue"].as_array().cloned().unwrap_or_default()).map_err(e)?;
            let corr = res["plan"]["corrections"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            out(&[format!(
                "review items: {} data correction(s), {} for the queue, {} already covered, {} unknown id(s)",
                corr.len(),
                ranked.len(),
                res["covered"],
                res["unknown"]
            )]);
            if ns.get("dry_run").is_some_and(tks_core::pyval::truthy) {
                return Ok(0);
            }
            let Some(undo) = s(ns, "undo_file") else {
                return Err("import-review writes rows: --undo-file is required".into());
            };
            let a = ops::apply(store, ws, &res["plan"], Path::new(undo), true).map_err(e)?;
            let qp = ops::write_queue(ws, &ranked).map_err(e)?;
            out(&[format!(
                "applied {}; queue {}; undo file {}",
                a["applied"],
                qp.display(),
                a["undo_file"].as_str().unwrap_or("")
            )]);
            if let Some(p) = s(ns, "changed_ids") {
                let mut ids: Vec<String> = corr.keys().cloned().collect();
                ids.sort_dyn();
                std::fs::write(p, ids_indent0(&ids)).map_err(|x| x.to_string())?;
            }
        }
        _ => {
            // plan | apply
            let plan = if let Some(p) = s(ns, "plan").filter(|_| fc == "apply") {
                tks_core::json::parse_str(&std::fs::read_to_string(p).map_err(|x| x.to_string())?)
                    .map_err(|x| x.to_string())?
            } else {
                let rules: Vec<String> = s(ns, "rules").map_or_else(
                    || {
                        tks_commitment_fix::ALL_RULES
                            .iter()
                            .map(|r| (*r).to_string())
                            .collect()
                    },
                    |r| r.split(',').map(str::to_string).collect(),
                );
                let rr: Vec<&str> = rules.iter().map(String::as_str).collect();
                let docs: Option<Vec<String>> = ns
                    .get("doc")
                    .and_then(Value::as_array)
                    .filter(|d| !d.is_empty())
                    .map(|d| d.iter().filter_map(Value::as_str).map(str::to_string).collect());
                let include = ns.get("include_undone").is_some_and(tks_core::pyval::truthy);
                ops::plan_opts(store, ws, &rr, docs.as_deref(), None, false, include).map_err(e)?
            };
            // D58: the corrections a person undid that the plan left out (their evidence is unchanged)
            let kept: Vec<Value> = plan["undone_kept"].as_array().cloned().unwrap_or_default();
            let mut kept_ids: Vec<String> = kept
                .iter()
                .filter_map(|k| k["rec_id"].as_str().map(str::to_string))
                .collect();
            kept_ids.dedup();
            let corr = plan["corrections"].as_object().cloned().unwrap_or_default();
            let counts: Vec<String> = plan["counts"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect_btree()
                .into_iter()
                .map(|(k, v)| format!("{k}={}", tks_core::pyval::py_str(&v)))
                .collect();
            let rows = plan
                .get("rows")
                .filter(|v| !v.is_null())
                .map_or_else(|| "?".into(), tks_core::pyval::py_str);
            if fc == "plan" && ns.get("json").is_some_and(tks_core::pyval::truthy) {
                let mut by_rule = Map::new();
                for k in &kept {
                    let r = k["rule"].as_str().unwrap_or_default().to_string();
                    let n = by_rule.get(&r).and_then(Value::as_u64).unwrap_or(0) + 1;
                    by_rule.insert(r, json!(n));
                }
                out(&[tks_core::pyjson::dumps(&json!({
                    "corrections": corr.len(), "rows": plan.get("rows").cloned().unwrap_or(Value::Null),
                    "counts": plan["counts"], "undone_kept": kept_ids.len(), "undone_kept_ids": kept_ids,
                    "undone_kept_by_rule": by_rule}))]);
            } else {
                out(&[format!(
                    "{} correction(s) over {rows} rows: {}",
                    corr.len(),
                    counts.join(", ")
                )]);
                if !kept_ids.is_empty() {
                    out(&[format!(
                        "{} row(s) with corrections a person undid left out: their evidence is unchanged (--json lists them, \
                         --include-undone plans them)",
                        kept_ids.len()
                    )]);
                }
            }
            if fc == "plan" {
                if let Some(o) = s(ns, "out") {
                    std::fs::write(o, tks_core::pyjson::dumps_indent(&plan, 1)).map_err(|x| x.to_string())?;
                }
                return Ok(0);
            }
            let undo = s(ns, "undo_file").unwrap_or_default();
            let a = ops::apply(store, ws, &plan, Path::new(undo), true).map_err(e)?;
            if let Some(p) = s(ns, "changed_ids") {
                let mut ids: Vec<String> = corr.keys().cloned().collect();
                ids.sort_dyn();
                std::fs::write(p, ids_indent0(&ids)).map_err(|x| x.to_string())?;
            }
            out(&[format!(
                "applied {} row(s); sidecar {}; undo file {}",
                a["applied"],
                a["sidecar"].as_str().unwrap_or(""),
                a["undo_file"].as_str().unwrap_or("")
            )]);
        }
    }
    Ok(0)
}

/// `tks --workspace DIR commitments ARGS`.
pub fn run(root: &Path, args: &[String]) -> ExitCode {
    match go(root, args) {
        Ok(c) => ExitCode::from(c),
        Err(m) => {
            let _ = writeln!(std::io::stderr().lock(), "{m}");
            ExitCode::from(1)
        }
    }
}
