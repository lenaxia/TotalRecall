//! `tks agent ...`: the command line of Level 2 (`python3 -m tks_agent ...`), same commands, flags, texts and exit codes.
//!
//! ```text
//! tks agent [--config F] [--workspace D] [--url U] [--state-dir D] [--verbose] [--json] COMMAND ...
//!   init WORKSPACE [--seed seed.json] | add SOURCE [--kind K] [--date D] [--title T] [--flag F]... [--external-key K] [--json]
//!   ingest PATH... [--date D] [--fidelity F] [--flag F]... [--key-root D]
//!   run [PATH...] [--date D] [--fidelity F] [--flag F]... [--key-root D] [--dry-run] [--no-reconcile] [--no-postpass] BUDGETS
//!   drain BUDGETS | next --as ID [...] | answer --as ID FILE... [...] | status
//!   review-pack N [--kind K] [--out DIR] [--min-docs M] | review-apply INDEX ANSWERS [--dry-run] | review [N] [--dry-run] [--min-docs M]
//! BUDGETS: --max-steps N --max-chars N --max-tokens N --max-wall S --workers N --docs ID... --allow-hr (a no-op since HR-0) --debug-dir D --wait-for-leases
//! ```
//! Exit codes: 0 done, 1 unexpected failure, 2 refused (configuration, safety), 3 partial.

use serde_json::{Value, json};
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tks_core::SortDyn;
use tks_pull::pyjson::{py_str, str_or_empty, truthy};

use crate::add::{self as ADD, AddArgs};
use crate::client::L1;
use crate::config::{AgentConfig, expand_user, load_config, process_env};
use crate::drain::{Drain, DrainOptions, EXTRACTION_KINDS, REVIEW_KIND};
use crate::pipeline::{PipeError, Pipeline, read_json};
use crate::pull::{self as PULL, py_repr};
use crate::runlog::ProgressLog;
use crate::transports::{ConfigError, ModelTransport, NoTransport};

pub const EXIT_OK: u8 = 0;
pub const EXIT_FAIL: u8 = 1;
pub const EXIT_REFUSED: u8 = 2;
pub const EXIT_PARTIAL: u8 = 3;

/// The parsed command line (the flags of the reference's argparse parser).
#[derive(Debug, Default, Clone)]
#[allow(clippy::struct_excessive_bools)]
pub struct Args {
    pub config: Option<String>,
    pub workspace: Option<String>,
    pub url: Option<String>,
    pub state_dir: Option<String>,
    pub verbose: bool,
    pub json: bool,
    pub cmd: String,
    pub positional: Vec<String>,
    pub date: Option<String>,
    pub fidelity: Option<String>,
    pub flags: Vec<String>,
    pub key_root: Option<String>,
    pub dry_run: bool,
    pub no_reconcile: bool,
    pub no_postpass: bool,
    pub max_steps: Option<i64>,
    pub max_chars: Option<i64>,
    pub max_tokens: Option<i64>,
    pub max_wall: Option<f64>,
    pub workers: Option<i64>,
    pub docs: Option<Vec<String>>,
    pub debug_dir: Option<String>,
    pub wait_for_leases: bool,
    pub kind: Option<String>,
    pub title: Option<String>,
    pub external_key: Option<String>,
    pub answerer: Option<String>,
    /// D11: `run` / `drain --daily-run ID`: each drain round refreshes that daily run's lock.
    pub daily_run: Option<String>,
    pub dir: Option<String>,
    pub max_items: i64,
    pub print_prompts: bool,
    pub role: String,
    pub item: Option<String>,
    pub no_next: bool,
    pub seed: Option<String>,
    pub out: Option<String>,
    /// RP-2: the stage `redo` reopens (default pass2)
    pub stage: Option<String>,
    /// RP-2: `redo --vanished`: the prune after the reconcile removes the vanished rows too
    pub vanished: bool,
    /// tests: the workspace clock (in-process Level 1) is read from this file, as `tks serve --clock-file`
    pub clock_file: Option<String>,
    /// SG-5: `review-pack` / `review --min-docs N`: the review focused on names in N+ documents or likely variants
    pub min_docs: i64,
}

const COMMANDS: [&str; 13] = [
    "add",
    "next",
    "answer",
    "init",
    "ingest",
    "run",
    "drain",
    "status",
    "review-pack",
    "review-apply",
    "review",
    "help",
    "redo",
];

/// The reference's argparse usage of the main parser (prog `tks_agent`, 80 columns), as it prints it on an error.
fn usage() -> String {
    "usage: tks_agent [-h] [--config CONFIG] [--workspace WORKSPACE] [--url URL]\n                 [--state-dir STATE_DIR] [--verbose] [--json]\n                 {add,next,answer,init,ingest,run,drain,status,review-pack,review-apply,review}\n                 ...".into()
}

/// `repr(str)` as argparse prints a choice.
fn py_q(s: &str) -> String {
    py_repr(&json!(s))
}

/// Parse `argv` (after `tks agent`); `Err` is the argparse error text (exit 2).
#[allow(clippy::too_many_lines)]
pub fn parse(argv: &[String]) -> Result<Args, String> {
    let mut a = Args {
        max_items: 5,
        role: "any".into(),
        ..Args::default()
    };
    let mut it = argv.iter().peekable();
    let need =
        |it: &mut std::iter::Peekable<std::slice::Iter<'_, String>>, name: &str| -> Result<String, String> {
            it.next()
                .cloned()
                .ok_or_else(|| format!("argument {name}: expected one argument"))
        };
    while let Some(x) = it.next() {
        match x.as_str() {
            "--config" => a.config = Some(need(&mut it, "--config")?),
            "--workspace" => a.workspace = Some(need(&mut it, "--workspace")?),
            "--url" => a.url = Some(need(&mut it, "--url")?),
            "--state-dir" => a.state_dir = Some(need(&mut it, "--state-dir")?),
            "--verbose" => a.verbose = true,
            "--json" => a.json = true,
            c if COMMANDS.contains(&c) => {
                a.cmd = c.to_string();
                break;
            }
            "--clock-file" => a.clock_file = Some(need(&mut it, "--clock-file")?),
            other => {
                let choices: Vec<String> = COMMANDS
                    .iter()
                    .filter(|c| **c != "help" && **c != "redo") // RP-2: redo is not a choice of the reference's parser
                    .map(|c| py_q(c))
                    .collect();
                return Err(format!(
                    "argument cmd: invalid choice: {} (choose from {})",
                    py_q(other),
                    choices.join(", ")
                ));
            }
        }
    }
    if a.cmd.is_empty() {
        return Err("the following arguments are required: cmd".into());
    }
    let cmd = a.cmd.clone();
    let budgets = matches!(cmd.as_str(), "run" | "drain");
    let int = |s: String, name: &str| {
        s.parse::<i64>()
            .map_err(|_| format!("argument {name}: invalid int value: {s:?}"))
    };
    while let Some(x) = it.next() {
        let x = x.as_str();
        match x {
            "--date" if matches!(cmd.as_str(), "add" | "ingest" | "run") => a.date = Some(need(&mut it, x)?),
            "--fidelity" if matches!(cmd.as_str(), "ingest" | "run") => a.fidelity = Some(need(&mut it, x)?),
            "--flag" if matches!(cmd.as_str(), "add" | "ingest" | "run") => a.flags.push(need(&mut it, x)?),
            "--key-root" if matches!(cmd.as_str(), "ingest" | "run") => a.key_root = Some(need(&mut it, x)?),
            "--dry-run" if matches!(cmd.as_str(), "run" | "review-apply" | "review") => a.dry_run = true,
            "--no-reconcile" if cmd == "run" => a.no_reconcile = true,
            "--no-postpass" if cmd == "run" => a.no_postpass = true,
            "--max-steps" if budgets => a.max_steps = Some(int(need(&mut it, x)?, x)?),
            "--max-chars" if budgets => a.max_chars = Some(int(need(&mut it, x)?, x)?),
            "--max-tokens" if budgets => a.max_tokens = Some(int(need(&mut it, x)?, x)?),
            "--max-wall" if budgets => {
                let v = need(&mut it, x)?;
                a.max_wall = Some(
                    v.parse()
                        .map_err(|_| format!("argument --max-wall: invalid float value: {v:?}"))?,
                );
            }
            "--workers" if budgets => a.workers = Some(int(need(&mut it, x)?, x)?),
            "--docs" if budgets || matches!(cmd.as_str(), "next" | "answer" | "redo") => {
                let mut d = Vec::new();
                while let Some(n) = it.peek() {
                    if n.starts_with("--") {
                        break;
                    }
                    d.push((*n).clone());
                    it.next();
                }
                a.docs = Some(d);
            }
            // HR-0: `--allow-hr` is accepted (SOP lines still parse) and changes nothing: no document is withheld for HR terms
            "--allow-hr" if budgets || matches!(cmd.as_str(), "next" | "answer") => {}
            "--debug-dir" if budgets => a.debug_dir = Some(need(&mut it, x)?),
            "--wait-for-leases" if budgets => a.wait_for_leases = true,
            "--daily-run" if budgets => a.daily_run = Some(need(&mut it, x)?),
            "--kind" if matches!(cmd.as_str(), "add" | "review-pack") => a.kind = Some(need(&mut it, x)?),
            "--title" if cmd == "add" => a.title = Some(need(&mut it, x)?),
            "--external-key" if cmd == "add" => a.external_key = Some(need(&mut it, x)?),
            "--json" if cmd == "add" => a.json = true,
            "--as" if matches!(cmd.as_str(), "next" | "answer") => a.answerer = Some(need(&mut it, x)?),
            "--dir" if matches!(cmd.as_str(), "next" | "answer") => a.dir = Some(need(&mut it, x)?),
            "--max" if matches!(cmd.as_str(), "next" | "answer") => a.max_items = int(need(&mut it, x)?, x)?,
            "--print" if matches!(cmd.as_str(), "next" | "answer") => a.print_prompts = true,
            "--role" if matches!(cmd.as_str(), "next" | "answer") => {
                let r = need(&mut it, x)?;
                if !matches!(r.as_str(), "any" | "extract" | "review") {
                    return Err(format!(
                        "argument --role: invalid choice: {r:?} (choose from 'any', 'extract', 'review')"
                    ));
                }
                a.role = r;
            }
            "--item" if cmd == "answer" => a.item = Some(need(&mut it, x)?),
            "--no-next" if cmd == "answer" => a.no_next = true,
            "--seed" if cmd == "init" => a.seed = Some(need(&mut it, x)?),
            "--out" if cmd == "review-pack" => a.out = Some(need(&mut it, x)?),
            "--min-docs" if matches!(cmd.as_str(), "review-pack" | "review") => {
                a.min_docs = int(need(&mut it, x)?, x)?;
            }
            "--stage" if cmd == "redo" => a.stage = Some(need(&mut it, x)?),
            "--vanished" if cmd == "redo" => a.vanished = true,
            s if s.starts_with("--") && s.len() > 2 => return Err(format!("unrecognized arguments: {s}")),
            s => a.positional.push(s.to_string()),
        }
    }
    let p = a.positional.len();
    let bad = match cmd.as_str() {
        "add" | "init" if p != 1 => Some("the following arguments are required: source"),
        "ingest" | "answer" if p == 0 => Some("the following arguments are required: paths"),
        "review-pack" if p != 1 => Some("the following arguments are required: n"),
        "review-apply" if p != 2 => Some("the following arguments are required: index, answers"),
        "drain" | "status" | "next" | "redo" if p != 0 => Some("unrecognized arguments"),
        "redo" if a.docs.as_ref().is_none_or(Vec::is_empty) => {
            Some("the following arguments are required: --docs")
        }
        "review" if p > 1 => Some("unrecognized arguments"),
        _ => None,
    };
    if let Some(b) = bad {
        return Err(b.into());
    }
    if matches!(cmd.as_str(), "next" | "answer") && a.answerer.is_none() {
        return Err("the following arguments are required: --as".into());
    }
    Ok(a)
}

fn say(out: &mut dyn Write, text: &str) {
    let _ = writeln!(out, "{text}");
}

/// `json.dumps(v, indent=1)`.
fn dumps_indent(v: &Value) -> String {
    tks_core::pyjson::Dumps::default().indent(1).dumps(v)
}

fn g(v: &Value, k: &str) -> String {
    v.get(k).map_or_else(|| "None".into(), py_str)
}

fn fmt_report(rep: &Value) -> String {
    let (d, dr) = (&rep["docs"], &rep["drain"]);
    let c = &dr["counts"];
    let mut lines = vec![
        format!(
            "run {}: {} (stopped: {}, {} s)",
            g(rep, "run_id"),
            g(rep, "outcome"),
            g(dr, "stopped_because"),
            g(rep, "wall_seconds")
        ),
        format!(
            "  documents: {} selected, {} complete, {} incomplete, {} need attention, {} withheld (blocked flag){}",
            g(d, "selected"),
            g(d, "complete"),
            g(d, "incomplete"),
            g(d, "with_needs_attention"),
            g(d, "withheld_hr"),
            if d.get("withheld_outside_selection").is_some_and(truthy) {
                format!(
                    "; {} flagged document(s) outside the selection not sent (not counted)",
                    g(d, "withheld_outside_selection")
                )
            } else {
                String::new()
            }
        ),
    ];
    if let Some(ing) = rep.get("ingest").filter(|v| truthy(v)) {
        let mut l = format!(
            "  ingest: {} files, {} new, {} already there, skipped {}",
            g(ing, "files"),
            g(ing, "created"),
            g(ing, "existing"),
            py_repr(&ing["skipped"])
        );
        if ing.get("revised").is_some_and(truthy) {
            l.push_str(&format!(
                "; {} revised (chunks {})",
                g(ing, "revised"),
                py_repr(&ing["chunks"])
            ));
        }
        lines.push(l);
    }
    let n = |k: &str| c.get(k).map_or_else(|| "0".into(), py_str);
    let m = |k: &str| c.get(k).map_or_else(|| "{}".into(), py_repr);
    lines.push(format!(
        "  steps: {} leased, {} accepted, {} rejected {}, {} transport errors, released {}",
        n("steps_leased"),
        n("accepted"),
        n("rejected_submissions"),
        m("rejection_codes"),
        n("transport_errors"),
        m("released")
    ));
    if let Some(rec) = rep.get("reconcile").filter(|v| truthy(v)) {
        lines.push(format!(
            "  reconcile: {} docs, +{} facts, +{} staged, +{} records, {} new clarifications",
            g(rec, "documents_reconciled"),
            g(rec, "facts_stored"),
            g(rec, "facts_staged"),
            g(rec, "records_stored"),
            g(rec, "clarifications_opened")
        ));
    }
    lines.push(format!(
        "  clarifications waiting: {} item(s)   (the groups worth answering: tks agent review-pack 10)",
        g(&rep["clarifications"], "pending_items")
    ));
    lines.join("\n")
}

/// The most doc ids [`fmt_drain`] spells out in its reconcile hint.
const MAX_DOCS_NAMED: usize = 10;

/// `drain`'s text report. agent-ux AU-2: `drain` is the model loop alone (the reference's `drain`; `run` is plan -> drain ->
/// reconcile -> apply), so a drain that had steps accepted ends with a line saying those documents are not reconciled yet (nothing
/// of them is in recall) and the command that reconciles them.
#[must_use]
pub fn fmt_drain(res: &crate::drain::DrainResult, hint: &str) -> String {
    let mut l = format!(
        "drain: stopped because {}; {}",
        res.stopped_because,
        py_repr(&res.counts)
    );
    let docs = &res.accepted_docs;
    if !docs.is_empty() {
        // a long list is not spelled out: `run` without `--docs` reconciles every complete document
        let cmd = if docs.len() <= MAX_DOCS_NAMED {
            format!("tks agent {hint}run --docs {}", docs.join(" "))
        } else {
            format!("tks agent {hint}run")
        };
        l.push_str(&format!(
            "\nnot reconciled yet: {} document(s) with accepted steps are not in recall until reconciled; reconcile + apply: {cmd}",
            docs.len()
        ));
    }
    l
}

/// `review-apply`'s text line. agent-ux AU-1: a replay of answers already applied says so (`applied 0 answer(s), already applied N`)
/// and counts only what this call changed ([`crate::pipeline::already_applied`]).
#[must_use]
pub fn fmt_review_apply(res: &Value, dry_run: bool) -> String {
    let errors = res.get("errors").and_then(Value::as_array).map_or(0, Vec::len);
    format!(
        "{} {} answer(s){}, skipped {}, unanswered {}, {} facts promoted, {} owners bound, {errors} error(s)",
        if dry_run { "would apply" } else { "applied" },
        g(res, "applied"),
        res.get("already_applied")
            .map_or_else(String::new, |n| format!(", already applied {}", py_str(n))),
        g(res, "skipped"),
        g(res, "unanswered"),
        g(res, "facts_promoted"),
        g(res, "owners_bound")
    )
}

fn fmt_estimate(est: &Value) -> String {
    let docs = est["documents"].as_array().cloned().unwrap_or_default();
    let mut lines = vec![
        format!(
            "dry run: {} step(s) over {} document(s); no transport was called",
            g(est, "steps_estimated"),
            docs.len()
        ),
        format!(
            "  first-step prompts: {} chars; rough total {} chars",
            g(est, "first_prompt_chars"),
            g(est, "prompt_chars_rough_total")
        ),
    ];
    for d in &docs {
        let mut l = format!(
            "  {}: {} step(s), next {} prompt {} chars",
            g(d, "doc_id"),
            g(d, "steps_remaining"),
            g(d, "next_step"),
            g(d, "next_prompt_chars")
        );
        if let Some(b) = d["blocked_flags"].as_array().filter(|a| !a.is_empty()) {
            l.push_str(&format!(
                "  [blocked flags: {}]",
                b.iter().map(py_str).collect::<Vec<_>>().join(",")
            ));
        }
        if d.get("revision").is_some_and(truthy) {
            l.push_str(&format!(
                "  [revision {}: {} chunk(s) reused, {} changed, {} new, {} removed; a full re-run would be {} step(s)]",
                g(d, "revision"),
                g(d, "chunks_reused"),
                g(d, "chunks_changed"),
                g(d, "chunks_new"),
                g(d, "chunks_removed"),
                g(d, "steps_full_rerun")
            ));
        }
        if d.get("relations_missing_reused").is_some_and(truthy) {
            l.push_str(&format!(
                "  [relations_missing_reused: {} reused chunk(s) stay without relations]",
                g(d, "relations_missing_reused")
            ));
        }
        lines.push(l);
    }
    if let Some(w) = est["withheld_if_transport_not_local"]
        .as_array()
        .filter(|a| !a.is_empty())
    {
        lines.push(format!("  {} document(s) carry a blocked flag: a non-local transport will not get them (safety.blocked_flags)", w.len()));
    }
    lines.join("\n")
}

fn client_for(cfg: &mut AgentConfig, a: &Args) -> Result<L1, ConfigError> {
    if let Some(u) = &a.url {
        cfg.client.insert("mode".into(), json!("http"));
        cfg.client.insert("url".into(), json!(u));
    }
    cfg.clock_file = a.clock_file.as_ref().map(|c| expand_user(c));
    cfg.make_client()
}

/// `main(argv)` with the process streams. Returns the exit code.
pub fn main(argv: &[String]) -> u8 {
    let stdout = std::io::stdout();
    let stderr = std::io::stderr();
    let (mut out, mut err) = (stdout.lock(), stderr.lock());
    let a = match parse(argv) {
        Ok(a) => a,
        Err(e) => {
            say(&mut err, &usage());
            say(&mut err, &format!("tks_agent: error: {e}"));
            return EXIT_REFUSED;
        }
    };
    match run(&a, &mut out) {
        Ok(code) => code,
        Err(PipeError::Config(e)) => {
            say(&mut err, &format!("error: {}", e.0));
            EXIT_REFUSED
        }
        Err(PipeError::Uncaught(m)) => {
            say(&mut err, &tks_core::cli::error_line(&m));
            EXIT_FAIL
        }
        Err(PipeError::L1(e)) => {
            say(
                &mut err,
                &format!("error: Level 1 answered {}: {}", e.code, e.message),
            );
            EXIT_FAIL
        }
    }
}

#[allow(clippy::too_many_lines)]
pub(crate) fn run(a: &Args, out: &mut dyn Write) -> Result<u8, PipeError> {
    if a.cmd == "init" {
        let target = &a.positional[0];
        let seed = match &a.seed {
            Some(s) => Some(
                tks_core::json::parse_str(
                    &std::fs::read_to_string(expand_user(s)).map_err(|e| ConfigError(format!("{s}: {e}")))?,
                )
                .map_err(|e| ConfigError(format!("{s}: {e}")))?,
            ),
            None => None,
        };
        let root = expand_user(target);
        if !root.join("workspace.json").exists() {
            tks_sdk::Tks::create(
                &root,
                &tks_sdk::CreateOptions {
                    seed,
                    ..tks_sdk::CreateOptions::default()
                },
                &tks_sdk::OpenOptions::default(),
            )?;
        }
        say(
            out,
            &format!(
                "workspace created at {target}\nnext: write {target}/tks-agent.toml (chmod 600) with a [transport] section; see docs/workspace-config.md section 9 and docs/examples/"
            ),
        );
        return Ok(EXIT_OK);
    }
    let overrides = a
        .workers
        .filter(|w| *w != 0)
        .map(|w| vec![("drain", "workers", json!(w))])
        .unwrap_or_default();
    let mut cfg = load_config(
        a.config.as_deref(),
        process_env(),
        a.workspace.as_deref(),
        &overrides,
    )?;
    if let Some(s) = &a.state_dir {
        cfg.state_dir = Some(expand_user(s));
    }
    let state_dir = cfg.resolved_state_dir();
    if a.cmd == "status" {
        return status(&mut cfg, a, &state_dir, out);
    }
    if a.cmd == "redo" {
        return redo(&cfg, a, &state_dir, out);
    }
    let needs_transport = matches!(a.cmd.as_str(), "run" | "drain") && !(a.cmd == "run" && a.dry_run);
    let mut transport: Option<Box<dyn ModelTransport>> = None;
    if needs_transport && (a.cmd == "drain" || cfg.has_transport()) {
        transport = Some(cfg.make_transport()?);
    }
    let client = client_for(&mut cfg, a)?;
    if needs_transport && transport.is_none() {
        transport = Some(finish_only(&client, a)?);
    }
    let res = with_client(a, &cfg, &client, transport.as_deref(), &state_dir, out);
    if let Some(t) = &transport {
        t.close();
    }
    res
}

#[allow(clippy::too_many_lines)]
fn with_client(
    a: &Args,
    cfg: &AgentConfig,
    client: &L1,
    transport: Option<&dyn ModelTransport>,
    state_dir: &Path,
    out: &mut dyn Write,
) -> Result<u8, PipeError> {
    let mut safety = cfg.safety.clone();
    if let Some(d) = &a.debug_dir {
        safety.insert("debug_dir".into(), json!(d));
    }
    let mut budget = cfg.budget.clone();
    for (k, v) in [
        ("max_steps", a.max_steps.map(Value::from)),
        ("max_chars", a.max_chars.map(Value::from)),
        ("max_tokens", a.max_tokens.map(Value::from)),
        ("max_wall_seconds", a.max_wall.map(Value::from)),
    ] {
        if let Some(v) = v {
            budget.insert(k.into(), v);
        }
    }
    let mut opts = DrainOptions::from_config(&cfg.drain, &budget, &safety);
    if a.wait_for_leases {
        opts.wait_for_leases = true;
    }
    if let Some(d) = a.docs.clone().filter(|d| !d.is_empty()) {
        opts.doc_ids = Some(d);
    }
    if let Some(r) = &a.daily_run {
        let ws = cfg.workspace.clone().ok_or_else(|| {
            ConfigError("--daily-run needs the workspace (`workspace` in the config, or --workspace)".into())
        })?;
        opts.daily_run = Some((ws, r.clone()));
    }
    opts.lock_path = Some(state_dir.join(format!("drain-{}.lock", opts.worker_prefix)));
    let echo: Box<dyn Fn(&str) + Send + Sync> = Box::new(|s: &str| eprintln!("{s}"));
    let log = ProgressLog::new(
        Some(state_dir.join("runs").join(format!("{}.jsonl", opts.run_id))),
        Some(echo),
        a.verbose,
    );
    let mut pipe = Pipeline::new(client, state_dir.to_path_buf(), &cfg.defaults, &log);
    let secrets_dir = cfg.workspace.as_ref().map(|w| w.join("config"));
    pipe.secret_rules = tks_pull::redact::SecretRules::for_config_dir(secrets_dir.as_deref());
    // rows-a4 (item 8): `run` reconciles with the post-passes when it holds the workspace (an in-process client); the daily finish
    // runs them itself and passes `--no-postpass`
    if a.cmd == "run"
        && !a.no_postpass
        && client.kind == "inprocess"
        && let Some(ws) = &cfg.workspace
    {
        pipe.postpass = Some((ws.clone(), state_dir.join("runs").join(&opts.run_id)));
    }
    let hint_sp = a
        .config
        .as_ref()
        .map(|c| format!("--config {c} "))
        .or_else(|| a.workspace.as_ref().map(|w| format!("--workspace {w} ")))
        .unwrap_or_default();
    match a.cmd.as_str() {
        "add" => {
            let mut stdin_text = None;
            if a.positional[0] == "-" {
                let mut s = String::new();
                let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut s);
                stdin_text = Some(s);
            }
            let res = ADD::add(
                client,
                &AddArgs {
                    source: a.positional[0].clone(),
                    stdin_text,
                    kind: a.kind.clone(),
                    date: a.date.clone(),
                    title: a.title.clone(),
                    flags: a.flags.clone(),
                    external_key: a.external_key.clone(),
                    config_dir: secrets_dir.clone(),
                },
            )?;
            // WSC-6: one stderr line per front-matter line that was not read (also under `warnings` in the result)
            for w in res["warnings"].as_array().into_iter().flatten() {
                eprintln!("warning: {}", py_str(w));
            }
            let hint = hint_sp.trim_end().to_string();
            say(
                out,
                &if a.json {
                    dumps_indent(&res)
                } else {
                    ADD::format_result(&res, &hint)
                },
            );
            return Ok(EXIT_OK);
        }
        "next" | "answer" => {
            let answerer = a.answerer.clone().unwrap_or_default();
            let id = PULL::check_id(&answerer)?;
            // D11: the run's extractor or reviewer keeps that daily run's lock fresh while it answers
            if let (Some(ws), Some(run)) = (&cfg.workspace, crate::daily::run_of_answerer(&id)) {
                let _ = crate::daily::touch_run_lock(ws, run);
            }
            let dir = PULL::queue_dir(state_dir, &id, a.dir.as_deref())
                .map_err(|e| ConfigError(format!("{}: {e}", state_dir.display())))?;
            let kinds = match a.role.as_str() {
                "extract" => Some(EXTRACTION_KINDS.iter().map(|s| (*s).to_string()).collect()),
                "review" => Some(vec![REVIEW_KIND.to_string()]),
                _ => None,
            };
            let blocked = safety
                .get("blocked_flags")
                .filter(|v| truthy(v))
                .and_then(Value::as_array)
                // HR-0: possible_hr is never a blocked flag (an old `blocked_flags` line naming it is read and dropped)
                .map_or_else(Vec::new, |x| {
                    x.iter().map(py_str).filter(|f| f != "possible_hr").collect()
                });
            #[allow(clippy::cast_possible_truncation)]
            let lease = cfg
                .drain
                .get("lease_seconds")
                .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
                .unwrap_or(3600);
            let mut pl = PULL::Pull::new(
                client,
                &id,
                dir,
                a.docs.clone().unwrap_or_default(),
                blocked,
                lease,
                kinds,
            )?;
            let mut res = serde_json::Map::new();
            let mut code = EXIT_OK;
            if a.cmd == "answer" {
                let ans = pl.answer(&a.positional, a.item.as_deref())?;
                if ans["results"].as_array().is_some_and(|r| {
                    r.iter().any(|x| {
                        x.get("outcome").and_then(Value::as_str) != Some("accepted")
                            || x.get("changed_after_read").is_some()
                    })
                }) {
                    code = EXIT_PARTIAL;
                }
                if a.no_next {
                    res.insert("answer".into(), ans);
                } else {
                    if pl.doc_ids.is_empty() {
                        let ids: std::collections::BTreeSet<String> = ans["results"]
                            .as_array()
                            .cloned()
                            .unwrap_or_default()
                            .iter()
                            .filter_map(|r| r.get("doc_id").filter(|v| truthy(v)).map(py_str))
                            .collect();
                        pl.doc_ids = ids.into_iter().collect();
                    }
                    res.insert("answer".into(), ans);
                    res.insert("next".into(), pl.next(a.max_items)?);
                }
            } else {
                res.insert("next".into(), pl.next(a.max_items)?);
            }
            let res = Value::Object(res);
            if a.json {
                say(out, &dumps_indent(&res));
            } else {
                if let Some(ans) = res.get("answer") {
                    say(out, &PULL::format_answer(ans));
                }
                if let Some(nx) = res.get("next") {
                    say(out, &PULL::format_next(nx, &hint_sp));
                    if a.print_prompts {
                        for i in nx["items"].as_array().cloned().unwrap_or_default() {
                            let text = std::fs::read_to_string(g(&i, "prompt_file")).unwrap_or_default();
                            say(
                                out,
                                &format!("\n===== PROMPT {} =====\n{text}", g(&i, "work_item_id")),
                            );
                        }
                    }
                }
            }
            return Ok(code);
        }
        "review-pack" => {
            let n: i64 = a.positional[0]
                .parse()
                .map_err(|_| ConfigError(format!("argument n: invalid int value: {:?}", a.positional[0])))?;
            let outdir = a
                .out
                .as_deref()
                .map_or_else(|| std::env::current_dir().unwrap_or_default(), expand_user);
            let res = pipe.review_pack(n, &outdir, a.kind.as_deref().unwrap_or("all"), a.min_docs)?;
            say(
                out,
                &if a.json {
                    tks_core::pyjson::dumps(&res)
                } else {
                    format!(
                        "{} question(s): {} (read {}; answer with one key per question and apply: review-apply {} answers.json)",
                        g(&res, "questions"),
                        g(&res, "pack"),
                        g(&res, "markdown"),
                        g(&res, "index")
                    )
                },
            );
            return Ok(EXIT_OK);
        }
        "review" => {
            let n: i64 = a
                .positional
                .first()
                .map_or(Ok(20), |s| s.parse())
                .map_err(|_| ConfigError("argument n: invalid int value".into()))?;
            let tty = std::io::IsTerminal::is_terminal(&std::io::stdin());
            let stdin = std::io::stdin();
            let mut inp = stdin.lock();
            let code = pipe.review_tty(n, out, &mut inp, a.dry_run, tty, a.min_docs)?;
            return Ok(u8::try_from(code).unwrap_or(EXIT_FAIL));
        }
        "review-apply" => {
            let res = pipe.review_apply(
                &expand_user(&a.positional[0]),
                &expand_user(&a.positional[1]),
                a.dry_run,
            )?;
            let errors = res.get("errors").and_then(Value::as_array).map_or(0, Vec::len);
            if a.json {
                let v: serde_json::Map<String, Value> = res
                    .as_object()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|(k, _)| k != "receipt")
                    .collect();
                say(out, &tks_core::pyjson::dumps(&Value::Object(v)));
            } else {
                say(out, &fmt_review_apply(&res, a.dry_run));
            }
            return Ok(if errors == 0 { EXIT_OK } else { EXIT_PARTIAL });
        }
        _ => {}
    }
    let mut ingest_res = None;
    if matches!(a.cmd.as_str(), "ingest" | "run") && !a.positional.is_empty() {
        let kr = a.key_root.as_deref().map(expand_user);
        let r = pipe.ingest(
            &a.positional,
            a.fidelity.as_deref(),
            a.date.as_deref(),
            &a.flags,
            kr.as_deref(),
        )?;
        if a.cmd == "ingest" {
            if a.json {
                let v: serde_json::Map<String, Value> = r
                    .as_object()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|(k, _)| k != "items")
                    .collect();
                say(out, &tks_core::pyjson::dumps(&Value::Object(v)));
            } else {
                let mut l = format!(
                    "{} file(s): {} new, {} already ingested, skipped {}; {} dated from the file's mtime",
                    g(&r, "files"),
                    g(&r, "created"),
                    g(&r, "existing"),
                    py_repr(&r["skipped"]),
                    g(&r, "date_from_mtime")
                );
                if r.get("revised").is_some_and(truthy) {
                    l.push_str(&format!(
                        "; {} revised, chunks {}",
                        g(&r, "revised"),
                        py_repr(&r["chunks"])
                    ));
                }
                if let Some(k) = r.get("secrets_redacted").filter(|v| truthy(v)) {
                    l.push_str(&format!(
                        "; {} value(s) matching a known secret shape stored as [REDACTED]",
                        py_str(k)
                    ));
                }
                say(out, &l);
                // D22: every entry not stored, one line each (path, reason, why)
                for sk in r["skips"].as_array().into_iter().flatten() {
                    say(
                        out,
                        &format!(
                            "  skipped {}: {} ({})",
                            str_or_empty(sk.get("reason")),
                            str_or_empty(sk.get("path")),
                            str_or_empty(sk.get("detail"))
                        ),
                    );
                }
            }
            return Ok(EXIT_OK);
        }
        ingest_res = Some(r);
    }
    let doc_ids = opts.doc_ids.clone();
    if a.cmd == "run" && a.dry_run {
        let est = pipe.estimate(&opts, None, doc_ids.as_deref())?;
        say(
            out,
            &if a.json {
                dumps_indent(&est)
            } else {
                fmt_estimate(&est)
            },
        );
        return Ok(EXIT_OK);
    }
    let Some(transport) = transport else {
        return Err(ConfigError("no model transport is configured".into()).into());
    };
    let drain = Drain::new(client, transport, opts.clone(), &log);
    let flag = Arc::new(AtomicBool::new(false));
    for sig in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
        let _ = signal_hook::flag::register(sig, Arc::clone(&flag));
    }
    let done = AtomicBool::new(false);
    let result = std::thread::scope(|s| {
        s.spawn(|| {
            while !done.load(Ordering::SeqCst) {
                if flag.load(Ordering::SeqCst) {
                    drain.stop("stop_requested");
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });
        let r = if a.cmd == "drain" {
            client
                .call(
                    "tasks.plan",
                    &json!({"idempotency_key": format!("{}-plan", opts.run_id)}),
                )
                .map_err(PipeError::from)
                .map(|_| {
                    let res = drain.run();
                    (Some(res), None)
                })
        } else {
            let mut o = opts.clone();
            pipe.run(
                &mut o,
                transport,
                doc_ids.as_deref(),
                ingest_res.as_ref(),
                !a.no_reconcile,
                Some(&drain),
            )
            .map(|rep| (None, Some(rep)))
        };
        done.store(true, Ordering::SeqCst);
        r
    })?;
    match result {
        (Some(res), _) => {
            say(
                out,
                &if a.json {
                    let mut d = res.to_dict();
                    d["accepted_docs"] = json!(res.accepted_docs);
                    d["reconciled"] = json!(false);
                    tks_core::pyjson::dumps(&d)
                } else {
                    fmt_drain(&res, &hint_sp)
                },
            );
            Ok(if res.stopped_because == "drained" {
                EXIT_OK
            } else {
                EXIT_PARTIAL
            })
        }
        (_, Some(rep)) => {
            say(
                out,
                &if a.json {
                    dumps_indent(&rep)
                } else {
                    fmt_report(&rep)
                },
            );
            Ok(if rep["outcome"].as_str() == Some("ok") {
                EXIT_OK
            } else {
                EXIT_PARTIAL
            })
        }
        _ => Ok(EXIT_FAIL),
    }
}

fn finish_only(client: &L1, a: &Args) -> Result<Box<dyn ModelTransport>, PipeError> {
    let Some(docs) = a.docs.clone().filter(|d| !d.is_empty()) else {
        return Err(ConfigError("no model transport is configured: answer the prompts with `tks agent next --as <id> --docs <ids>` / `answer`, then finish with `run --docs <ids>`; or add a [transport] section (docs/workspace-config.md section 9)".into()).into());
    };
    let st: serde_json::Map<String, Value> = crate::pipeline::select_status(client, Some(&docs))?
        .into_iter()
        .map(|d| (py_str(&d["doc_id"]), d))
        .collect();
    let mut open: Vec<String> = docs
        .iter()
        .filter(|d| st.get(*d).is_none_or(|x| !Pipeline::is_complete(x)))
        .cloned()
        .collect();
    open.sort_dyn();
    open.dedup();
    if !open.is_empty() {
        let first: Vec<&str> = open.iter().take(5).map(String::as_str).collect();
        return Err(ConfigError(format!(
            "no model transport is configured and {} selected document(s) still have model steps ({}): answer them with `tks agent next --as <id> --docs {}`, or add a [transport] section",
            open.len(),
            first.join(", "),
            first.join(" ")
        ))
        .into());
    }
    Ok(Box::new(NoTransport))
}

fn status(cfg: &mut AgentConfig, a: &Args, state_dir: &Path, out: &mut dyn Write) -> Result<u8, PipeError> {
    let client = client_for(cfg, a)?;
    let log = ProgressLog::default();
    let pipe = Pipeline::new(&client, state_dir.to_path_buf(), &cfg.defaults, &log);
    let st = pipe.status()?;
    let docs = st["documents"].as_array().cloned().unwrap_or_default();
    let stats = client.call("workspace.stats", &json!({}))?;
    let groups = client
        .call("clarifications.queue", &json!({"limit": 1}))
        .ok()
        .map_or(Value::Null, |r| {
            r.get("totals")
                .and_then(|t| t.get("clarification_groups"))
                .cloned()
                .unwrap_or(Value::Null)
        });
    let last = read_json(&state_dir.join("reports").join("latest.json"), Value::Null);
    let last_run = if truthy(&last) {
        json!({"run_id": last.get("run_id").cloned().unwrap_or(Value::Null), "outcome": last.get("outcome").cloned().unwrap_or(Value::Null), "finished_at": last.get("finished_at").cloned().unwrap_or(Value::Null)})
    } else {
        Value::Null
    };
    let summ = |k: &str| {
        docs.iter()
            .map(|d| d.get(k).and_then(Value::as_i64).unwrap_or(0))
            .sum::<i64>()
    };
    let summary = json!({"documents": docs.len(), "complete": docs.iter().filter(|d| Pipeline::is_complete(d)).count(), "pending_items": summ("pending"),
                         "leased_items": summ("leased"), "needs_attention": st["attention"].as_array().map_or(0, Vec::len), "stats": stats,
                         "clarification_groups": groups, "last_run": last_run});
    if a.json {
        let mut s = summary.as_object().cloned().unwrap_or_default();
        s.insert("per_document".into(), json!(docs));
        say(out, &dumps_indent(&Value::Object(s)));
    } else {
        say(
            out,
            &format!(
                "documents: {} ({} fully reviewed); work items: {} pending, {} leased, {} need attention",
                g(&summary, "documents"),
                g(&summary, "complete"),
                g(&summary, "pending_items"),
                g(&summary, "leased_items"),
                g(&summary, "needs_attention")
            ),
        );
        say(
            out,
            &format!(
                "knowledge base: {}; clarification groups waiting: {}",
                py_repr(&summary["stats"]),
                py_repr(&summary["clarification_groups"])
            ),
        );
        say(out, &format!("last run: {}", py_repr(&summary["last_run"])));
        for d in &docs {
            say(
                out,
                &format!(
                    "  {}: {} chunks {} extract {} review {}",
                    g(d, "doc_id"),
                    g(d, "stage"),
                    g(d, "chunks_total"),
                    g(d, "extract_done"),
                    g(d, "review_done")
                ),
            );
        }
    }
    Ok(EXIT_OK)
}

/// RP-2: `tks agent redo --docs DOC ... [--stage pass2]` ([`crate::redo`]).
fn redo(cfg: &AgentConfig, a: &Args, state_dir: &Path, out: &mut dyn Write) -> Result<u8, PipeError> {
    let Some(ws) = &cfg.workspace else {
        return Err(ConfigError(
            "redo needs the workspace (--workspace or [workspace] in the config)".into(),
        )
        .into());
    };
    let docs = a.docs.clone().unwrap_or_default();
    match crate::redo::redo(
        ws,
        state_dir,
        &docs,
        a.stage.as_deref().unwrap_or("pass2"),
        a.vanished,
    ) {
        Ok(v) => {
            say(
                out,
                &if a.json {
                    dumps_indent(&v)
                } else {
                    crate::redo::line(&v)
                },
            );
            Ok(if v["failed"].as_u64().unwrap_or(0) > 0 {
                EXIT_FAIL
            } else {
                EXIT_OK
            })
        }
        Err(m) => Err(ConfigError(m).into()),
    }
}
