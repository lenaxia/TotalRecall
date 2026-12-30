//! `clarify auto --dry-run [--full]` on a database, printed in the capture format of `conformance/runner/rust/rebuild_h.py`
//! (`capture_text`): the Rust side of the auto-on rebuild comparison. Nothing is written (a dry run reads only).
//!
//! `cargo run --release -p tks-autopromote --example auto_capture -- DB CORPUS_DIR [--full] [--apply LOG_DIR] [--log]`
//!
//! `--log` prints `auto_log` and the provenance maps of the database instead of running anything.
//!
//! `--apply LOG_DIR` runs for real instead (the database IS changed; the registry events go to `LOG_DIR/registry_log.jsonl`, never
//! to the corpus) and prints the same capture, whose `applied=` flags are then true.

use serde_json::json;
use std::path::PathBuf;
use tks_autopromote::model::{Report, RunOpts};
use tks_autopromote::run::{docs_from_manifest, run};
use tks_core::numeric::q3;
use tks_store::{OpenMode, SqliteStore};
use tks_workspace::Workspace;

fn j(s: &str) -> String {
    tks_core::pyval::py_json_dumps(&json!(s))
}

fn opt(s: Option<&str>) -> String {
    s.map_or_else(|| "None".to_string(), str::to_string)
}

fn capture_text(rep: &Report, full: bool) -> String {
    let mut lines = vec![format!(
        "# clarify auto --dry-run{}",
        if full { " --full" } else { "" }
    )];
    lines.push(format!(
        "counts evaluated={} candidates={} applied={} flagged={} held={} reevaluated={} skipped={}",
        rep.evaluated.len(),
        rep.candidates.len(),
        rep.applied.len(),
        rep.flagged.len(),
        rep.held.len(),
        rep.reevaluated.len(),
        rep.skipped.len()
    ));
    for (i, s) in rep.evaluated.iter().enumerate() {
        lines.push(format!("evaluated {i} {}", j(s)));
    }
    for (i, c) in rep.candidates.iter().enumerate() {
        let conf = q3(c.confidence).map_or_else(|_| "None".to_string(), |v| v.to_string());
        lines.push(format!(
            "candidate {i} status={} action={} entity={} etype={} conf_q3={conf} applied={} surface={} reason={}",
            c.status,
            opt(c.action.as_deref()),
            opt(c.entity_id.as_deref()),
            opt(c.etype.as_deref()),
            if c.applied == Some(true) { "True" } else { "False" },
            j(&c.surface),
            j(&c.reason)
        ));
    }
    for (k, rows) in [("flagged", &rep.flagged), ("held", &rep.held)] {
        for (i, c) in rows.iter().enumerate() {
            lines.push(format!(
                "{k} {i} surface={} reason={}",
                j(&c.surface),
                j(&c.reason)
            ));
        }
    }
    for (i, (s, why)) in rep.reevaluated.iter().enumerate() {
        lines.push(format!("reevaluated {i} surface={} reason={}", j(s), j(why)));
    }
    for (i, (s, why)) in rep.skipped.iter().enumerate() {
        lines.push(format!("skipped {i} surface={} reason={}", j(s), j(why)));
    }
    lines.join("\n") + "\n"
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(db), Some(corpus)) = (args.first(), args.get(1)) else {
        eprintln!("usage: auto_capture DB CORPUS_DIR [--full]");
        std::process::exit(2);
    };
    let full = args.iter().any(|a| a == "--full");
    let show_log = args.iter().any(|a| a == "--log");
    let apply: Option<PathBuf> = args
        .iter()
        .position(|a| a == "--apply")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    let db = PathBuf::from(db);
    let ws = Workspace::at(&db, PathBuf::from(corpus), None, Some("capture"));
    let store = match SqliteStore::open(&db, OpenMode::ReadWrite, "1970-01-01T00:00:00Z") {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{}: {}", e.code, e.message);
            std::process::exit(1);
        }
    };
    if show_log {
        let mut out = std::io::stdout();
        if let Err(e) = tks_autopromote::review::auto_log(&store, &mut out, 100) {
            eprintln!("{}: {}", e.code, e.message);
            std::process::exit(1);
        }
        match tks_autopromote::review::provenance_maps(&store) {
            Ok(p) => println!(
                "provenance {}",
                json!({"facts": p.facts, "records": p.records, "entities": p.entities})
            ),
            Err(e) => eprintln!("{}: {}", e.code, e.message),
        }
        return;
    }
    let opts = RunOpts {
        docs: docs_from_manifest(&ws, None),
        dry_run: apply.is_none(),
        log_dir: apply.as_deref(),
        full,
        quiet: true,
        ..RunOpts::default()
    };
    match run(&store, &ws, &opts, &mut std::io::sink()) {
        Ok(rep) => print!("{}", capture_text(&rep, full)),
        Err(e) => {
            eprintln!("{}: {}", e.code, e.message);
            std::process::exit(1);
        }
    }
}
