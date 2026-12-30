//! `tks --workspace DIR prune [--dry-run] [--json]` (sources-prune RS-3): the retention of `work_item_responses`
//! (`tks_tasks::prune`, policy `retention.keep_responses_days`). `--dry-run` opens the database read-only and only counts.

use std::path::Path;
use std::process::ExitCode;
use tks_workspace::Workspace;

const USAGE: &str = "usage: tks --workspace DIR prune [--dry-run] [--json]\n";

pub fn run(root: &Path, args: &[String]) -> ExitCode {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if let Some(a) = args.iter().find(|a| *a != "--dry-run" && *a != "--json") {
        eprintln!("tks prune: unknown argument {a}\n{}", USAGE.trim_end());
        return ExitCode::from(2);
    }
    let dry = args.iter().any(|a| a == "--dry-run");
    let res = Workspace::open(root, dry, None)
        .and_then(|ws| {
            let store = ws.open_store_raw(dry)?;
            tks_tasks::prune::prune_responses(&store, &ws, dry)
        })
        .map_err(|e| format!("{}: {}", e.code, e.message));
    match res {
        Ok(r) => {
            if args.iter().any(|a| a == "--json") {
                println!("{}", tks_core::pyjson::dumps_indent(&r, 1));
            } else {
                println!("{}", tks_tasks::prune::line(&r));
            }
            ExitCode::SUCCESS
        }
        Err(m) => {
            eprintln!("tks prune: {m}");
            ExitCode::from(2)
        }
    }
}
