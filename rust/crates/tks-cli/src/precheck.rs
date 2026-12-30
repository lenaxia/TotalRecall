//! `tks --workspace DIR precheck prepare|apply|undo|runs|policy` (DECISIONS RA-1..RA-8): the pack pre-check. The binary prepares the
//! evidence and applies what two independent judges agree on; the judges are an agent sub-step of the daily run.
//!
//! * `prepare [--items N] [--offset K] [--min-docs M]`: the first N blocking items in pack order (default `policies.poc.precheck.items`),
//!   written to `<corpus>/precheck/prepared-<stamp>.json`; read only on the store. `--min-docs` (SG-5): the items of the review
//!   focused as `tks agent review-pack --min-docs M` focuses it.
//! * `apply PREPARED VERDICTS_A VERDICTS_B [--dry-run]`: auto-resolve / promote / pre-fill under the policy; prints the report.
//! * `undo RUN [--restore]`: undo every decision of one apply and drop its pre-fills; the judged marks of its items are dropped, or with
//!   `--restore` put back to what they were before the run (debt5 D5-5).
//! * `runs`: the applies; `policy`: the policy in force.

use serde_json::json;
use std::path::Path;
use std::process::ExitCode;
use tks_workspace::Workspace;

const USAGE: &str = "usage: tks --workspace DIR precheck prepare [--items N] [--offset K] [--min-docs M]\n       \
tks --workspace DIR precheck apply PREPARED VERDICTS_A VERDICTS_B [--dry-run]\n       \
tks --workspace DIR precheck undo RUN      (undoes the decisions; DROPS the run's pre-fills and the judged marks of its items)\n       \
tks --workspace DIR precheck undo RUN --restore   (the same, but each item's judged mark goes back to what it was before the run)\n       \
tks --workspace DIR precheck runs | policy\n";

fn opt<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn pos(args: &[String]) -> Vec<&str> {
    let mut out = Vec::new();
    let mut skip = false;
    for a in args.iter().skip(1) {
        if skip {
            skip = false;
            continue;
        }
        if a == "--items" || a == "--offset" || a == "--min-docs" {
            skip = true;
            continue;
        }
        if !a.starts_with("--") {
            out.push(a.as_str());
        }
    }
    out
}

const FLAGS: [&str; 7] = [
    "--items",
    "--min-docs",
    "--offset",
    "--dry-run",
    "--json",
    "--help",
    "--restore",
];

#[allow(clippy::too_many_lines)] // one arm per subcommand
fn go(root: &Path, args: &[String]) -> Result<(), String> {
    let e = |x: tks_core::Error| x.message;
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{USAGE}");
        return Ok(());
    }
    if let Some(bad) = args
        .iter()
        .find(|a| a.starts_with('-') && !FLAGS.contains(&a.as_str()))
    {
        return Err(format!("{USAGE}unrecognized arguments: {bad}"));
    }
    let cmd = args.first().map_or("", String::as_str);
    if cmd != "undo" && args.iter().any(|a| a == "--restore") {
        return Err(format!("{USAGE}--restore is for undo only"));
    }
    let dry = args.iter().any(|a| a == "--dry-run");
    // PC-1 (D3F-9): `undo` has no dry run; refused before the workspace is opened, so nothing is undone or written
    if cmd == "undo" && dry {
        return Err(format!(
            "{USAGE}--dry-run is not for undo (it would undo); read the run with `precheck runs`"
        ));
    }
    let readonly = matches!(cmd, "prepare" | "runs" | "policy") || (cmd == "apply" && dry);
    let ws = Workspace::open(root, readonly, None).map_err(e)?;
    let pol = tks_review::precheck::policy(&ws);
    let print = |v: &serde_json::Value| println!("{}", tks_core::pyjson::dumps_indent(v, 1));
    match cmd {
        "policy" => print(
            &json!({"enabled": pol.enabled, "auto_resolve": pol.auto_resolve, "prefill": pol.prefill,
                                  "promote": pol.promote, "items": pol.items, "min_confidence": pol.min_confidence,
                                  "promote_min_docs": pol.promote_min_docs, "promote_min_confidence": pol.promote_min_confidence,
                                  "choices": pol.choices, "proposals": pol.proposals}),
        ),
        "runs" => print(&json!(tks_review::precheck::runs(&ws))),
        "prepare" => {
            let n = opt(args, "--items")
                .and_then(|x| x.parse().ok())
                .unwrap_or(pol.items);
            let k = opt(args, "--offset").and_then(|x| x.parse().ok()).unwrap_or(0);
            let store = ws.open_store_raw(true).map_err(e)?;
            tks_triage::set_default_doc_loader(tks_triage::docs::manifest_loader(&ws));
            let m = opt(args, "--min-docs").and_then(|x| x.parse().ok()).unwrap_or(1);
            print(&tks_review::precheck::prepare_focus(&store, &ws, n, k, m).map_err(e)?);
        }
        "apply" => {
            let p = pos(args);
            let [prep, va, vb] = p[..] else {
                return Err(USAGE.into());
            };
            let _lock = if dry {
                None
            } else {
                Some(ws.lock(60.0, 0.5).map_err(e)?)
            };
            let store = ws.open_store_raw(dry).map_err(e)?;
            tks_triage::set_default_doc_loader(tks_triage::docs::manifest_loader(&ws));
            let r =
                tks_review::precheck::apply(&store, &ws, Path::new(prep), Path::new(va), Path::new(vb), dry)
                    .map_err(e)?;
            if args.iter().any(|a| a == "--json") {
                print(&r);
            } else {
                println!(
                    "precheck {} ({}): {}",
                    r["run"].as_str().unwrap_or(""),
                    if dry { "dry run" } else { "applied" },
                    r["counts"]
                );
                for it in r["items"].as_array().into_iter().flatten() {
                    println!(
                        "  {:<13} {:<40} {}  ({})",
                        it["outcome"].as_str().unwrap_or(""),
                        it["head"]
                            .as_str()
                            .unwrap_or("")
                            .chars()
                            .take(40)
                            .collect::<String>(),
                        it["answer"].as_str().unwrap_or("-"),
                        it["why"].as_str().unwrap_or("")
                    );
                }
                if !dry {
                    eprintln!("{}", undo_hint(root, r["run"].as_str().unwrap_or("")));
                }
            }
        }
        "undo" => {
            let p = pos(args);
            let [run] = p[..] else {
                return Err(USAGE.into());
            };
            let restore = args.iter().any(|a| a == "--restore");
            let _lock = ws.lock(60.0, 0.5).map_err(e)?;
            let store = ws.open_store_raw(false).map_err(e)?;
            let r = if restore {
                tks_review::precheck::undo_restoring(&store, &ws, run)
            } else {
                tks_review::precheck::undo(&store, &ws, run)
            };
            print(&r.map_err(e)?);
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

/// PC-1 (D3F-9): the line an apply writes to stderr, naming both undo forms.
fn undo_hint(root: &Path, run: &str) -> String {
    let w = root.display();
    format!(
        "undo: tks --workspace {w} precheck undo {run}   (drops the judged marks of its items)\n      \
         tks --workspace {w} precheck undo {run} --restore   (puts each item's judged mark back to what it was before the run)"
    )
}

/// The command; exit 2 on a usage error, 1 on any other error.
pub fn run(root: &Path, args: &[String]) -> ExitCode {
    match go(root, args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(m) if m.starts_with(USAGE) => {
            eprint!("{m}");
            if m != USAGE {
                eprintln!();
            }
            ExitCode::from(2)
        }
        Err(m) => {
            eprintln!("error: {m}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    /// PC-1: the apply's undo hint (stderr) names both forms of the undo.
    #[test]
    fn undo_hint_names_both_forms() {
        let h = super::undo_hint(std::path::Path::new("/w/tks-live"), "pc-20300101T000000Z");
        assert!(h.contains("tks --workspace /w/tks-live precheck undo pc-20300101T000000Z   ("));
        assert!(h.contains("precheck undo pc-20300101T000000Z --restore   ("));
        assert_eq!(h.lines().count(), 2);
    }
}
