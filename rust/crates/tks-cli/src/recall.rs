//! `tks --workspace DIR recall "<question>" [--as-of YYYY-MM-DD] [--limit N] [--json]`: the MCP tool `tks_recall` on the command line
//! (DECISIONS RC-3). Opens the workspace read-only.

use crate::flags::Flags;
use crate::serve::open_workspace;
use serde_json::{Map, Value, json};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: tks --workspace DIR recall \"QUESTION\" [--as-of YYYY-MM-DD] [--limit N] [--cursor C] [--json] [--debug]";

pub fn run(root: &Path, args: &[String]) -> ExitCode {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!(
            "{USAGE}\n\nCited evidence for a question in words: the searches, entity histories and asks an answer needs, merged."
        );
        return ExitCode::SUCCESS;
    }
    let mut question: Vec<&str> = Vec::new();
    let mut rest: Vec<String> = vec![
        "--workspace".into(),
        root.display().to_string(),
        "--read-only".into(),
    ];
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--as-of" || a == "--limit" || a == "--cursor" {
            rest.push(a.clone());
            if let Some(v) = args.get(i + 1) {
                rest.push(v.clone());
            }
            i += 2;
            continue;
        }
        if a.starts_with("--") {
            rest.push(a.clone());
        } else {
            question.push(a);
        }
        i += 1;
    }
    let f = match Flags::parse(
        &rest,
        &["workspace", "as-of", "limit", "cursor"],
        &["read-only", "json", "debug"],
    ) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let q = question.join(" ");
    if q.trim().is_empty() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let mut req = Map::new();
    req.insert("question".into(), json!(q));
    if let Some(d) = f.value("as-of") {
        req.insert("as_of".into(), json!(d));
    }
    if let Some(n) = f.value("limit") {
        let Ok(n) = n.parse::<u64>() else {
            eprintln!("--limit must be an integer\n{USAGE}");
            return ExitCode::from(2);
        };
        req.insert("limit".into(), json!(n));
    }
    if let Some(c) = f.value("cursor") {
        req.insert("cursor".into(), json!(c));
    }
    if f.switch("debug") {
        req.insert("debug".into(), Value::Bool(true));
    }
    let tks = match open_workspace(&f, false) {
        Ok(t) => t,
        Err(m) => {
            eprintln!("{m}");
            return ExitCode::from(1);
        }
    };
    match tks_recall::recall(&tks_recall::Backed(&tks), &req) {
        Ok(r) => {
            if f.switch("json") {
                println!("{}", tks_core::pyjson::dumps_indent(&r, 1));
            } else {
                println!("{}", tks_recall::render(&r));
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{}: {}", e.code, e.message);
            ExitCode::from(2)
        }
    }
}
