//! `tks --workspace DIR anchors plan|apply|undo|list` (DECISIONS EA-1..EA-6): provisional entities from identity anchors
//! (`tks_anchors`).
//!
//! * `plan [--out FILE] [--json]`: the counts (and with `--out` the whole plan); read only.
//! * `apply [--plan FILE]`: ONE event with every new provisional entity and alias (nothing new: no event).
//! * `undo EVENT`: the provisional set without that event.
//! * `list`: the events, live and undone.

use serde_json::Value;
use std::path::Path;
use std::process::ExitCode;
use tks_workspace::Workspace;

const USAGE: &str = "usage: tks --workspace DIR anchors plan [--out FILE] [--json]\n       \
tks --workspace DIR anchors apply [--plan FILE]\n       \
tks --workspace DIR anchors evidence [--dry-run] [--json]\n       \
tks --workspace DIR anchors undo EVENT\n       \
tks --workspace DIR anchors list\n";

fn opt<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn kv(m: &Value) -> String {
    m.as_object()
        .map(|o| {
            o.iter()
                .map(|(k, v)| format!("{k} {v}"))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

fn lines(plan: &Value) -> Vec<String> {
    let c = &plan["counts"];
    vec![
        format!(
            "anchors ({}): {} new provisional entities, {} provisional aliases, {} conflicts; {} live; {} documents, {} registry entities",
            plan["policy"]["anchors"].as_str().unwrap_or(""),
            c["new_entities"],
            c["new_aliases"],
            c["conflicts"],
            c["live_provisional"],
            c["documents"],
            c["registry_entities"]
        ),
        format!("  by kind: {}", kv(&c["by_kind"])),
        format!("  by type: {}", kv(&c["by_type"])),
        format!("  aliases by kind: {}", kv(&c["aliases_by_kind"])),
        format!(
            "  staged owns/uses rows touching them (stay staged, no edge): {} ({}); facts promoted {}; review groups changed {}",
            c["edges_withheld"]["total"],
            kv(&c["edges_withheld"]),
            c["facts_promoted"],
            c["review_groups_changed"]
        ),
    ]
}

fn go(root: &Path, args: &[String]) -> Result<(), String> {
    let e = |x: tks_core::Error| x.message;
    let cmd = args.first().map_or("", String::as_str);
    let readonly =
        matches!(cmd, "plan" | "list") || (cmd == "evidence" && args.iter().any(|a| a == "--dry-run"));
    let ws = Workspace::open(root, readonly, None).map_err(e)?;
    match cmd {
        "plan" => {
            let store = ws.open_store_raw(true).map_err(e)?;
            let plan = tks_anchors::plan(&ws, &store).map_err(e)?;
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
            let store = ws.open_store_raw(true).map_err(e)?;
            let plan: Option<Value> = match opt(args, "--plan") {
                Some(p) => Some(
                    tks_core::json::parse_str(&std::fs::read_to_string(p).map_err(|x| x.to_string())?)
                        .map_err(|x| x.to_string())?,
                ),
                None => None,
            };
            let r = tks_anchors::apply(&ws, &store, plan.as_ref()).map_err(e)?;
            println!(
                "anchors apply: event {} with {} provisional entities and {} aliases (undo: tks --workspace DIR anchors undo EVENT)",
                r["event_id"].as_str().unwrap_or("none"),
                r["entities"],
                r["aliases"]
            );
        }
        "evidence" => {
            // WP3-6: fill only the empty evidence of existing provisional entities (one undoable event)
            let store = ws.open_store_raw(true).map_err(e)?;
            if args.iter().any(|a| a == "--dry-run") {
                let p = tks_anchors::evidence_plan(&ws, &store).map_err(e)?;
                if args.iter().any(|a| a == "--json") {
                    println!("{}", tks_core::pyjson::dumps_indent(&p, 1));
                } else {
                    let c = &p["counts"];
                    println!(
                        "anchors evidence (dry run): {} of {} live provisional entities have no evidence; {} would be filled, {} the scan finds without evidence, {} the scan no longer finds",
                        c["empty_evidence"],
                        c["live_provisional"],
                        c["fill"],
                        c["scan_finds_no_evidence"],
                        c["scan_finds_no_anchor"]
                    );
                }
            } else {
                let r = tks_anchors::evidence_apply(&ws, &store).map_err(e)?;
                println!(
                    "anchors evidence: event {} filled the evidence of {} provisional entities (undo: tks --workspace DIR anchors undo EVENT)",
                    r["event_id"].as_str().unwrap_or("none"),
                    r["evidence"]
                );
            }
        }
        "undo" => {
            let ev = args.get(1).ok_or("undo needs EVENT")?;
            let r = tks_anchors::undo(&ws, ev).map_err(e)?;
            println!(
                "anchors undo: event {ev} ({} entities, {} aliases) undone; {} provisional entities live",
                r["entities"], r["aliases"], r["live_provisional"]
            );
        }
        "list" => {
            let r = tks_anchors::list(&ws).map_err(e)?;
            for x in r["events"].as_array().into_iter().flatten() {
                println!(
                    "{} {} {} {}",
                    x["event_id"].as_str().unwrap_or(""),
                    x["created_at"].as_str().unwrap_or(""),
                    x["state"].as_str().unwrap_or(""),
                    kv(&x["counts"])
                );
            }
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
            eprintln!("tks anchors: {m}");
            ExitCode::from(2)
        }
    }
}
