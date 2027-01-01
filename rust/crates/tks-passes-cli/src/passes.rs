//! `tks passes ...`: the command line of `tks passes`.
//!
//! The workspace comes from the environment as for every `tks` command (`TKS_CORPUS`, `TKS_DB`, `TKS_PASSES_OUT`, `TKS_AUTO`,
//! `TKS_DERIVE`, `TKS_PASSES_*`, ...: `Workspace::from_env`), read once here. Commands: guide, chunks, next, submit, check, status,
//! terms, definitions, plan, reset, redo, stale-guide, reconcile, derive, fixowners, inferowners, statedby, dueresolve, ownercheck.
//! Under the workspace policy `leases: on` (`TKS_LEASES=on`) `next` takes and `submit` checks the lease of the step (`--worker`, else `--by`,
//! else `cli`). The step prompts of `next` are the Rust prompts of `tks-tasks` (the guide, the
//! relations texts and every validator are byte-identical to the reference; the full-mode prompts are not).

// a command-line transcript of the reference: long straight-line functions, percentages and counters printed as it prints them
#![allow(
    clippy::too_many_lines,
    clippy::similar_names,
    clippy::cast_precision_loss,
    clippy::cast_possible_wrap,
    clippy::format_push_string,
    clippy::items_after_statements
)]

use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use tks_core::CollectBTree;
use tks_core::SortDyn;
use tks_passes::analyse;
use tks_passes::document::{compute_reconciled, doc_ids, reconcile_doc, write_reconciled};
use tks_passes::sidecar::SidecarError;
use tks_tasks::session::{Env, Session};
use tks_tasks::submit::{stamp, submit};
use tks_tasks::{PassConfig, Tasks, guide, prompt, redo};
use tks_workspace::Workspace;

// the command writes to the streams of `run_on` (buffered per thread), never to the process's directly
thread_local! {
    static OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static ERR: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn put(err: bool, s: &str) {
    let w = |b: &std::cell::RefCell<Vec<u8>>| b.borrow_mut().extend_from_slice(s.as_bytes());
    if err { ERR.with(w) } else { OUT.with(w) }
}

macro_rules! println {
    () => { put(false, "\n") };
    ($($t:tt)*) => { put(false, &(format!($($t)*) + "\n")) };
}
macro_rules! eprintln {
    () => { put(true, "\n") };
    ($($t:tt)*) => { put(true, &(format!($($t)*) + "\n")) };
}

/// The workspace of the environment (`Workspace::from_env`, `TKS_CLOCK_FILE`), as the `tks passes` binary opens it.
pub fn workspace() -> Result<Workspace, String> {
    let env: BTreeMap<String, String> = std::env::vars().collect_btree();
    let root = std::env::current_dir().map_err(|e| format!("cwd: {}", e.kind()))?;
    let ws = Workspace::from_env(&root, &env).map_err(|e| format!("{}: {}", e.code, e.message))?;
    // `TKS_CLOCK_FILE`: the workspace clock read from a file (tests and the conformance sessions pin time with it)
    match env.get("TKS_CLOCK_FILE").filter(|p| !p.is_empty()) {
        Some(p) => Ok(ws.with_clock(std::sync::Arc::new(tks_sdk::FileClock::open(p)?))),
        None => Ok(ws),
    }
}

fn e<T: std::fmt::Display>(x: T) -> String {
    x.to_string()
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn has(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

struct Ctx {
    ws: Workspace,
    base: PathBuf,
    cfg: PassConfig,
}

impl Ctx {
    fn env(&self) -> Env<'_> {
        Env { ws: &self.ws }
    }

    /// `Env.open_store(False)`: a READ-ONLY open (the database is never written, never migrated); an unmigrated database is
    /// `MIGRATION_REQUIRED` (D100, row 54 of `docs/archive/RUST_PLAN.md` section 11); a missing database is an empty one in memory.
    fn read_store(&self) -> Result<tks_store::SqliteStore, String> {
        if self.ws.db_path.exists() {
            let st = tks_store::SqliteStore::open_read_only(&self.ws.db_path).map_err(e)?;
            st.set_clock(self.ws.store_clock());
            st.set_actor(self.ws.actor.clone());
            Ok(st)
        } else {
            let st =
                tks_store::SqliteStore::open(":memory:", tks_store::OpenMode::ReadWrite, &self.ws.now_iso())
                    .map_err(e)?;
            st.set_clock(self.ws.store_clock());
            st.set_actor(self.ws.actor.clone());
            Ok(st)
        }
    }

    fn session<'a>(&self, doc: &str, store: &'a dyn tks_store::Store) -> Result<Session<'a>, String> {
        let (meta, text) = self.env().doc(doc).map_err(e)?;
        Ok(Session::new(
            doc,
            meta,
            text,
            store,
            &self.base,
            self.cfg.with_policy(&self.ws.policies.passes),
            true,
        )
        .with_corpus_dir(&self.ws.corpus_dir)
        // `derive.rule_version(store)`: the workspace policy, else the built-in rule set
        .with_derive_rule_version(self.ws.policies.derive_rule_version))
    }

    fn target_docs(&self, args: &[String]) -> Result<Vec<String>, String> {
        if let Some(d) = flag(args, "--doc") {
            return Ok(vec![d]);
        }
        if has(args, "--all") {
            return doc_ids(&self.base, None).map_err(e);
        }
        Err("give --doc ID or --all".into())
    }

    fn now(&self) -> String {
        stamp(&self.ws.now_iso())
    }
}

/// `tks passes <command> ...`
/// The parsers of `tks.cli.passes` (prog, usage, help, actions), written by `rust/tools/gen_cli_spec.py`.
const SPEC: &str = include_str!(concat!(env!("OUT_DIR"), "/passes.json"));

fn run_cmd(ws: &Workspace, args: &[String]) -> Result<u8, String> {
    // the reference's argument checks first: its usage, help and error texts, exit 2 (the commands below read their own flags)
    static TREE: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    let tree = TREE.get_or_init(|| tks_core::json::parse_str(SPEC).unwrap_or(Value::Null));
    // `threadrows` (RX-12) is a Rust-only command: the reference parser does not know it
    let rust_only = args.iter().any(|a| a == "threadrows");
    if !rust_only
        && let crate::argparse::Parsed::Exit { code, stdout, stderr } = crate::argparse::parse(tree, args)
    {
        put(false, &stdout);
        put(true, &stderr);
        return Ok(code);
    }
    // global switches before the command: `--relations N`, `--chunk-target N`, ...
    let mut over = serde_json::Map::new();
    let mut i = 0;
    while i < args.len() && args[i].starts_with("--") {
        let key = match args[i].as_str() {
            "--chunk-target" => "chunk_target",
            "--chunk-max" => "chunk_hard_max",
            "--row-group" => "table_row_group",
            "--terms-cap" => "rolling_terms_cap",
            "--relations" => "relations",
            "--review" => "review",
            other => return Err(format!("unknown option {other}")),
        };
        let v: i64 = args
            .get(i + 1)
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| format!("{} needs an integer", args[i]))?;
        over.insert(key.into(), json!(v));
        i += 2;
    }
    let Some(cmd) = args.get(i).map(String::as_str) else {
        return Err("usage: tks passes [--relations N] <guide|plan|chunks|next|submit|check|status|terms|definitions|reset|redo|stale-guide|reconcile|derive|fixowners|inferowners|statedby|dueresolve|threadrows|ownercheck> ...".into());
    };
    let rest = &args[i + 1..];
    let mut cfg = PassConfig::from_env(&Value::Object(over));
    if has(rest, "--compact") {
        cfg.compact = 1;
    }
    let ws = ws.clone();
    let base = ws.passes_base();
    // RX-1: the workspace's holiday calendar (`holidays.json`) for the anchored due phrases; D33: `<root>/config`, else
    // `<corpus>/config` (an environment workspace has no root: its corpus only)
    tks_owner_rule::due_resolve::install_calendar(ws.root.as_deref(), Some(&ws.corpus_dir))?;
    let ctx = Ctx { ws, base, cfg };
    match cmd {
        "guide" => {
            let rules = guide::digest_rules(&ctx.ws.corpus_dir.clone());
            println!("{}", guide::build_guide(&rules, Some(ctx.cfg.relations != 0)));
            Ok(0u8)
        }
        "reconcile" => reconcile(&ctx, rest),
        "status" => status(&ctx, rest),
        "chunks" => chunks(&ctx, rest),
        "next" => next(&ctx, rest),
        "submit" | "check" => submit_cmd(&ctx, cmd, rest),
        "reset" => {
            let doc = rest.first().ok_or("reset DOC")?;
            let dir = ctx.base.join("passes").join(doc);
            let _ = std::fs::remove_dir_all(dir);
            println!("reset {doc}");
            Ok(0u8)
        }
        "redo" => redo_cmd(&ctx, rest),
        "stale-guide" => stale_guide(&ctx, rest),
        "terms" => terms(&ctx, rest),
        "derive" => derive(&ctx, rest),
        "fixowners" => fixowners(&ctx, rest),
        "inferowners" => sidecar_cmd(&ctx, "owner_infer", rest),
        "statedby" => sidecar_cmd(&ctx, "stated_by", rest),
        "dueresolve" => sidecar_cmd(&ctx, "due_resolve", rest),
        "threadrows" => threadrows_cmd(&ctx, rest),
        "ownercheck" => ownercheck(&ctx, rest),
        "definitions" => definitions(&ctx, rest),
        "plan" => plan(&ctx, rest),
        other => Err(format!("unknown passes command {other:?}")),
    }
}

/// `passes plan [--docs N] [--doc ID]... [--out DIR]`: chunk counts and prompt sizes of a few documents (read-only).
fn plan(ctx: &Ctx, args: &[String]) -> Result<u8, String> {
    let n = match flag(args, "--docs") {
        Some(v) => v
            .parse::<i64>()
            .map_err(|_| format!("--docs needs an integer, not {v:?}"))?,
        None => 3,
    };
    let given: Vec<String> = args
        .iter()
        .enumerate()
        .filter(|(_, a)| *a == "--doc")
        .filter_map(|(i, _)| args.get(i + 1).cloned())
        .collect();
    let store = ctx.read_store()?;
    let ids = if given.is_empty() {
        tks_tasks::plan::pick_docs(&ctx.ws, n).map_err(e)?
    } else {
        given
    };
    let mut plans = Vec::new();
    for id in &ids {
        plans.push(tks_tasks::plan::plan_doc(&ctx.ws, id, &ctx.cfg, &store).map_err(|x| x.message)?);
    }
    for pl in &plans {
        let g = |k: &str| pl[k].clone();
        let n = |v: &Value| v.as_i64().map_or_else(|| s(v, ""), |x| x.to_string());
        let range = |v: &Value| format!("{}-{}", n(&v["min"]), n(&v["max"]));
        println!(
            "{}: {} chars -> {} chunks {} (largest {}); pass1 prompt {} chars; pass2 prompt {} chars (empty rolling state), worst case ~{} tokens; pass3 {}; {} LLM calls",
            s(pl, "doc"),
            n(&g("chars")),
            n(&g("chunks")),
            tks_core::pyval::py_repr(&g("kinds")),
            n(&g("max_chunk_chars")),
            n(&g("pass1_prompt_chars")),
            range(&g("pass2_prompt_chars")),
            n(&g("worst_case_tokens")),
            range(&g("pass3_prompt_chars")),
            n(&g("llm_calls"))
        );
        let c = &pl["compact"];
        println!(
            "   compact: guide {} once; pass1 {}; pass2 {} (overhead <= {}); pass3 {}; read per document: {} chars empty-state, <= {} with full rolling context ({} steps) vs {} in full mode",
            n(&c["guide_chars"]),
            n(&c["pass1_chars"]),
            range(&c["pass2_chars"]),
            n(&c["pass2_overhead_max"]),
            range(&c["pass3_chars"]),
            n(&c["read_total_empty_state"]),
            n(&c["read_total_upper_bound"]),
            n(&c["steps"]),
            n(&g("full_total_chars"))
        );
    }
    if let Some(out) = flag(args, "--out") {
        let doc = json!({"config": ctx.cfg.asdict(), "docs": plans});
        tks_tasks::json::write_json(&Path::new(&out).join("plan.json"), &doc, &[]).map_err(e)?;
    }
    Ok(0u8)
}

/// `passes definitions [--min-docs N] [--all]`: the markdown evidence report for unresolved surfaces.
fn definitions(ctx: &Ctx, args: &[String]) -> Result<u8, String> {
    let min_docs = match flag(args, "--min-docs") {
        Some(v) => v
            .parse::<i64>()
            .map_err(|_| format!("--min-docs needs an integer, not {v:?}"))?,
        None => 2,
    };
    let store = ctx.read_store()?;
    let report =
        tks_tasks::definitions::definitions_report(&store, min_docs, has(args, "--all"), None).map_err(e)?;
    println!("{report}");
    Ok(0u8)
}

fn s(v: &Value, k: &str) -> String {
    match v.get(k) {
        None | Some(Value::Null) => "None".into(),
        Some(Value::String(x)) => x.clone(),
        Some(o) => tks_core::pyval::py_str(o),
    }
}

fn n(v: &Value, k: &str) -> i64 {
    v.get(k).and_then(Value::as_i64).unwrap_or(0)
}

fn show(i: &str, res: &Value) {
    let st = &res["stats"];
    let prog = &res["progress"];
    let p = |k: &str| prog.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let mut line = format!(
        "{i}: facts {} -> {}, records {} -> {} (exact dup {}, merged {}, conflicting {}); pass2 {}, pass3 {}",
        n(st, "input_facts"),
        n(st, "output_facts"),
        n(st, "input_records"),
        n(st, "output_records"),
        n(st, "exact_duplicates_dropped"),
        n(st, "near_duplicates_merged"),
        n(st, "conflict_items"),
        p("pass2"),
        p("pass3")
    );
    if prog.get("relations").is_some() {
        line.push_str(&format!(", relations {}", p("relations")));
    }
    if st.get("derived_facts").is_some() {
        line.push_str(&format!("; derived facts {}", n(st, "derived_facts")));
    }
    if res["complete"] != Value::Bool(true) {
        line.push_str("  [INCOMPLETE: reconciled what exists]");
    }
    println!("{line}");
    if let Some(rs) = res
        .get("rejected")
        .and_then(Value::as_array)
        .filter(|r| !r.is_empty())
    {
        let f = &rs[0];
        println!(
            "   WARNING {i}: {} stored item(s) could not be read and were dropped (first: {} {}[{}]: {})",
            rs.len(),
            s(f, "source"),
            s(f, "kind"),
            s(f, "index"),
            s(f, "error")
        );
    }
    if let Some(gv) = res
        .get("guide_versions")
        .and_then(Value::as_object)
        .filter(|g| g.len() > 1)
    {
        let mut parts: Vec<String> = gv.iter().map(|(v, k)| format!("{v}={k}")).collect();
        parts.sort_dyn();
        println!(
            "   WARNING {i}: steps were answered under {} different guide versions ({}); see `passes stale-guide`",
            gv.len(),
            parts.join(", ")
        );
    }
    let at = &res["attribution"];
    if n(at, "pass3_additions") > 0 {
        println!(
            "   pass-3 additions {}: {} from a different label than pass 2, {} from the same label, {} unlabelled",
            at["pass3_additions"], at["from_other_label"], at["same_label"], at["unlabelled"]
        );
    }
}

fn reconcile(ctx: &Ctx, args: &[String]) -> Result<u8, String> {
    let ids = doc_ids(&ctx.base, flag(args, "--doc").as_deref()).map_err(e)?;
    let store = ctx.ws.open_store_raw(false).map_err(e)?;
    for i in &ids {
        let sess = ctx.session(i, &store)?;
        match reconcile_doc(&sess, &ctx.base, ctx.ws.policies.derive) {
            Ok(res) => show(i, &res),
            Err(SidecarError::DueGuard(g)) => {
                eprintln!(
                    "ERROR: {g}\nERROR: reconcile stopped; fix or delete the due_resolve.json of that document (`passes dueresolve --doc ID`)"
                );
                return Ok(2);
            }
            Err(SidecarError::Other(err)) => return Err(e(format!("{}: {}", err.code, err.message))),
        }
    }
    println!(
        "wrote {} and {}",
        ctx.base.join("responses").join("batch-passes.json").display(),
        ctx.base.join("c_responses").join("batch-passes.json").display()
    );
    // `passes.auto_promote`: one line with the number of auto decisions; automation never breaks reconcile
    if ctx.ws.policies.auto_promotion.enabled {
        match tks_autopromote::run::after_ingest(&store, &ctx.ws, Some(&ids), None) {
            Ok(report) => println!(
                "auto-promotion: {} auto decision(s)",
                report.map_or(0, |r| r.applied.len())
            ),
            Err(err) => eprintln!("auto-promotion skipped: {}: {}", err.code, err.message),
        }
    }
    Ok(0u8)
}

fn coverage_line(c: &Value) -> String {
    let nn = n(c, "action_records");
    let pct = |k: &str| {
        if nn == 0 {
            "-".to_string()
        } else {
            format!("{:.0}%", 100.0 * (n(c, k) as f64) / (nn as f64))
        }
    };
    format!(
        "owner coverage (action records only, {nn}): explicit {} ({}), inferred_author {} ({}), tbd {} ({}), absent {} ({})",
        n(c, "explicit"),
        pct("explicit"),
        n(c, "inferred_author"),
        pct("inferred_author"),
        n(c, "tbd"),
        pct("tbd"),
        n(c, "absent"),
        pct("absent")
    )
}

fn add_cov(total: &mut BTreeMap<String, i64>, c: &Value) {
    for k in ["action_records", "explicit", "inferred_author", "tbd", "absent"] {
        *total.entry(k.into()).or_default() += n(c, k);
    }
}

fn status(ctx: &Ctx, args: &[String]) -> Result<u8, String> {
    let store = ctx.read_store()?;
    let doc = flag(args, "--doc");
    let ids: Vec<String> = if let Some(d) = doc {
        vec![d]
    } else if has(args, "--all") {
        let mut v: Vec<String> = ctx.env().manifest().map_err(e)?.keys().cloned().collect();
        v.sort_dyn();
        v
    } else {
        doc_ids(&ctx.base, None).map_err(e)?
    };
    if ids.is_empty() {
        println!("no documents in progress");
    }
    let mut guides: BTreeMap<String, i64> = BTreeMap::new();
    let mut cov_total: BTreeMap<String, i64> = BTreeMap::new();
    for i in &ids {
        let sess = ctx.session(i, &store)?;
        let st = tks_tasks::status::doc_status(&sess).map_err(e)?;
        if let Some(g) = st.get("guides").and_then(Value::as_object) {
            for (v, k) in g {
                *guides.entry(v.clone()).or_default() += k.as_i64().unwrap_or(0);
            }
        }
        let extra = st
            .get("last_error")
            .filter(|v| !v.is_null())
            .map(|v| format!("  last error: {}", tks_core::pyval::py_str(v)))
            .unwrap_or_default();
        let chunks = n(&st, "chunks");
        let rev_tag = if sess.revision >= 2 {
            format!(" [revision {}]", sess.revision)
        } else {
            String::new()
        };
        println!(
            "{i}{rev_tag}: {}; chunks {chunks}; pass1 {}; pass2 {}/{chunks}; pass3 {}/{chunks}; {}failed submits {}{extra}",
            s(&st, "stage"),
            if st.get("p1") == Some(&json!(true)) {
                "done"
            } else {
                "pending"
            },
            n(&st, "p2"),
            n(&st, "p3"),
            st.get("rel")
                .map(|r| format!(
                    "relations {r}/{}; ",
                    st.get("rel_total").map_or(chunks, |t| t.as_i64().unwrap_or(0))
                ))
                .unwrap_or_default(),
            n(&st, "errors")
        );
        if let Some(mr) = st
            .get("relations_missing_reused")
            .and_then(Value::as_array)
            .filter(|m| !m.is_empty())
        {
            let ids: Vec<&str> = mr.iter().filter_map(Value::as_str).collect();
            println!(
                "   relations_missing_reused: {} chunk(s) ({}{}) reuse answers of revision {}, which had no relations steps; they stay without relations (TKS_PASSES_RELATIONS=2 asks for them)",
                ids.len(),
                ids.iter().take(8).copied().collect::<Vec<_>>().join(", "),
                if ids.len() > 8 { ", ..." } else { "" },
                st.get("reuse")
                    .and_then(|r| r.get("from_revision"))
                    .map_or_else(|| "None".to_string(), tks_core::pyval::py_str)
            );
        }
        if sess.revision >= 2
            && let Some(ru) = st.get("reuse").filter(|r| tks_core::pyval::truthy(r))
        {
            println!(
                "   revision {} of the text; answers reused from revision {}: {} unchanged chunk(s), {} changed, {} new, {} removed",
                sess.revision,
                tks_core::pyval::py_str(&ru["from_revision"]),
                n(ru, "unchanged"),
                n(ru, "changed"),
                n(ru, "new"),
                n(ru, "removed")
            );
        }
        if let Some(g) = st
            .get("guides")
            .and_then(Value::as_object)
            .filter(|g| g.len() > 1)
        {
            let mut parts: Vec<String> = g.iter().map(|(v, k)| format!("{v}={k}")).collect();
            parts.sort_dyn();
            println!("   mixed guide versions: {}", parts.join(", "));
        }
        if st.get("reconcile_stale") == Some(&json!(true)) {
            println!("   reconcile output is STALE (a step was reopened); run reconcile again");
        }
        if sess.p(&["chunks.json"]).exists()
            && let Some(rc) = tks_tasks::json::read_json(&sess.p(&["reconciled.json"]))
            && let Some(recs) = rc.get("records").and_then(Value::as_array)
        {
            let cov = tks_owner_rule::infer::coverage(recs);
            add_cov(&mut cov_total, &cov);
            if n(&cov, "action_records") > 0 {
                println!("   {}", coverage_line(&cov));
            }
        }
        if let Some(ss) = st.get("sessions").filter(|v| !v.is_null()) {
            let by = |v: &Value| {
                let l: Vec<String> = v
                    .as_array()
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                    .unwrap_or_default();
                if l.is_empty() {
                    String::new()
                } else {
                    format!(" (by {})", l.join(", "))
                }
            };
            let p1by = ss
                .get("p1_by")
                .and_then(Value::as_str)
                .map(|b| json!([b]))
                .unwrap_or(json!([]));
            let mut p3 = format!("pass 3 {}{}", s(ss, "p3_state"), by(&ss["p3_by"]));
            if s(ss, "p3_state") != "not started" {
                p3.push_str(if ss["p3_independent"] == json!(true) {
                    "; independent session"
                } else {
                    "; same-flow session"
                });
                if ss["p3_different_label"] == json!(true) {
                    p3.push_str("; label differs from pass 2");
                }
            }
            println!(
                "   stages: pass 1 {}{}; pass 2 {}{}; {p3}",
                if st.get("p1") == Some(&json!(true)) {
                    "done"
                } else {
                    "pending"
                },
                by(&p1by),
                s(ss, "p2_state"),
                by(&ss["p2_by"])
            );
        }
    }
    if has(args, "--all") || ids.len() > 1 {
        let g: Vec<String> = guides.iter().map(|(v, k)| format!("{v}={k}")).collect();
        println!(
            "steps per guide version: {}",
            if g.is_empty() {
                "none".to_string()
            } else {
                g.join(", ")
            }
        );
        if cov_total.get("action_records").copied().unwrap_or(0) > 0 {
            let c: Value = json!(cov_total);
            println!("TOTAL {}", coverage_line(&c));
        }
    }
    Ok(0u8)
}

fn chunks(ctx: &Ctx, args: &[String]) -> Result<u8, String> {
    let doc = args.first().ok_or("chunks DOC")?;
    let store = ctx.read_store()?;
    let sess = ctx.session(doc, &store)?;
    let ch = sess.chunking().map_err(e)?;
    let list = ch
        .value
        .get("chunks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let st = &ch.value["stats"];
    println!(
        "{doc}: {} chars, {} chunks {}",
        s(st, "chars"),
        list.len(),
        tks_core::pyval::py_str(&st["kinds"])
    );
    for c in &list {
        let rows = c
            .get("rows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let extra = if rows.is_empty() {
            String::new()
        } else {
            format!(
                " rows {}-{}/{}",
                rows[0]["n"],
                rows[rows.len() - 1]["n"],
                c["table_rows_total"]
            )
        };
        let (a, b) = (n(c, "own_start"), n(c, "start"));
        let ov = if a > b {
            format!(" (overlap {})", a - b)
        } else {
            String::new()
        };
        println!(
            "  {} {:<6} {:>6}-{:<6} {:>5} chars{extra}{ov} | {}",
            s(c, "id"),
            s(c, "kind"),
            n(c, "start"),
            n(c, "end"),
            n(c, "chars"),
            s(c, "context_header")
        );
    }
    Ok(0u8)
}

fn scope_of(args: &[String]) -> Result<String, String> {
    let sc = flag(args, "--pass");
    let sa = flag(args, "--stop-after");
    let from_sa = match sa.as_deref() {
        Some("1") => Some("1"),
        Some("2") => Some("12"),
        Some("3") => Some("all"),
        Some(o) => return Err(format!("--stop-after must be 1, 2 or 3, not {o}")),
        None => None,
    };
    if let (Some(a), Some(b)) = (sc.as_deref(), from_sa)
        && a != b
    {
        return Err(format!(
            "--pass {a} and --stop-after {} disagree",
            sa.unwrap_or_default()
        ));
    }
    let r = sc
        .or_else(|| from_sa.map(str::to_string))
        .unwrap_or_else(|| "all".into());
    if !["12", "3", "all", "1"].contains(&r.as_str()) {
        return Err(format!("--pass must be 12, 3 or all, not {r}"));
    }
    Ok(r)
}

/// Workspace policy `leases: on` (off, the default, runs none of the lease code).
fn leases_on(ctx: &Ctx) -> bool {
    ctx.ws.policies.leases == "on"
}

/// `--worker`, else (submit) `--by`, else `cli`.
fn worker_of(args: &[String], submit: bool) -> String {
    flag(args, "--worker")
        .filter(|w| !w.is_empty())
        .or_else(|| {
            if submit {
                flag(args, "--by").filter(|w| !w.is_empty())
            } else {
                None
            }
        })
        .unwrap_or_else(|| "cli".into())
}

fn next(ctx: &Ctx, args: &[String]) -> Result<u8, String> {
    let doc = args.first().ok_or("next DOC")?;
    let scope = scope_of(args)?;
    let store = if leases_on(ctx) {
        ctx.ws.open_store_raw(false).map_err(e)?
    } else {
        ctx.read_store()?
    };
    let mut sess = ctx.session(doc, &store)?;
    sess.agent_guide_version =
        flag(args, "--guide-version").or_else(|| std::env::var("TKS_PASSES_GUIDE_VERSION").ok());
    let step = sess.step(true, &scope).map_err(e)?;
    if leases_on(ctx) && step.is_work() {
        // policy `leases: on`: take (or refresh) the lease of the current step for the worker
        let tasks = Tasks::new(&store, &ctx.ws, ctx.cfg.clone()).map_err(e)?;
        if let Err(x) = tasks.cli_acquire(&sess, &step, &scope, &worker_of(args, false)) {
            eprintln!("{}", x.message);
            return Ok(1);
        }
    }
    if step.stage == "blocked" {
        eprintln!(
            "[passes] {doc}: refusing `--pass 3`: {}",
            step.reason.clone().unwrap_or_default()
        );
        return Ok(1);
    }
    let (p, notes) = prompt::prompt_for_notes(&sess, &step, &scope).map_err(e)?;
    sess.write_current(&step, p.as_deref(), &scope).map_err(e)?;
    let Some(p) = p else {
        if step.stage == "done-1" || step.stage == "done-12" {
            let nxt = if step.stage == "done-1" {
                "pass 2"
            } else {
                "pass 3 (a separate session: `next DOC --pass 3`)"
            };
            eprintln!("[passes] {doc}: {}; next is {nxt}", step.stage);
            println!("{}", step.stage.to_uppercase());
        } else {
            eprintln!("[passes] {doc}: all passes done; run `tks passes reconcile --doc {doc}`");
            println!("DONE");
        }
        return Ok(0u8);
    };
    let token = sess.step_token(Some(&step)).map_err(e)?;
    eprintln!(
        "[passes] {doc}: {}{} ({}/{}); prompt {} chars (~{} tokens){}; save the answer and run: submit {doc} <file.json> [--step {token}]",
        step.stage,
        step.chunk
            .as_deref()
            .map(|c| format!(" chunk {c}"))
            .unwrap_or_default(),
        step.index,
        step.total,
        p.chars().count(),
        tks_tasks::config::estimated_tokens(p.chars().count()),
        if notes.is_empty() {
            String::new()
        } else {
            format!("; {}", notes.join("; "))
        }
    );
    println!("{p}");
    Ok(0u8)
}

fn submit_cmd(ctx: &Ctx, cmd: &str, args: &[String]) -> Result<u8, String> {
    let doc = args.first().ok_or("submit DOC FILE")?;
    let file = args.get(1).ok_or("submit DOC FILE")?;
    let scope = scope_of(args)?;
    let raw = if file == "-" {
        let mut b = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut b).map_err(|x| e(x.kind()))?;
        b
    } else {
        std::fs::read_to_string(file).map_err(|x| format!("cannot read {file}: {}", x.kind()))?
    };
    let obj = tks_validate::extract::parse_response(&raw)
        .map_err(|x| format!("cannot parse {file} as JSON: {}", x.message()))?;
    let store = if cmd == "submit" {
        ctx.ws.open_store_raw(false).map_err(e)?
    } else {
        ctx.read_store()?
    };
    // D08 (WP07): under `leases: on` the lease check, the answer files and the work-item rows are one unit under the write lock
    let unit = leases_on(ctx) && cmd == "submit";
    if unit {
        tks_store::Store::begin(&store).map_err(e)?;
    }
    let mut wrote = false;
    let done = (|| -> Result<Result<_, u8>, String> {
        let mut sess = ctx.session(doc, &store)?;
        sess.agent_guide_version =
            flag(args, "--guide-version").or_else(|| std::env::var("TKS_PASSES_GUIDE_VERSION").ok());
        let worker = worker_of(args, true);
        let tasks = if unit {
            Some(Tasks::new(&store, &ctx.ws, ctx.cfg.clone()).map_err(e)?)
        } else {
            None
        };
        let held = match &tasks {
            Some(t) => match t.cli_before_submit(&sess, &scope, &worker) {
                Ok(h) => h,
                Err(x) => {
                    eprintln!("{}", x.message);
                    return Ok(Err(1));
                }
            },
            None => None,
        };
        wrote = true;
        let res = submit(
            &sess,
            &obj,
            has(args, "--drop-invalid"),
            cmd == "check",
            &scope,
            flag(args, "--by").as_deref(),
            flag(args, "--step").as_deref(),
            &ctx.now(),
            &ctx.ws.corpus_dir.clone(),
        )
        .map_err(e)?;
        if let (Some(t), Some(h)) = (&tasks, &held)
            && let Some(note) = t
                .cli_after_submit(h, res.ok, &res.errors, &obj, &worker)
                .map_err(e)?
        {
            eprintln!("{note}");
        }
        Ok(Ok(res))
    })();
    if unit {
        if done.is_ok() || !wrote {
            if let Err(x) = tks_store::Store::commit(&store) {
                let _ = tks_store::Store::rollback(&store);
                return Err(e(x));
            }
        } else {
            let _ = tks_store::Store::rollback(&store);
        }
    }
    let res = match done? {
        Ok(r) => r,
        Err(code) => return Ok(code),
    };
    for w in &res.warnings {
        println!("warning: {w}");
    }
    for d in &res.dropped {
        println!("dropped: {}", s(d, "error"));
    }
    if !res.ok {
        println!(
            "NOT ACCEPTED ({}{}); fix and resubmit:",
            res.step.stage,
            res.step
                .chunk
                .as_deref()
                .map(|c| format!(" {c}"))
                .unwrap_or_default()
        );
        for er in &res.errors {
            println!("  - {er}");
        }
        return Ok(1);
    }
    let tail = match &res.next {
        Some(nx) if nx.stage == "done-1" || nx.stage == "done-12" => format!(
            "; {} done ({}); the next pass belongs to another session",
            if nx.stage == "done-1" {
                "pass 1"
            } else {
                "passes 1-2"
            },
            nx.stage.to_uppercase()
        ),
        Some(nx) if nx.stage != "done" => format!(
            "; next: {}{} ({}/{})",
            nx.stage,
            nx.chunk.as_deref().map(|c| format!(" {c}")).unwrap_or_default(),
            nx.index,
            nx.total
        ),
        _ => "; all passes done: run reconcile".to_string(),
    };
    println!("ok{}", if cmd == "check" { String::new() } else { tail });
    Ok(0u8)
}

fn redo_cmd(ctx: &Ctx, args: &[String]) -> Result<u8, String> {
    let doc = args.first().ok_or("redo DOC --step STEP")?;
    let store = ctx.read_store()?;
    let sess = ctx.session(doc, &store)?;
    let ids = if sess.p(&["chunks.json"]).exists() {
        sess.chunk_ids().map_err(e)?
    } else {
        Vec::new()
    };
    let pass_n = flag(args, "--pass").and_then(|p| p.parse::<i64>().ok());
    let spec = redo::parse_step_spec(
        flag(args, "--step").as_deref(),
        flag(args, "--chunk").as_deref(),
        pass_n,
        &ids,
    );
    let info = spec.map_err(|f| f.message).and_then(|(stage, cid)| {
        redo::redo_step(&sess, &stage, cid.as_deref(), &ctx.now()).map_err(|x| x.message)
    });
    match info {
        Err(m) => {
            println!("cannot redo: {m}");
            Ok(1)
        }
        Ok(info) => {
            let deps: Vec<String> = info["dependents"]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            println!(
                "reopened {} (old answer: {}); {}\nrun: next {doc}",
                s(&info, "reopened"),
                s(&info, "moved_to"),
                if deps.is_empty() {
                    "no later answer depends on it".to_string()
                } else {
                    format!(
                        "kept {} later answer(s) that depend on it, reconcile output marked STALE: {}",
                        deps.len(),
                        deps.iter().take(8).cloned().collect::<Vec<_>>().join(", ")
                    )
                }
            );
            Ok(0u8)
        }
    }
}

fn rev_of(v: &str) -> i64 {
    v.split('.').next().and_then(|r| r.parse().ok()).unwrap_or(-1)
}

fn stale_guide(ctx: &Ctx, args: &[String]) -> Result<u8, String> {
    let store = ctx.read_store()?;
    let cur = flag(args, "--min").unwrap_or_else(|| guide::current_guide_version(&ctx.ws.corpus_dir.clone()));
    let mut docs: Vec<(String, BTreeMap<String, usize>)> = Vec::new();
    let mut first: BTreeMap<String, String> = BTreeMap::new();
    for d in doc_ids(&ctx.base, None).map_err(e)? {
        let sess = ctx.session(&d, &store)?;
        if !sess.p(&["chunks.json"]).exists() {
            continue;
        }
        let mut vers: BTreeMap<String, usize> = BTreeMap::new();
        for (_, ent) in sess.step_entries().map_err(e)? {
            let v = ent
                .get("guide_version")
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
                .unwrap_or("unknown")
                .to_string();
            *vers.entry(v.clone()).or_default() += 1;
            if v != "unknown" {
                let at = ent
                    .get("answered_at")
                    .and_then(Value::as_str)
                    .filter(|a| !a.is_empty())
                    .unwrap_or("9999")
                    .to_string();
                let slot = first.entry(v).or_insert_with(|| at.clone());
                if at < *slot {
                    *slot = at;
                }
            }
        }
        docs.push((d, vers));
    }
    first.entry(cur.clone()).or_insert_with(|| "9999".into());
    let mut order: Vec<&String> = first.keys().collect();
    order.sort_by_dyn(|a, b| (rev_of(a), &first[*a], *a).cmp(&(rev_of(b), &first[*b], *b)));
    let rank: BTreeMap<&String, usize> = order.iter().enumerate().map(|(i, v)| (*v, i)).collect_btree();
    let cur_rank = rank.get(&cur).copied().unwrap_or(0);
    let mut out = Vec::new();
    for (d, vers) in &docs {
        let older = vers
            .keys()
            .any(|v| v != "unknown" && *v != cur && rank.get(v).map_or(-1, |r| *r as i64) < cur_rank as i64);
        if older || vers.get("unknown").copied().unwrap_or(0) > 0 {
            out.push((d, vers));
        }
    }
    println!(
        "documents answered under a guide older than {cur} (or an unrecorded one): {}",
        out.len()
    );
    for (d, vers) in out {
        let l: Vec<String> = vers.iter().map(|(v, k)| format!("{v}={k}")).collect();
        println!("  {d}: {}", l.join(", "));
    }
    Ok(0u8)
}

fn terms(ctx: &Ctx, args: &[String]) -> Result<u8, String> {
    let store = ctx.read_store()?;
    for i in doc_ids(&ctx.base, flag(args, "--doc").as_deref()).map_err(e)? {
        let sess = ctx.session(&i, &store)?;
        let t = if sess.p(&["chunks.json"]).exists() {
            sess.indexes().map_err(e)?.0
        } else {
            serde_json::Map::new()
        };
        println!("## {i}: {} term(s)", t.len());
        for ent in t.values() {
            let kind = ent
                .get("kind_guess")
                .and_then(Value::as_str)
                .filter(|k| !k.is_empty())
                .unwrap_or("unknown");
            let form = ent
                .get("definition_form")
                .and_then(Value::as_str)
                .filter(|f| !f.is_empty())
                .map(|f| format!(" [{f}]"))
                .unwrap_or_default();
            let d = ent
                .get("definition")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|d| !d.is_empty())
                .unwrap_or("no definition yet");
            let exp = ent
                .get("expansion")
                .and_then(Value::as_str)
                .filter(|x| !x.is_empty())
                .map(|x| format!(" (expansion: {x})"))
                .unwrap_or_default();
            let alt = ent
                .get("alternates")
                .and_then(Value::as_array)
                .filter(|a| !a.is_empty())
                .map(|a| {
                    let l: Vec<String> = a
                        .iter()
                        .take(2)
                        .map(|x| {
                            format!(
                                "\"{}\" ({})",
                                s(x, "definition").chars().take(80).collect::<String>(),
                                s(x, "chunk")
                            )
                        })
                        .collect();
                    format!(" | alternate: {}", l.join(" / "))
                })
                .unwrap_or_default();
            let seen = ent.get("seen").and_then(Value::as_array).map_or(0, Vec::len);
            println!(
                "- {} ({kind}){form}: {}{exp}{alt}  [first {}, seen in {seen}]",
                s(ent, "term"),
                d.chars().take(160).collect::<String>(),
                s(ent, "first_chunk")
            );
        }
    }
    Ok(0u8)
}

fn derive(ctx: &Ctx, args: &[String]) -> Result<u8, String> {
    let store = ctx.read_store()?;
    let examples: usize = flag(args, "--examples").and_then(|x| x.parse().ok()).unwrap_or(0);
    for i in doc_ids(&ctx.base, flag(args, "--doc").as_deref()).map_err(e)? {
        let sess = ctx.session(&i, &store)?;
        if !sess.p(&["chunks.json"]).exists() {
            println!("{i}: no passes state; skipped");
            continue;
        }
        let res =
            compute_reconciled(&sess, ctx.ws.policies.derive, Some(true), true).map_err(|x| match x {
                SidecarError::Other(er) => er.message,
                SidecarError::DueGuard(g) => g.to_string(),
            })?;
        print_derived(&i, &res["derived"], examples);
        if !has(args, "--dry-run") {
            write_reconciled(&sess, &ctx.base, &res).map_err(e)?;
        }
    }
    if !has(args, "--dry-run") {
        println!(
            "wrote {}",
            ctx.base.join("responses").join("batch-passes.json").display()
        );
    }
    Ok(0u8)
}

fn counts_line(m: &Value) -> String {
    let mut v: Vec<(String, i64)> = m
        .as_object()
        .map(|o| {
            o.iter()
                .map(|(k, x)| (k.clone(), x.as_i64().unwrap_or(0)))
                .collect()
        })
        .unwrap_or_default();
    v.sort_dyn();
    v.iter()
        .map(|(k, x)| format!("{k}={x}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn print_derived(doc: &str, d: &Value, examples: usize) {
    let facts = d["facts"].as_array().cloned().unwrap_or_default();
    let mut by_pred: BTreeMap<String, usize> = BTreeMap::new();
    for f in &facts {
        *by_pred.entry(s(f, "predicate")).or_default() += 1;
    }
    let mut head = format!("derived {} fact(s)", facts.len());
    if !by_pred.is_empty() {
        head.push_str(&format!(
            " ({})",
            by_pred
                .iter()
                .map(|(k, v)| format!("{k} {v}"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let fired = counts_line(&d["fired"]);
    let sk = counts_line(&d["skipped"]);
    println!(
        "{doc}: {head}; rules fired: {}{}",
        if fired.is_empty() {
            "none".to_string()
        } else {
            fired
        },
        if sk.is_empty() {
            String::new()
        } else {
            format!("; skipped: {sk}")
        }
    );
    let items = d["items"].as_array().cloned().unwrap_or_default();
    let take = if examples == 0 { items.len() } else { examples };
    for it in items.iter().take(take) {
        let f = &it["fact"];
        let q: String = tks_chunker::norm_ws(f["quote"].as_str().unwrap_or(""))
            .chars()
            .take(110)
            .collect();
        println!(
            "  [{}] {:<11} {} {} {}   <- {}  quote: \"{q}\"",
            s(it, "rule"),
            s(f, "assertion_mode"),
            s(f, "subject"),
            s(f, "predicate"),
            s(f, "object"),
            s(f, "derived_from")
        );
    }
}

fn recs_of(res: &Value) -> Vec<Value> {
    res["records"].as_array().cloned().unwrap_or_default()
}

fn plain_records(ctx: &Ctx, sess: &Session<'_>, apply_fixes: bool) -> Result<Vec<Value>, String> {
    compute_reconciled(sess, ctx.ws.policies.derive, Some(false), apply_fixes)
        .map(|r| recs_of(&r))
        .map_err(|x| match x {
            SidecarError::Other(er) => er.message,
            SidecarError::DueGuard(g) => g.to_string(),
        })
}

fn fixowners(ctx: &Ctx, args: &[String]) -> Result<u8, String> {
    let store = ctx.read_store()?;
    let dry = has(args, "--dry-run");
    let mut rows: Vec<Value> = Vec::new();
    for d in ctx.target_docs(args)? {
        let sess = ctx.session(&d, &store)?;
        if !sess.p(&["chunks.json"]).exists() {
            continue;
        }
        let recs = plain_records(ctx, &sess, false)?;
        let res = analyse::fix_analyse(&sess, &recs).map_err(|f| f.message)?;
        if res.items == 0 {
            continue;
        }
        rows.push(
            json!({"doc": d, "sections": res.sections, "items": res.items, "mapped": res.mapped,
                         "corrected": res.corrected, "unverified": res.unverified, "samples": res.samples}),
        );
        if !dry {
            analyse::write_owner_fixes(&sess, &res.fixes, &["layout", "unverified"])
                .map_err(|x| e(x.kind()))?;
        }
        println!(
            "{d}: {} section(s), {} item lines, {} records mapped, {} corrected, {} unverified{}",
            res.sections,
            res.items,
            res.mapped,
            res.corrected,
            res.unverified,
            if dry { "  [dry run]" } else { "" }
        );
    }
    let md = tks_owner_rule::audit_markdown(&rows, dry);
    let report = ctx.ws.corpus_dir.clone().join("owner_audit.md");
    if dry {
        println!("{md}");
    } else {
        std::fs::write(&report, &md).map_err(|x| e(x.kind()))?;
        println!(
            "report: {}\nnext: reconcile --doc ID for each document above (TKS_AUTO=0) writes the corrected owners",
            report.display()
        );
    }
    Ok(0u8)
}

fn backup(sess: &Session<'_>, side: &Path, dir: &Path, name: &str) -> Result<(), String> {
    if side.exists() {
        std::fs::create_dir_all(dir).map_err(|x| e(x.kind()))?;
        std::fs::copy(side, dir.join(format!("{}.{name}.json", sess.doc_id))).map_err(|x| e(x.kind()))?;
    }
    Ok(())
}

/// Per channel, `(doc, statements)` of each of its documents.
type ChannelStatements = BTreeMap<String, Vec<(String, Vec<tks_threads::Statement>)>>;

/// The status statements of every document of the channels the target documents were pulled from (WX-4), per channel:
/// `(doc, statements)`. A document without a `Channel:` header has none.
fn channel_statements(ctx: &Ctx, targets: &[String]) -> Result<ChannelStatements, String> {
    let mut want: BTreeSet<String> = BTreeSet::new();
    for d in targets {
        if let Ok((_, text)) = ctx.env().doc(d)
            && let Some(c) = tks_threads::channel_of(&text)
        {
            want.insert(c);
        }
    }
    let mut out = ChannelStatements::new();
    if want.is_empty() {
        return Ok(out);
    }
    for d in doc_ids(&ctx.base, None).map_err(e)? {
        let Ok((meta, text)) = ctx.env().doc(&d) else {
            continue;
        };
        let Some(c) = tks_threads::channel_of(&text).filter(|c| want.contains(c)) else {
            continue;
        };
        let st = tks_threads::status_statements_of(&text, &meta);
        out.entry(c).or_default().push((d, st));
    }
    Ok(out)
}

/// `passes threadrows [--doc ID]... [--all] [--dry-run] [--backup-dir DIR]` (DECISIONS RX-12): the structure-based rows of
/// `tks_threads` for each document, written to `thread_rows.json` (reconcile applies it after every other sidecar; delete
/// it to undo). The records it reads are the reconciled ones with the other sidecars applied, never its own.
fn threadrows_cmd(ctx: &Ctx, args: &[String]) -> Result<u8, String> {
    let store = ctx.read_store()?;
    let dry = has(args, "--dry-run");
    let which = "thread_rows";
    let bdir = flag(args, "--backup-dir").map_or_else(|| ctx.base.join("backup").join(which), PathBuf::from);
    let tagline = if dry { "  [dry run]" } else { "" };
    let mut tot: BTreeMap<String, usize> = BTreeMap::new();
    let mut docs_n = 0usize;
    let targets = ctx.target_docs(args)?;
    // WX-5: the status lines run only when the workspace switches them on
    let lines = ctx.ws.policies.status_lines;
    let channels = if lines {
        channel_statements(ctx, &targets)?
    } else {
        ChannelStatements::new()
    };
    for d in targets {
        let sess = ctx.session(&d, &store)?;
        if !sess.p(&["chunks.json"]).exists() {
            continue;
        }
        let mut recs = plain_records(ctx, &sess, false)?;
        tks_passes::sidecar::owner_fixes(&sess, &mut recs).map_err(e)?;
        tks_passes::sidecar::owner_infer(&sess, &mut recs).map_err(e)?;
        tks_passes::sidecar::stated_by(&sess, &mut recs).map_err(e)?;
        let prior: Vec<tks_threads::Statement> = tks_threads::channel_of(&sess.text)
            .and_then(|c| channels.get(&c))
            .map(|list| {
                list.iter()
                    .filter(|(doc, _)| *doc != d)
                    .flat_map(|(_, st)| st.iter().cloned())
                    .collect()
            })
            .unwrap_or_default();
        let res = tks_threads::analyse_with(&sess.text, &sess.meta, &recs, lines.then_some(prior.as_slice()));
        for (k, v) in &res.counts {
            *tot.entry((*k).to_string()).or_default() += v;
        }
        if !res.fixes.is_empty() {
            docs_n += 1;
            let c: Vec<String> = res
                .counts
                .iter()
                .filter(|(k, _)| !k.ends_with("_covered"))
                .map(|(k, v)| format!("{k}={v}"))
                .collect();
            println!("{d}: {} message(s): {}{tagline}", res.messages, c.join(", "));
        }
        if dry {
            continue;
        }
        let side = sess.p(&[tks_threads::FILE]);
        backup(&sess, &side, &bdir, which)?;
        if res.fixes.is_empty() {
            let _ = std::fs::remove_file(&side);
        } else {
            analyse::write_sidecar(
                &sess,
                tks_threads::FILE,
                Some((tks_threads::RULE, tks_threads::VERSION)),
                &res.fixes,
            )
            .map_err(|x| e(x.kind()))?;
        }
    }
    let wrote = if dry {
        "  [dry run: nothing written]"
    } else {
        "  [sidecars written]"
    };
    let all: Vec<String> = tot.iter().map(|(k, v)| format!("{k}={v}")).collect();
    println!(
        "TOTAL: {docs_n} document(s) with thread rows or repairs: {}{wrote}",
        all.join(", ")
    );
    if !dry {
        println!(
            "next: reconcile (TKS_AUTO=0) applies the sidecars; `thread_rows.json` is the whole step, delete it to undo"
        );
    }
    Ok(0)
}

#[allow(clippy::too_many_lines)]
fn sidecar_cmd(ctx: &Ctx, which: &str, args: &[String]) -> Result<u8, String> {
    let store = ctx.read_store()?;
    let dry = has(args, "--dry-run");
    let bdir = flag(args, "--backup-dir").map_or_else(|| ctx.base.join("backup").join(which), PathBuf::from);
    let file = format!("{which}.json");
    let mut tot: BTreeMap<&str, i64> = BTreeMap::new();
    let mut skipped: BTreeMap<String, i64> = BTreeMap::new();
    let mut by: BTreeMap<String, i64> = BTreeMap::new();
    let (mut before, mut after): (BTreeMap<String, i64>, BTreeMap<String, i64>) =
        (BTreeMap::new(), BTreeMap::new());
    let (mut guard_bad, mut guard_docs) = (0usize, 0usize);
    let tagline = if dry { "  [dry run]" } else { "" };
    for d in ctx.target_docs(args)? {
        let sess = ctx.session(&d, &store)?;
        if !sess.p(&["chunks.json"]).exists() {
            continue;
        }
        let mut recs = plain_records(ctx, &sess, false)?;
        let side = sess.p(&[&file]);
        match which {
            "owner_infer" => {
                tks_passes::sidecar::owner_fixes(&sess, &mut recs).map_err(e)?;
                let res = analyse::infer_analyse(&sess, &recs).map_err(|f| f.message)?;
                let mut simulated = recs.clone();
                let fixes: Vec<Value> = res["fixes"].as_array().cloned().unwrap_or_default();
                tks_owner_rule::infer::apply_fixes(&mut simulated, &fixes, &sess.meta, &sess.text)
                    .map_err(|f| f.message)?;
                add_cov(&mut before, &tks_owner_rule::infer::coverage(&recs));
                add_cov(&mut after, &tks_owner_rule::infer::coverage(&simulated));
                for k in [
                    "blocks",
                    "records",
                    "action_records",
                    "inferred",
                    "tbd",
                    "due_anchored",
                ] {
                    *tot.entry(k).or_default() += n(&res, k);
                }
                for (k, v) in res["skipped"].as_object().into_iter().flatten() {
                    *skipped.entry(k.clone()).or_default() += v.as_i64().unwrap_or(0);
                }
                let note = res["skipped_document"]
                    .as_str()
                    .map(|x| format!("; document skipped ({x})"))
                    .unwrap_or_default();
                if n(&res, "blocks") > 0 || n(&res, "tbd") > 0 || !note.is_empty() {
                    let nots = if res["skipped"].as_object().is_some_and(|o| !o.is_empty()) {
                        format!("; not inferred: {}", counts_in_order(&res["skipped"]))
                    } else {
                        String::new()
                    };
                    println!(
                        "{d}: {} block(s), {} action record(s): {} owner(s) inferred, {} tbd, {} relative due(s) anchored{nots}{note}{tagline}",
                        n(&res, "blocks"),
                        n(&res, "action_records"),
                        n(&res, "inferred"),
                        n(&res, "tbd"),
                        n(&res, "due_anchored")
                    );
                }
                if dry {
                    continue;
                }
                backup(&sess, &side, &bdir, which)?;
                if fixes.is_empty() {
                    let _ = std::fs::remove_file(&side);
                } else {
                    analyse::write_sidecar(
                        &sess,
                        &file,
                        Some((
                            tks_owner_rule::infer::INFER_RULE,
                            tks_owner_rule::infer::INFER_BASIS_VERSION,
                        )),
                        &fixes,
                    )
                    .map_err(|x| e(x.kind()))?;
                }
            }
            "stated_by" => {
                tks_passes::sidecar::owner_fixes(&sess, &mut recs).map_err(e)?;
                let res = analyse::stated_analyse(&sess, &recs);
                for k in ["blocks", "records", "stated"] {
                    *tot.entry(k).or_default() += n(&res, k);
                }
                for (k, v) in res["skipped"].as_object().into_iter().flatten() {
                    *skipped.entry(k.clone()).or_default() += v.as_i64().unwrap_or(0);
                }
                let note = res["skipped_document"]
                    .as_str()
                    .map(|x| format!("; document skipped ({x})"))
                    .unwrap_or_default();
                if n(&res, "blocks") > 0 || !note.is_empty() {
                    let nots = if res["skipped"].as_object().is_some_and(|o| !o.is_empty()) {
                        format!("; not set: {}", counts_in_order(&res["skipped"]))
                    } else {
                        String::new()
                    };
                    println!(
                        "{d}: {} block(s), {} record(s): stated_by set on {}{nots}{note}{tagline}",
                        n(&res, "blocks"),
                        n(&res, "records"),
                        n(&res, "stated")
                    );
                }
                if dry {
                    continue;
                }
                let fixes: Vec<Value> = res["fixes"].as_array().cloned().unwrap_or_default();
                backup(&sess, &side, &bdir, which)?;
                if fixes.is_empty() {
                    let _ = std::fs::remove_file(&side);
                } else {
                    analyse::write_sidecar(
                        &sess,
                        &file,
                        Some((
                            tks_owner_rule::stated::STATED_RULE,
                            tks_owner_rule::stated::STATED_BASIS_VERSION,
                        )),
                        &fixes,
                    )
                    .map_err(|x| e(x.kind()))?;
                }
            }
            _ => {
                tks_passes::sidecar::owner_fixes(&sess, &mut recs).map_err(e)?;
                tks_passes::sidecar::owner_infer(&sess, &mut recs).map_err(e)?;
                let res = analyse::due_analyse(&sess, &recs).map_err(|f| f.message)?;
                if !res.guard.is_empty() {
                    guard_bad += res.guard.len();
                    guard_docs += 1;
                    eprintln!(
                        "ERROR {d}: {} existing due(s) would change (guard); no sidecar is written for this document",
                        res.guard.len()
                    );
                    continue;
                }
                for (k, v) in [
                    ("records", res.records),
                    ("null_due", res.null_due),
                    ("resolved", res.resolved),
                    ("period", res.period),
                ] {
                    *tot.entry(k).or_default() += i64::try_from(v).unwrap_or(0);
                }
                for (k, v) in &res.skipped {
                    *skipped.entry(k.clone()).or_default() += i64::try_from(*v).unwrap_or(0);
                }
                for (k, v) in &res.by_basis {
                    *by.entry(k.clone()).or_default() += i64::try_from(*v).unwrap_or(0);
                }
                if res.resolved > 0 || res.period > 0 {
                    let nots = if res.skipped.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "; not: {}",
                            res.skipped
                                .iter()
                                .map(|(k, v)| format!("{k}={v}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    };
                    let eg = res
                        .samples
                        .first()
                        .map(|x| format!("; e.g. {x}"))
                        .unwrap_or_default();
                    println!(
                        "{d}: {} record(s) without a due: {} resolved, {} period flag(s){nots}{eg}{tagline}",
                        res.null_due, res.resolved, res.period
                    );
                }
                if dry {
                    continue;
                }
                backup(&sess, &side, &bdir, which)?;
                if res.fixes.is_empty() {
                    let _ = std::fs::remove_file(&side);
                } else {
                    analyse::write_sidecar(
                        &sess,
                        &file,
                        Some((
                            tks_owner_rule::due_resolve::RULE,
                            tks_owner_rule::due_resolve::RULE_VERSION,
                        )),
                        &res.fixes,
                    )
                    .map_err(|x| e(x.kind()))?;
                }
            }
        }
    }
    let t = |k: &str| tot.get(k).copied().unwrap_or(0);
    let wrote = if dry {
        "  [dry run: nothing written]"
    } else {
        "  [sidecars written]"
    };
    match which {
        "owner_infer" => {
            println!(
                "TOTAL: {} correspondence block(s); {} owner(s) inferred of {} action record(s), {} tbd, {} relative due(s) anchored{wrote}",
                t("blocks"),
                t("inferred"),
                t("action_records"),
                t("tbd"),
                t("due_anchored")
            );
            if !skipped.is_empty() {
                println!(
                    "not inferred (action records without an owner): {}",
                    skipped
                        .iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            println!("before: {}", coverage_line(&json!(before)));
            println!("after:  {}", coverage_line(&json!(after)));
            if !dry {
                println!(
                    "next: reconcile (TKS_AUTO=0) applies the sidecars; `owner_infer.json` is the whole inference, delete it to undo"
                );
            }
        }
        "stated_by" => {
            println!(
                "TOTAL: {} correspondence block(s); stated_by set on {} of {} record(s){wrote}",
                t("blocks"),
                t("stated"),
                t("records")
            );
            if !skipped.is_empty() {
                println!(
                    "not set: {}",
                    skipped
                        .iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            if !dry {
                println!(
                    "next: reconcile (TKS_AUTO=0) applies the sidecars; `stated_by.json` is the whole step, delete it to undo"
                );
            }
        }
        _ => {
            println!(
                "TOTAL: {} due(s) resolved, {} period flag(s), of {} record(s) without a due ({} records){wrote}",
                t("resolved"),
                t("period"),
                t("null_due"),
                t("records")
            );
            if !by.is_empty() {
                println!(
                    "by anchor: {}",
                    by.iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            if !skipped.is_empty() {
                println!(
                    "not resolved (records without a due): {}",
                    skipped
                        .iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            if guard_bad > 0 {
                eprintln!(
                    "ERROR: due guard: {guard_bad} existing due(s) in {guard_docs} document(s) would be changed by the sidecar; the due step never overrides an existing due"
                );
                return Ok(2);
            }
            println!(
                "due guard: 0 existing dues changed{}",
                if dry {
                    ""
                } else {
                    "; next: reconcile (TKS_AUTO=0) applies the sidecars; `due_resolve.json` is the whole step, delete it to undo"
                }
            );
        }
    }
    Ok(0u8)
}

fn counts_in_order(m: &Value) -> String {
    m.as_object()
        .map(|o| {
            o.iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

fn ownercheck(ctx: &Ctx, args: &[String]) -> Result<u8, String> {
    let store = ctx.read_store()?;
    let (apply, dry) = (has(args, "--apply"), has(args, "--dry-run"));
    let mut groups: BTreeMap<String, String> = BTreeMap::new();
    if let Some(g) = flag(args, "--groups") {
        let raw = std::fs::read_to_string(&g).map_err(|x| format!("cannot read {g}: {}", x.kind()))?;
        let led: Value = tks_core::json::parse_str(&raw).map_err(e)?;
        for (name, v) in led.get("groups").and_then(Value::as_object).into_iter().flatten() {
            for doc in v.get("docs").and_then(Value::as_array).into_iter().flatten() {
                if let Some(d) = doc.as_str() {
                    groups.insert(d.to_string(), name.clone());
                }
            }
        }
    }
    #[derive(Default)]
    struct G {
        docs: usize,
        owners: usize,
        nulled: usize,
        examples: Vec<(String, String)>,
    }
    let mut per: BTreeMap<String, G> = BTreeMap::new();
    let reg = tks_engine::registry::StoreRegistry::new(&store);
    for d in ctx.target_docs(args)? {
        let sess = ctx.session(&d, &store)?;
        if !sess.p(&["chunks.json"]).exists() {
            continue;
        }
        let recs = plain_records(ctx, &sess, true)?;
        let meta_text = sess
            .chunking()
            .map_err(e)?
            .value
            .get("meta_text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let hdr = tks_owner_rule::metadata_header_text(&sess.text, &meta_text, 40);
        let chunks = sess.chunks().map_err(e)?;
        let (mut fixes, mut n_owners) = (Vec::<Value>::new(), 0usize);
        for r in &recs {
            let owner = r.get("owner").and_then(Value::as_str).filter(|o| !o.is_empty());
            if owner.is_none()
                || r.get("owner_inferred_author")
                    .is_some_and(tks_core::pyval::truthy)
            {
                continue;
            }
            let owner = owner.unwrap_or_default();
            n_owners += 1;
            let ids: Vec<String> = tks_owner_rule::record_sources(r);
            let scope: Vec<String> = ids
                .iter()
                .filter_map(|c| chunks.iter().find(|k| &k.id == c))
                .map(|k| sess.ctext(k))
                .collect();
            let scope = scope.join("\n");
            if !scope.is_empty() && !tks_owner_rule::owner_supported(owner, &scope, &hdr, Some(&reg)) {
                let q: String = tks_chunker::norm_ws(r.get("quote").and_then(Value::as_str).unwrap_or(""))
                    .chars()
                    .take(100)
                    .collect();
                fixes.push(json!({"key": tks_owner_rule::fix_key(r).map_err(|f| f.message)?, "kind": "owner_not_in_chunk", "old_owner": owner, "quote": q}));
            }
        }
        let g = per
            .entry(groups.get(&d).cloned().unwrap_or_else(|| "-".into()))
            .or_default();
        g.docs += 1;
        g.owners += n_owners;
        g.nulled += fixes.len();
        g.examples
            .extend(fixes.iter().take(2).map(|f| (d.clone(), s(f, "old_owner"))));
        if apply && !dry {
            analyse::write_owner_fixes(&sess, &fixes, &["owner_not_in_chunk"]).map_err(|x| e(x.kind()))?;
        }
    }
    let tot_o: usize = per.values().map(|g| g.owners).sum();
    let tot_n: usize = per.values().map(|g| g.nulled).sum();
    let mut keys: Vec<&String> = per.keys().collect();
    keys.sort_by_key_dyn(|k| (k.as_str() == "-", k.parse::<i64>().unwrap_or(0)));
    for k in keys {
        let g = &per[k];
        let eg = if g.examples.is_empty() {
            String::new()
        } else {
            let l: Vec<String> = g
                .examples
                .iter()
                .take(3)
                .map(|(d, o)| format!("('{d}', '{o}')"))
                .collect();
            format!("  e.g. [{}]", l.join(", "))
        };
        println!(
            "group {k}: {} docs, {} owners, would null {}{eg}",
            g.docs, g.owners, g.nulled
        );
    }
    let pct = if tot_o > 0 {
        100.0 * tot_n as f64 / tot_o as f64
    } else {
        0.0
    };
    println!(
        "TOTAL: {tot_o} owners, would null {tot_n} ({pct:.1}%){}",
        if apply && !dry {
            "  [applied to the sidecars]"
        } else {
            ""
        }
    );
    reg.check().map_err(e)?;
    Ok(0u8)
}

/// The text of a `SystemExit(str)` the reference raises (a refusal of a command): Python prints it on stderr and exits 1; a harness
/// that catches `SystemExit` sees the exception instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemExitStr(pub String);

/// `tks passes ARGV` on `ws`, telling a `SystemExit(str)` apart: `Ok(status)` when the command ended normally (argparse errors and
/// `--help` included: their status, their text on the streams), `Err(SystemExitStr(text))` when it ended with `SystemExit(text)`; the
/// text is NOT written to `err` (what the command printed before is). [`run_on`] is this with the text on `err` and status 1.
pub fn run(
    ws: &Workspace,
    argv: &[String],
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> Result<i32, SystemExitStr> {
    OUT.with(|b| b.borrow_mut().clear());
    ERR.with(|b| b.borrow_mut().clear());
    let res = run_cmd(ws, argv);
    let _ = out.write_all(&OUT.with(|b| std::mem::take(&mut *b.borrow_mut())));
    let _ = err.write_all(&ERR.with(|b| std::mem::take(&mut *b.borrow_mut())));
    let _ = out.flush();
    let _ = err.flush();
    res.map(i32::from).map_err(SystemExitStr)
}

/// `tks passes ARGV` on `ws` (its policies, clock and paths): what the command prints goes to `out` / `err`; returns the exit status.
/// A refusal (`SystemExit(str)`) is its message on `err` and status 1, as the binary reports it.
pub fn run_on(
    ws: &Workspace,
    argv: &[String],
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> i32 {
    match run(ws, argv, out, err) {
        Ok(c) => c,
        Err(SystemExitStr(m)) => {
            let _ = writeln!(err, "{m}");
            let _ = err.flush();
            1
        }
    }
}
