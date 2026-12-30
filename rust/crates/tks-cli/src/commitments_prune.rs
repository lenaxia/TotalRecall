//! `tks --workspace DIR commitments prune [--docs DOC ...] (--dry-run | --undo-file FILE) [--json]` and
//! `commitments prune --restore FILE` (redo-prune RP-1, rederive-drift D3): remove the commitment rows whose record the document's
//! current answer no longer yields ([`tks_commitment_fix::prune`]). `--dry-run` opens the database read-only and prints the counts and
//! every row id it would remove or keep. Only SUPERSEDED rows are removed (the answer still quotes their sentence); `--vanished` also
//! removes the rows whose sentence no record quotes any more (read them first: a re-extraction can drop a real item). The undo file, the mode flags, the lock and the exit codes follow [`crate::undo_file`]
//! (D3F-7..D3F-9). Run it after `commitments apply` (or a reconcile) of the documents, then `commitments fix plan` / `apply`.

use serde_json::{Value, json};
use std::path::Path;
use std::process::ExitCode;
use tks_commitment_fix::prune;
use tks_workspace::Workspace;

use crate::undo_file::{self, Fail};

const USAGE: &str = "usage: tks --workspace DIR commitments prune [--docs DOC [DOC ...]] [--vanished] (--dry-run | --undo-file FILE) [--json]\n       \
tks --workspace DIR commitments prune --restore FILE\n";

fn e(x: &tks_core::Error) -> Fail {
    Fail::Refused(format!("{}: {}", x.code, x.message))
}

struct Args {
    docs: Option<Vec<String>>,
    dry: bool,
    json: bool,
    vanished: bool,
    undo: Option<String>,
    restore: Option<String>,
}

fn parse(args: &[String]) -> Result<Args, Fail> {
    let mut a = Args {
        docs: None,
        dry: false,
        json: false,
        vanished: false,
        undo: None,
        restore: None,
    };
    let mut i = 0;
    while i < args.len() {
        let x = args[i].as_str();
        match x {
            "--dry-run" => a.dry = true,
            "--json" => a.json = true,
            "--vanished" => a.vanished = true,
            "--undo-file" | "--restore" => {
                let Some(v) = args.get(i + 1).filter(|v| !v.starts_with("--")) else {
                    return Err(Fail::Usage(format!("{USAGE}{x} needs a value")));
                };
                if x == "--undo-file" {
                    a.undo = Some(v.clone());
                } else {
                    a.restore = Some(v.clone());
                }
                i += 1;
            }
            "--docs" => {
                let mut d = Vec::new();
                while let Some(v) = args.get(i + 1).filter(|v| !v.starts_with("--")) {
                    d.push(v.clone());
                    i += 1;
                }
                if d.is_empty() {
                    return Err(Fail::Usage(format!(
                        "{USAGE}--docs needs at least one document id"
                    )));
                }
                a.docs.get_or_insert_with(Vec::new).extend(d);
            }
            _ => return Err(Fail::Usage(format!("{USAGE}unrecognized arguments: {x}"))),
        }
        i += 1;
    }
    Ok(a)
}

fn short(v: &Value) -> String {
    let t = v.as_str().unwrap_or_default();
    let t: String = t.chars().take(100).collect();
    t.replace('\n', " ")
}

fn print_plan(plan: &Value) {
    println!("{}", prune::line(plan));
    for r in plan["remove"].as_array().into_iter().flatten() {
        println!(
            "  - {} {} {} ({}): {}",
            r["rec_id"].as_str().unwrap_or_default(),
            r["doc"].as_str().unwrap_or_default(),
            r["kind"].as_str().unwrap_or_default(),
            r["stale"].as_str().unwrap_or_default(),
            short(&r["text"])
        );
    }
    for r in plan["kept"].as_array().into_iter().flatten() {
        let why: Vec<&str> = r["keep"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        println!(
            "  = {} {} kept ({}): {}",
            r["rec_id"].as_str().unwrap_or_default(),
            r["doc"].as_str().unwrap_or_default(),
            why.join(","),
            short(&r["text"])
        );
    }
}

fn go(root: &Path, args: &[String]) -> Result<(), Fail> {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{USAGE}");
        return Ok(());
    }
    let a = parse(args)?;
    if let Some(f) = a.restore.as_deref() {
        if a.dry || a.undo.is_some() || a.docs.is_some() || a.vanished {
            return Err(Fail::Usage(format!("{USAGE}--restore takes no other option")));
        }
        let undo = undo_file::read_undo(f, prune::KIND, root)?;
        let ws = Workspace::open(root, false, None).map_err(|x| e(&x))?;
        let store = ws.open_store_raw(false).map_err(|x| e(&x))?;
        let _guard = ws.lock(60.0, 0.05).map_err(|x| e(&x))?;
        let r = prune::restore(&store, &ws, &undo).map_err(|x| e(&x))?;
        println!("{}", tks_core::pyjson::dumps(&r));
        return Ok(());
    }
    let undo = undo_file::mode(a.dry, a.undo.as_deref(), USAGE)?;
    if let Some(u) = undo {
        undo_file::refuse_existing(u)?;
    }
    let ws = Workspace::open(root, undo.is_none(), None).map_err(|x| e(&x))?;
    let store = ws.open_store_raw(undo.is_none()).map_err(|x| e(&x))?;
    let Some(u) = undo else {
        let mut plan = prune::plan(&store, &ws, a.docs.as_deref(), a.vanished).map_err(|x| e(&x))?;
        if a.json {
            plan["dry_run"] = json!(true);
            println!("{}", tks_core::pyjson::dumps_indent(&plan, 1));
        } else {
            print_plan(&plan);
        }
        return Ok(());
    };
    let _guard = ws.lock(60.0, 0.05).map_err(|x| e(&x))?;
    let plan = prune::plan(&store, &ws, a.docs.as_deref(), a.vanished).map_err(|x| e(&x))?;
    let mut doc = prune::undo_doc(&store, &ws, &plan).map_err(|x| e(&x))?;
    doc["docs"] = a.docs.as_ref().map_or(Value::Null, |d| json!(d));
    doc["plan"] = json!({"remove": plan["remove"].as_array().map_or(0, Vec::len),
                         "kept": plan["kept"], "by_doc": plan["by_doc"]});
    undo_file::write_new(u, &undo_file::with_header(prune::KIND, root, &doc))?;
    let r = prune::apply(&store, &ws, &doc).map_err(|x| e(&x))?;
    if a.json {
        println!(
            "{}",
            tks_core::pyjson::dumps_indent(&json!({"plan": plan, "applied": r, "undo_file": u}), 1)
        );
    } else {
        print_plan(&plan);
        println!(
            "removed {} row(s), {} row_revisions, {} correction(s), released {} hide(s); undo file {u}",
            r["removed"], r["row_revisions"], r["corrections"], r["released"]
        );
    }
    eprintln!(
        "undo: tks --workspace {} commitments prune --restore {u}",
        root.display()
    );
    Ok(())
}

/// `tks --workspace DIR commitments prune ARGS`.
pub fn run(root: &Path, args: &[String]) -> ExitCode {
    undo_file::exit("commitments prune", go(root, args))
}

/// `Some(exit)` when `args` are `--workspace W commitments prune ...`.
pub fn dispatch(args: &[String]) -> Option<ExitCode> {
    (args.first().map(String::as_str) == Some("--workspace")
        && args.get(2).map(String::as_str) == Some("commitments")
        && args.get(3).map(String::as_str) == Some("prune"))
    .then(|| run(Path::new(&args[1]), &args[4..]))
}
