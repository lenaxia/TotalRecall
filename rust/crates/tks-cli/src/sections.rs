//! `tks --workspace DIR sections plan [--out F] | apply --plan F --undo-file U | undo --undo-file U` (MS-1): the section labels of
//! meeting-summary rows in the sidecar `<corpus_out>/record_sections.json` ([`tks_engine::sections`]). `plan` reads only; `apply`
//! writes the sidecar after saving it to the undo file; `undo` restores it.

use std::path::Path;
use std::process::ExitCode;

use serde_json::Value;
use tks_engine::sections;
use tks_workspace::Workspace;

pub(crate) const USAGE: &str = "usage: tks --workspace DIR sections plan [--out FILE] | apply --plan FILE --undo-file FILE | undo --undo-file FILE";

fn opt<'a>(args: &'a [String], k: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == k)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn go(root: &Path, args: &[String]) -> Result<(), String> {
    let cmd = args.first().map_or("", String::as_str);
    let e = |x: tks_core::Error| x.message;
    match cmd {
        "plan" => {
            let ws = Workspace::open(root, true, None).map_err(e)?;
            let store = ws.open_store_raw(true).map_err(e)?;
            let p = sections::plan(&store, &ws).map_err(e)?;
            println!("{}", tks_core::pyjson::dumps(&p["counts"]));
            if let Some(o) = opt(args, "--out") {
                std::fs::write(o, tks_core::pyjson::dumps_indent(&p, 1)).map_err(|x| x.to_string())?;
            }
        }
        "apply" => {
            let (Some(pf), Some(u)) = (opt(args, "--plan"), opt(args, "--undo-file")) else {
                return Err(USAGE.into());
            };
            let ws = Workspace::open(root, false, None).map_err(e)?;
            let plan: Value =
                tks_core::json::parse_str(&std::fs::read_to_string(pf).map_err(|x| x.to_string())?)
                    .map_err(|x| x.to_string())?;
            println!(
                "{}",
                tks_core::pyjson::dumps(&sections::apply(&ws, &plan, Path::new(u)).map_err(e)?)
            );
        }
        "undo" => {
            let Some(u) = opt(args, "--undo-file") else {
                return Err(USAGE.into());
            };
            let ws = Workspace::open(root, false, None).map_err(e)?;
            println!(
                "{}",
                tks_core::pyjson::dumps(&sections::undo(&ws, Path::new(u)).map_err(e)?)
            );
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

/// `tks --workspace DIR sections ARGS`.
pub fn run(root: &Path, args: &[String]) -> ExitCode {
    match go(root, args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(m) => {
            eprintln!("{m}");
            ExitCode::from(2)
        }
    }
}

/// `tks --workspace DIR sections ARGS` when `args` are that command, else `None`.
pub fn dispatch(args: &[String]) -> Option<ExitCode> {
    (args.first().map(String::as_str) == Some("--workspace")
        && args.get(2).map(String::as_str) == Some("sections"))
    .then(|| run(Path::new(&args[1]), &args[3..]))
}
