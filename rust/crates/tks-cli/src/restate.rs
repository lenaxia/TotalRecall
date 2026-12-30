//! `tks --workspace DIR restate plan|apply|undo` (DECISIONS RX-10): re-date stored facts by the date their text gives the value
//! (`tks_engine::restate`).
//!
//! * `plan [--docs ID,...] [--out FILE] [--json]`: the counts (and with `--out` the whole plan); read only.
//! * `apply (--plan FILE | [--docs ID,...]) --undo-file FILE`: write the rows, after writing the undo file.
//! * `undo FILE`: restore the rows of an undo file that still carry the re-dated value.

use serde_json::Value;
use std::path::Path;
use std::process::ExitCode;
use tks_workspace::Workspace;

const USAGE: &str = "usage: tks --workspace DIR restate plan [--docs ID,...] [--out FILE] [--json]\n       \
tks --workspace DIR restate apply (--plan FILE | [--docs ID,...]) --undo-file FILE\n       \
tks --workspace DIR restate undo FILE\n";

fn opt<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn lines(plan: &Value) -> Vec<String> {
    let c = &plan["counts"];
    let mut out = vec![format!(
        "restate: {} of {} rows re-dated in {} documents ({} rows without a document text)",
        c["changes"], c["rows_checked"], c["documents"], c["rows_without_text"]
    )];
    for k in ["by_table", "by_predicate", "by_basis", "by_confidence"] {
        if let Some(m) = c[k].as_object().filter(|m| !m.is_empty()) {
            let parts: Vec<String> = m.iter().map(|(a, b)| format!("{a} {b}")).collect();
            out.push(format!("  {}: {}", k.trim_start_matches("by_"), parts.join(", ")));
        }
    }
    out
}

fn go(root: &Path, args: &[String]) -> Result<(), String> {
    let e = |x: tks_core::Error| x.message;
    let cmd = args.first().map_or("", String::as_str);
    let docs: Option<Vec<String>> = opt(args, "--docs").map(|d| d.split(',').map(str::to_string).collect());
    let readonly = cmd == "plan";
    let ws = Workspace::open(root, readonly, None).map_err(e)?;
    let store = ws.open_store_raw(readonly).map_err(e)?;
    match cmd {
        "plan" => {
            let plan = tks_engine::restate::plan(&ws, &store, docs.as_deref()).map_err(e)?;
            if let Some(o) = opt(args, "--out") {
                std::fs::write(o, tks_core::pyjson::dumps_indent(&plan, 1)).map_err(|x| x.to_string())?;
            }
            if args.iter().any(|a| a == "--json") {
                println!("{}", tks_core::pyjson::dumps_indent(&plan["counts"], 1));
            } else {
                println!("{}", lines(&plan).join("\n"));
            }
        }
        "apply" => {
            let undo = opt(args, "--undo-file").ok_or("apply needs --undo-file FILE")?;
            let plan: Value = match opt(args, "--plan") {
                Some(p) => tks_core::json::parse_str(&std::fs::read_to_string(p).map_err(|x| x.to_string())?)
                    .map_err(|x| x.to_string())?,
                None => tks_engine::restate::plan(&ws, &store, docs.as_deref()).map_err(e)?,
            };
            let r = tks_engine::restate::apply(&store, &plan, Path::new(undo)).map_err(e)?;
            println!(
                "restate apply: {} rows re-dated, {} skipped (changed since the plan); undo file {}",
                r["applied"], r["skipped"], undo
            );
        }
        "undo" => {
            let f = args.get(1).ok_or("undo needs FILE")?;
            let r = tks_engine::restate::undo(&store, Path::new(f)).map_err(e)?;
            println!(
                "restate undo: {} rows restored, {} skipped",
                r["restored"], r["skipped"]
            );
        }
        _ => return Err(USAGE.trim_end().to_string()),
    }
    Ok(())
}

pub fn run(root: &Path, args: &[String]) -> ExitCode {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    match go(root, args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(m) => {
            eprintln!("tks restate: {m}");
            ExitCode::from(2)
        }
    }
}
