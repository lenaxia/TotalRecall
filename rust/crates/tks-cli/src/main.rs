//! `tks`: the command line.
//!
//! ```text
//! tks --workspace DIR init [--name N] [--seed seed.json] [--policies policies.json] [--owner ID]   (or: tks init DIR ...)
//!     create a workspace (workspace.json, corpus/, out/tks.db); `--policies` sets its `policies` object (checked, every key kept);
//!     `--owner` sets `policies.poc.owner`
//! tks serve --workspace DIR [--bind ADDR:PORT] [--token-env VAR | --token-file F] [--allow-non-loopback] [--read-only] [...]
//!     the HTTP RPC server of Level 1 (`POST /v1/<group>.<verb>`, see `serve.rs` and rust/README.md)
//! tks mcp --workspace DIR [--read-only] [--tools owner|full|spec|legacy|all]
//!     the MCP server over stdio (see `mcp.rs`)
//! tks statedump DB
//!     canonical logical state, byte-identical to `python3 -m tks.statedump DB`
//! tks rebuild --corpus DIR --out DB [--responses-from DIR] [--replace] | tks rebuild --workspace DIR --built-at T [--again] [--auto [--now ISO] [--strip-auto]]
//!     seed (registry replay) + extract apply + commitments apply from the saved responses into a FRESH database
//!     (auto-promotion off, as with TKS_AUTO=0). The working files (extractions.json, validation_errors.json, c_errors.json)
//!     go next to DB; the saved responses are read from <responses-from>/{responses,c_responses}
//!     (default: <corpus dir>/../out/<corpus name>) through symlinks and are never written.
//!     --auto: auto-promotion ON (`TKS_AUTO` unset): the corpus is COPIED to <out dir>/corpus/<name> first (the run appends its
//!     decisions to registry_log.jsonl; docs/ is symlinked, nothing of the original is written); --now ISO pins the clock and pid of the
//!     decision / audit ids (what `rebuild_h.py --now` does); --strip-auto starts from a log without the automatic decisions.
//! tks [--workspace DIR | --db DB [--corpus DIR]] ask|query|search|documents|commitments|asks|entity|entities|timeline|neighbours|path|
//!     export-graph|history|diff ...
//!     the read side of `python3 tools/tks_ws.py api_cli` (see `api.rs`; read-only); `tks reindex --db DB --corpus DIR` (`read.rs`)
//! tks l1 serve --root DIR [--create ...] [--now ISO] [--cfg JSON]
//!     the Level 1 dispatcher over a workspace, one JSON request per line (see `l1.rs`)
//! tks agent ... | tks daily ... | tks pull ...
//!     Level 2 (`python3 -m tks_agent`, `tools/daily_pipeline.py`, `tools/pull/*`): see the `tks-agent` crate; `tks agent [--config C |
//!     --workspace W] redo --docs DOC ... [--stage pass1|pass2|pass3] [--vanished]` reopens documents for a same-revision redo (RP-2)
//! tks --workspace DIR commitments prune [--docs DOC ...] [--vanished] (--dry-run | --undo-file FILE) | --restore FILE
//!     prune commitment rows by provenance (RP-1); `commitments fix undo --run RUN` undoes a daily run's post-pass (UNDO-1)
//! tks check [--workspace DIR] | tks backup --workspace W --dest D [--keep N] [--verify] | tks verify B [--against-live W] | tks restore B --target T | tks backups --dest D
//!     workspace integrity and backups (`tools/tks_ws.py check`, `tools/backup_workspace.py`): see the `tks-backup` crate
//!     Level 2 (`python3 -m tks_agent`, `tools/daily_pipeline.py`, `tools/pull/*`): see the `tks-agent` crate
//! tks [--workspace DIR] clarify [--db DB] list|queue|review|export|apply|... [...]
//!     = `python3 -m tks.clarify ...` / `tools/tks_ws.py clarify ...` (the reference's parsers; `tks clarify bogus` prints the commands)
//! ```

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use tks_core::Error;
use tks_core::SortDyn;
use tks_store::{OpenMode, SqliteStore};
use tks_workspace::Workspace;

/// `println!` that ignores a closed pipe (`tks ask ... | head`): the retrieval commands print and go on, like the Python tools.
macro_rules! out {
    ($($t:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout().lock(), $($t)*);
    }};
}

mod anchors;
mod api;
mod argparse;
mod clarify;
mod commitments;
mod commitments_prune;
mod extract;
mod flags;
mod guard;
mod l1;
mod mcp;
mod md5;
mod passes_links;
mod precheck;
mod prune;
mod read;
mod rebind_facts;
mod recall;
mod registry_cli;
mod restate;
mod retrieve;
mod secrets;
mod sections;
mod serve;
mod staged;
mod undo_file;

/// The text renderers of the other port packages for the MCP daily tools and the CLI views (filled as each package lands).
pub(crate) fn render_hooks() -> tks_mcp::Renderers {
    tks_mcp::Renderers {
        history: Some(|v| Some(tks_history::format_history(v))),
        revision_page: Some(|v| Some(tks_history::format_revision_page(v))),
        asks: Some(|v| Some(tks_asks::format_asks(v))),
    }
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

/// `tks passes ...` on the workspace of the environment, to the process streams.
fn passes_bin(args: &[String]) -> ExitCode {
    let ws = match tks_passes_cli::passes::workspace() {
        Ok(w) => w,
        Err(m) => return fail(&m),
    };
    let code = tks_passes_cli::run_on(&ws, args, &mut std::io::stdout(), &mut std::io::stderr());
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

fn fail(msg: &str) -> ExitCode {
    eprintln!("{msg}");
    ExitCode::FAILURE
}

fn statedump(db: &str) -> Result<(), Error> {
    let s = SqliteStore::open(db, OpenMode::ReadOnly, "")?;
    print!("{}", tks_store::statedump::dump_text(&s)?);
    Ok(())
}

/// `--now ISO`: the workspace clock pinned to one instant (`created_at` / `decided_at` metadata only; ids never depend on it).
pub(crate) fn pinned_clock(now: &str) -> Result<std::sync::Arc<dyn tks_workspace::Clock>, String> {
    let t = tks_workspace::parse_iso(now)
        .ok_or_else(|| format!("--now: not an ISO timestamp (%Y-%m-%dT%H:%M:%SZ): {now}"))?;
    Ok(std::sync::Arc::new(tks_workspace::SettableClock::at(t)))
}

fn rebuild(args: &[String]) -> Result<(), String> {
    if let Some(root) = flag(args, "--workspace") {
        // the workspace rebuild of build_live_workspace.build_db (PORT_PLAN section 3; tks-review, package c)
        let at =
            flag(args, "--built-at").ok_or("--built-at YYYY-MM-DDTHH:MM:SSZ is required with --workspace")?;
        let again = args.iter().any(|a| a == "--again");
        let r = tks_review::rebuild::rebuild(Path::new(&root), &at, again)
            .map_err(|e| format!("{}: {}", e.code, e.message))?;
        println!("{}", tks_core::pyval::py_json_dumps(&r.to_value()));
        return Ok(());
    }
    let corpus = PathBuf::from(flag(args, "--corpus").ok_or("--corpus DIR is required")?);
    let db = PathBuf::from(flag(args, "--out").ok_or("--out DB is required")?);
    let name = corpus
        .canonicalize()
        .map_err(|e| format!("corpus: {}", e.kind()))?
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let from = flag(args, "--responses-from")
        .map_or_else(|| corpus.join("..").join("out").join(&name), PathBuf::from);
    if db.exists() {
        if !args.iter().any(|a| a == "--replace") {
            return Err(format!("{} exists; pass --replace to rebuild it", db.display()));
        }
        for suffix in ["", "-wal", "-shm"] {
            let p = PathBuf::from(format!("{}{suffix}", db.display()));
            if p.exists() {
                std::fs::remove_file(&p).map_err(|e| format!("remove {}: {}", p.display(), e.kind()))?;
            }
        }
    }
    let out_dir = db.parent().map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let auto = args.iter().any(|a| a == "--auto");
    let work = if auto {
        prepare_corpus(&corpus, &out_dir, &name, args.iter().any(|a| a == "--strip-auto"))?
    } else {
        corpus.clone()
    };
    let mut ws = Workspace::at(&db, &work, Some(out_dir), Some(&name));
    if let Some(now) = flag(args, "--now") {
        ws = ws.with_clock(pinned_clock(&now)?);
    }
    ws.policies.auto_promotion.enabled = auto;
    std::fs::create_dir_all(ws.corpus_out())
        .map_err(|e| format!("create {}: {}", ws.corpus_out().display(), e.kind()))?;
    for sub in ["responses", "c_responses"] {
        let src = from.join(sub);
        let dst = ws.corpus_out().join(sub);
        if src.exists() && !dst.exists() {
            let abs = src
                .canonicalize()
                .map_err(|e| format!("{}: {}", src.display(), e.kind()))?;
            std::os::unix::fs::symlink(&abs, &dst)
                .map_err(|e| format!("symlink {}: {}", dst.display(), e.kind()))?;
        }
    }
    let r = tks_engine::rebuild::rebuild(&ws).map_err(|e| e.to_string())?;
    println!("{}", r.extract.line());
    println!("{}", r.commitments.line());
    println!(
        "timing_s seed={:.3} extract={:.3} commitments={:.3} total={:.3}",
        r.seed_time.as_secs_f64(),
        r.extract_time.as_secs_f64(),
        r.commitments_time.as_secs_f64(),
        (r.seed_time + r.extract_time + r.commitments_time).as_secs_f64()
    );
    Ok(())
}

/// A copy of the corpus the workspace may append to: small json / jsonl files copied, `docs/` symlinked (read only).
/// With `strip_auto` the registry log starts WITHOUT the automatic decisions (`auto_*` lines and lines flagged `"auto": true`).
fn prepare_corpus(corpus: &Path, out_dir: &Path, name: &str, strip_auto: bool) -> Result<PathBuf, String> {
    let dest = out_dir.join("corpus").join(name);
    std::fs::create_dir_all(&dest).map_err(|e| format!("create {}: {}", dest.display(), e.kind()))?;
    let mut entries: Vec<PathBuf> = std::fs::read_dir(corpus)
        .map_err(|e| format!("read {}: {}", corpus.display(), e.kind()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    entries.sort_dyn();
    for p in entries {
        let is_json = p.is_file() && p.extension().is_some_and(|x| x == "json" || x == "jsonl");
        let Some(file) = p.file_name().filter(|_| is_json) else {
            continue;
        };
        let target = dest.join(file);
        if strip_auto && file == "registry_log.jsonl" {
            let text = std::fs::read_to_string(&p).map_err(|e| format!("read log: {}", e.kind()))?;
            let mut keep = String::new();
            for ln in text.lines().filter(|l| !l.trim().is_empty()) {
                let ev: serde_json::Value =
                    tks_core::json::parse_str(ln).map_err(|e| format!("log line: {e}"))?;
                let auto_status = ev
                    .get("status")
                    .and_then(|s| s.as_str())
                    .is_some_and(|s| s.starts_with("auto_"));
                let flagged = ev
                    .get("auto")
                    .is_some_and(|a| !matches!(a, serde_json::Value::Null | serde_json::Value::Bool(false)));
                if !(auto_status || flagged) {
                    keep.push_str(ln);
                    keep.push('\n');
                }
            }
            std::fs::write(&target, keep).map_err(|e| format!("write log: {}", e.kind()))?;
        } else {
            std::fs::copy(&p, &target).map_err(|e| format!("copy {}: {}", p.display(), e.kind()))?;
        }
    }
    let docs = dest.join("docs");
    if !docs.exists() {
        let src = corpus
            .join("docs")
            .canonicalize()
            .map_err(|e| format!("docs: {}", e.kind()))?;
        std::os::unix::fs::symlink(&src, &docs).map_err(|e| format!("symlink docs: {}", e.kind()))?;
    }
    Ok(dest)
}

/// CX-1: a reader that closed the pipe (`tks statedump DB | head`) ends the process quietly with the status a command killed by SIGPIPE
/// has (141), as a C command line does; Rust ignores SIGPIPE, so `print!` panics with `failed printing to stdout: Broken pipe` instead.
/// Every other panic goes to the default hook (the servers' per-operation `catch_unwind` is unchanged).
fn quiet_broken_pipe() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = info
            .payload()
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| info.payload().downcast_ref::<&str>().copied())
            .unwrap_or("");
        if msg.starts_with("failed printing to std") && msg.contains("Broken pipe") {
            std::process::exit(141);
        }
        default(info);
    }));
}

/// The short help of `tks` (CX-7): the everyday commands first. Each command prints its own `-h`.
const HELP: &str = "\
usage: tks [--workspace DIR] COMMAND [ARGS]   (default workspace: the current directory)

Read (read-only; add --json for JSON):
  tks --workspace DIR recall \"QUESTION\"             cited evidence for a question in words (start here)
  tks --workspace DIR asks                          what people asked you to do, overdue first
  tks --workspace DIR entity NAME                   one entity's page: relations, open actions, decisions, risks, timeline
  tks --workspace DIR ask SUBJECT PREDICATE         the answer for one slot (owns, status, target_date, ...) with its source
  tks --workspace DIR query \"TEXT\"                  the facts and records about a phrase
  tks --workspace DIR search \"TEXT\"                 full-text search over facts, records and documents
  tks --workspace DIR timeline NAME                 how an entity's dates and status changed, by document
  tks --workspace DIR history slips --since DATE    every target-date change in a window
  tks --workspace DIR commitments [--owner X]       actions, decisions and risks with filters

Serve and run:
  tks mcp --workspace DIR                           the MCP server on stdio (the daily tools)
  tks serve --workspace DIR                         the HTTP server
  tks daily ...  /  tks agent ...                   the daily pipeline and the Level-2 agent (ingest, review, drain)

Maintain:
  tks check --workspace DIR      tks --workspace DIR seed      tks backup | verify | restore | backups ...
  tks clarify ...   tks passes ...   tks --workspace DIR extract ...   tks --workspace DIR commitments ...   tks --workspace DIR restate ...
  tks --workspace DIR init [--owner ID]   (or tks init DIR)      tks statedump DB      tks rebuild ...      tks --workspace DIR prune [--dry-run]
  tks agent redo --docs D ...   tks --workspace DIR commitments prune ...   tks --workspace DIR commitments fix undo --run RUN
  tks --workspace DIR rebind-facts ...   tks --workspace DIR staged recheck ...   tks --workspace DIR precheck ...   (undo files: docs/undo-files.md)
  tks --workspace DIR precheck undo RUN [--restore]   (drops the run's judged marks, or with --restore puts back the earlier ones)
  tks merge ...   tks split ...   tks alias_guard ...   (registry decisions: merge, split or take aliases off entities; each has undo)

tks COMMAND -h shows a command's own options.
";

/// The workspace a command names (`--workspace DIR` / `--workspace=DIR` anywhere, else `TKS_WORKSPACE`), for the site profile.
fn site_workspace(args: &[String]) -> Option<std::path::PathBuf> {
    let mut it = args.iter();
    let named = loop {
        match it.next() {
            None => break None,
            Some(a) if a == "--workspace" => break it.next().cloned(),
            Some(a) => {
                if let Some(v) = a.strip_prefix("--workspace=") {
                    break Some(v.to_string());
                }
            }
        }
    };
    let w = named.or_else(|| std::env::var("TKS_WORKSPACE").ok().filter(|v| !v.is_empty()))?;
    Some(match w.strip_prefix("~/") {
        Some(rest) => std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(rest),
        None => std::path::PathBuf::from(w),
    })
}

/// Load the site profile for the command (`tks_site::load`); false (after the message) when it does not load. Help needs none.
fn site_loads(args: &[String]) -> bool {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        return true;
    }
    match tks_site::load(site_workspace(args).as_deref()) {
        Ok(_) => true,
        Err(e) => {
            eprintln!("tks: site profile: {e}");
            false
        }
    }
}

#[allow(clippy::too_many_lines)] // one dispatch over every top-level command
fn main() -> ExitCode {
    quiet_broken_pipe();
    // the process that links tks-autopromote registers the ingest hook (the engine cannot depend on it)
    // the engine hooks (auto-promotion, provenance, package b's commitment hooks) for every command, whichever path opens the store
    tks_l1::install_hooks();
    // CH-1 (guard.rs): help for -h / --help and nothing else, a refused unknown flag
    let args = guard::args();
    // the site profile is loaded before anything reads with it: TKS_SITE, else <workspace>/config/site.json; one that does not
    // load stops the command (exit 2) instead of reading with the empty profile
    if !site_loads(&args) {
        return ExitCode::from(2);
    }
    // `tools/tks_ws.py commitments ...` (the writer CLI, package b) when its subcommand follows; any other `tks --workspace W
    // commitments ...` (no argument, the read options, -h) is the read side, as `api_cli commitments` (CX-8)
    if args.first().map(String::as_str) == Some("--workspace")
        && args.get(2).map(String::as_str) == Some("commitments")
        && args
            .get(3)
            .is_some_and(|a| commitments::SUBCOMMANDS.contains(&a.as_str()))
    {
        return commitments::run(std::path::Path::new(&args[1]), &args[3..]);
    }
    // `tks --workspace W commitments -h`: the read form's help, then where the writer's subcommands are (CX-8)
    if args.first().map(String::as_str) == Some("--workspace")
        && args.get(2).map(String::as_str) == Some("commitments")
        && args.get(3).is_some_and(|a| a == "-h" || a == "--help")
    {
        let code = api::run(&args);
        println!(
            "\nwriter subcommands: tks --workspace {} commitments {{{}}} ... (each takes -h)",
            args[1],
            commitments::SUBCOMMANDS.join(",")
        );
        return ExitCode::from(code);
    }
    // `tools/tks_ws.py clarify ...` (package c)
    if args.first().map(String::as_str) == Some("--workspace")
        && args.get(2).map(String::as_str) == Some("clarify")
    {
        return clarify::run(Some(std::path::Path::new(&args[1])), &args[3..]);
    }
    // `tks --workspace DIR sections ...` (MS-1: the section labels of meeting rows)
    // and `tks --workspace DIR commitments prune ...` (redo-prune RP-1; Rust only, not in the reference's parser)
    if let Some(code) = sections::dispatch(&args).or_else(|| commitments_prune::dispatch(&args)) {
        return code;
    }
    // SP-4: `tks [--workspace DIR] sources ...` (the lookup sources) fails plainly
    if args.first().map(String::as_str) == Some("sources")
        || (args.first().map(String::as_str) == Some("--workspace")
            && args.get(2).map(String::as_str) == Some("sources"))
    {
        return fail(&format!("tks sources: {}", clarify::REMOVED_SOURCES));
    }
    // `tks --workspace DIR redact-secrets [--dry-run]` (SEC-1)
    if args.first().map(String::as_str) == Some("--workspace")
        && args.get(2).map(String::as_str) == Some("redact-secrets")
    {
        return secrets::run(std::path::Path::new(&args[1]), &args[3..]);
    }
    // `tks --workspace DIR restate plan|apply|undo` (RX-10), `rebind-facts` (SF-4), `staged recheck` (PF-4),
    // `anchors plan|apply|undo|list` (EA-1..EA-6),
    // `precheck prepare|apply|undo|runs|policy` (RA-1..RA-8)
    if args.first().map(String::as_str) == Some("--workspace") {
        match args.get(2).map(String::as_str) {
            Some(c @ ("restate" | "rebind-facts" | "staged")) => return rebind_facts::with_restate(c, &args),
            Some("anchors") => return anchors::run(std::path::Path::new(&args[1]), &args[3..]),
            Some("precheck") => return precheck::run(std::path::Path::new(&args[1]), &args[3..]),
            // `tks --workspace DIR recall "<question>"` (RC-3)
            Some("recall") => return recall::run(std::path::Path::new(&args[1]), &args[3..]),
            // `tks --workspace DIR prune [--dry-run]` (RS-3: retention of work_item_responses)
            Some("prune") => return prune::run(std::path::Path::new(&args[1]), &args[3..]),
            // `tks --workspace DIR init [--name N] [--seed F] [--policies F] [--owner ID]`: the form every other command uses (`tks init DIR` too)
            Some("init") => return serve::init_in(&args[1], &args[3..]),
            _ => {}
        }
    }
    // `tools/tks_ws.py extract ...` (package f)
    if args.first().map(String::as_str) == Some("--workspace")
        && args.get(2).map(String::as_str) == Some("extract")
    {
        return extract::run(std::path::Path::new(&args[1]), &args[3..]);
    }
    match args.first().map(String::as_str) {
        Some("clarify") => clarify::run(None, &args[1..]),
        Some("statedump") if args.len() == 2 => {
            statedump(&args[1]).map_or_else(|e| fail(&e.to_string()), |()| ExitCode::SUCCESS)
        }
        Some("retrieve") => {
            retrieve::run("retrieve", &args).map_or_else(|e| fail(&e), |()| ExitCode::SUCCESS)
        }
        Some(cmd)
            if ["--workspace", "--db", "--corpus", "reindex", "api_cli"].contains(&cmd)
                || api::COMMANDS.contains(&cmd)
                || api::LEVEL2.contains(&cmd) =>
        {
            ExitCode::from(api::run(&args))
        }
        Some("serve") => serve::serve(&args[1..]),
        Some("mcp") => mcp::run(&args[1..]),
        Some("init") => serve::init(&args[1..]),
        Some("passes") => passes_bin(&args[1..]),
        Some("passes_links") => passes_links::run(&args[1..]),
        Some("registry_events") => registry_cli::registry_events(&args[1..]),
        Some(c @ ("split" | "merge")) => registry_cli::split_or_merge(c, &args[1..]),
        Some("alias_guard") => registry_cli::alias_guard(&args[1..]),
        Some("l1") => l1::run(&args[1..]).map_or_else(|e| fail(&e), |()| ExitCode::SUCCESS),
        Some("rebuild") => rebuild(&args).map_or_else(|e| fail(&e), |()| ExitCode::SUCCESS),
        Some("agent") => ExitCode::from(tks_agent::cli::main(&args[1..])),
        Some("daily") => ExitCode::from(tks_agent::daily::main(&args[1..])),
        Some("pull") => ExitCode::from(tks_agent::pullcli::main(&args[1..])),
        Some("check") => ExitCode::from(tks_backup::check_main(&args[1..])),
        Some(cmd @ ("backup" | "verify" | "restore" | "backups")) => backup_cmd(cmd, &args[1..]),
        // CX-7: `tks`, `tks -h`, `tks --help`, `tks help`: the short help (to stdout; a bare `tks` exits 2, as a usage error)
        None => {
            print!("{HELP}");
            ExitCode::from(2)
        }
        Some("-h" | "--help" | "help") => {
            print!("{HELP}");
            ExitCode::SUCCESS
        }
        _ => {
            eprint!("tks: unknown command\n\n{HELP}");
            ExitCode::from(2)
        }
    }
}

/// `tks backup | verify | restore | backups` (tks-backup); a restore that succeeded rebuilds the read caches (CA-2).
fn backup_cmd(cmd: &str, args: &[String]) -> ExitCode {
    let code = tks_backup::main(cmd, args);
    if cmd == "restore" && code == 0 {
        rebuild_after_restore(args);
    }
    ExitCode::from(code)
}

/// CA-2: a backup leaves the derived read caches out (`out/*/cache`, `out/cache`, `cache/rs-*`), so `tks restore` rebuilds what a
/// writer's refresh builds (the search index and the mention layer, `tks_history::refresh`) from the restored store, read-only; the
/// other caches (the asks and commitments views, the score caches, `docstate-rs.sqlite`) are built by their first reader, as after
/// any write. Never fails the restore: a workspace that does not open is reported on stderr and left as restored.
fn rebuild_after_restore(args: &[String]) {
    let Some(target) = args
        .windows(2)
        .find(|w| w[0] == "--target")
        .map(|w| tks_backup::expand_user(&w[1]))
    else {
        return;
    };
    let t0 = std::time::Instant::now();
    let _ = tks_engine::read::set_provenance_fn(retrieve::provenance_fn);
    let opened = Workspace::open(&target, true, None)
        .map_err(|e| e.to_string())
        .and_then(|ws| tks_engine::facade::Tks::open(ws, true).map_err(|e| e.message));
    match opened {
        Ok(kb) => {
            tks_history::refresh(&kb.store);
            eprintln!(
                "rebuilt the read caches of {} in {:.1} s",
                target.display(),
                t0.elapsed().as_secs_f64()
            );
        }
        Err(e) => eprintln!("the read caches were not rebuilt: {e}"),
    }
}
