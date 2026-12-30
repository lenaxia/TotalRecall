//! `tks --workspace DIR rebind-facts (--split ID | --removal ID) (--dry-run | --undo-file FILE)` and `rebind-facts undo FILE`
//! (DECISIONS SF-4): the one-off catch-up for a split or an alias removal applied BEFORE SF-1, whose confirmed facts were left on
//! the old entity. It runs the same rebind a split / removal now runs in its own unit ([`tks_registry::facts::rebind`]) without
//! re-applying the decision, writes the undo file first, then the rows in one transaction. `undo FILE` restores them exactly
//! ([`tks_registry::facts::restore`]). The registry log is not written: undo this BEFORE an undo of the split or removal itself.
//! The undo file, the mode flags, the lock and the exit codes follow [`crate::undo_file`] (D3F-7..D3F-9).

use serde_json::{Value, json};
use std::path::Path;
use std::process::ExitCode;
use tks_store::Store;
use tks_workspace::Workspace;

use crate::undo_file::{self, Fail};

const USAGE: &str = "usage: tks --workspace DIR rebind-facts (--split SPLIT_ID | --removal REMOVAL_ID) (--dry-run | --undo-file FILE)\n       \
tks --workspace DIR rebind-facts undo FILE\n";

fn opt<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn strs(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(str::to_string))
        .collect()
}

/// `(from, moved surfaces, decision id)` of the named live decision.
fn decision(
    ws: &Workspace,
    store: &dyn Store,
    args: &[String],
) -> Result<(String, Vec<String>, String), String> {
    let e = |x: tks_core::Error| x.message;
    let log = ws.registry_log();
    if let Some(sid) = opt(args, "--split") {
        let evs = tks_registry::split::events(&log, false).map_err(e)?;
        let ev = evs
            .iter()
            .rev()
            .find(|(_, ev)| ev.get("split_id").and_then(Value::as_str) == Some(sid))
            .map(|(_, ev)| ev.clone())
            .ok_or_else(|| format!("no live split {sid} in the registry log"))?;
        let src = ev
            .get("entity_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let new = ev
            .get("new_entity_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if ev.get("rebound_facts").is_some() {
            return Err(format!("split {sid} already rebound its facts"));
        }
        let mut moved = store.aliases_of(&new).map_err(e)?;
        if let Some(n) = ev.get("name").and_then(Value::as_str) {
            moved.push(n.to_string());
        }
        return Ok((src, moved, sid.to_string()));
    }
    if let Some(rid) = opt(args, "--removal") {
        let evs = tks_registry::alias_guard::events(&log, false).map_err(e)?;
        let ev = evs
            .iter()
            .rev()
            .find(|(_, ev)| ev.get("removal_id").and_then(Value::as_str) == Some(rid))
            .map(|(_, ev)| ev.clone())
            .ok_or_else(|| format!("no live alias_remove {rid} in the registry log"))?;
        if ev.get("unbound").and_then(|u| u.get("facts")).is_some() {
            return Err(format!("alias_remove {rid} already rebound its facts"));
        }
        let src = ev
            .get("entity_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        return Ok((src, strs(ev.get("aliases")), rid.to_string()));
    }
    Err(USAGE.trim_end().to_string())
}

/// The `kind` of a rebind-facts undo file (D3F-9).
pub const KIND: &str = "tks-rebind-facts-undo";

fn go(root: &Path, args: &[String]) -> Result<(), Fail> {
    let e = |x: tks_core::Error| Fail::Refused(x.message);
    let ws = Workspace::open(root, false, None).map_err(e)?;
    if args.first().map(String::as_str) == Some("undo") {
        let [_, f] = args else {
            return Err(Fail::Usage(USAGE.trim_end().to_string()));
        };
        let doc = undo_file::read_undo(f, KIND, root)?;
        // D3F-8: the lock of every registry writer, so the undo never runs beside a daily run
        let _lock = ws.lock(60.0, 0.5).map_err(e)?;
        let store = ws.open_store_raw(false).map_err(e)?;
        let recs = doc["facts"].as_array().cloned().unwrap_or_default();
        let n =
            tks_store::in_transaction(&store, || tks_registry::facts::restore(&store, &recs)).map_err(e)?;
        println!("rebind-facts undo: {n} of {} fact(s) restored", recs.len());
        return Ok(());
    }
    undo_file::check_flags(
        args,
        &["--dry-run"],
        &["--split", "--removal", "--undo-file"],
        USAGE,
    )?;
    let dry = args.iter().any(|a| a == "--dry-run");
    let undo = undo_file::mode(dry, opt(args, "--undo-file"), USAGE)?;
    if let Some(u) = undo {
        undo_file::refuse_existing(u)?;
    }
    let _lock = if dry {
        None
    } else {
        Some(ws.lock(60.0, 0.5).map_err(e)?)
    };
    let store = ws.open_store_raw(false).map_err(e)?;
    let (src, moved, id) = decision(&ws, &store, args).map_err(|m| {
        if m == USAGE.trim_end() {
            Fail::Usage(m)
        } else {
            Fail::Refused(m)
        }
    })?;
    store.begin().map_err(e)?;
    let recs = match tks_registry::facts::rebind(&store, &src, &moved) {
        Ok(r) => r,
        Err(x) => {
            let _ = store.rollback();
            return Err(Fail::Refused(x.message));
        }
    };
    let out = json!({"decision": id, "from": src, "dry_run": dry, "facts": recs});
    if let Some(u) = undo {
        if let Err(x) = undo_file::write_new(u, &undo_file::with_header(KIND, root, &out)) {
            let _ = store.rollback();
            return Err(Fail::Refused(x));
        }
        store.commit().map_err(e)?;
    } else {
        store.rollback().map_err(e)?;
    }
    println!("{}", tks_core::pyjson::dumps_indent(&out, 1));
    if let Some(u) = undo {
        eprintln!(
            "undo: tks --workspace {} rebind-facts undo {u}   (run it BEFORE any undo of {id})",
            root.display()
        );
    }
    Ok(())
}

pub fn run(root: &Path, args: &[String]) -> ExitCode {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if args.is_empty() {
        return undo_file::exit("rebind-facts", Err(Fail::Usage(USAGE.trim_end().to_string())));
    }
    undo_file::exit("rebind-facts", go(root, args))
}

/// The fact-row maintenance commands of `tks --workspace DIR`: `restate` (RX-10), `rebind-facts` (SF-4) and `staged recheck` (PF-4).
/// `args` is the whole command line after `tks`: `--workspace DIR <cmd> ...`.
pub fn with_restate(cmd: &str, args: &[String]) -> ExitCode {
    let root = Path::new(&args[1]);
    if cmd == "restate" {
        crate::restate::run(root, &args[3..])
    } else if cmd == "staged" {
        crate::staged::run(root, &args[3..])
    } else {
        run(root, &args[3..])
    }
}
