//! `tks pull TOOL ...`: the pull tools (making a document from metadata, the pull marks, known ids, HTML to text, one read-only MCP
//! call under a policy).
//!
//! ```text
//! tks pull make-doc --meta M [--body-text F | --body-html F] --out-dir D [--config-dir C] [--known K] [--log L] [--ingest CONFIG]
//! tks pull state --file F get SOURCE | set SOURCE WHEN [--seen KEY ...] [--force] | show
//! tks pull known-ids --workspace W
//! tks pull html-to-text [FILE | -]
//! tks pull mcp-read --server S [--policy F] [--list] [--out F] [--keep-wrapper] [TOOL] [ARGS_JSON]
//! ```

use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Read as _;
use tks_pull::make_doc::{self, PullError};
use tks_pull::{html_to_text, mcp, state};

use crate::config::expand_user;

struct Flags {
    kv: HashMap<String, String>,
    multi: HashMap<String, Vec<String>>,
    bools: Vec<String>,
    pos: Vec<String>,
}

/// Parses `--name value` / boolean / multi-value flags; any `--name` outside `vals`, `bools` and `multi` is refused (UF-1).
fn parse(argv: &[String], vals: &[&str], bools: &[&str], multi: &[&str]) -> Result<Flags, String> {
    let mut f = Flags {
        kv: HashMap::new(),
        multi: HashMap::new(),
        bools: Vec::new(),
        pos: Vec::new(),
    };
    let mut i = 0;
    while i < argv.len() {
        let x = &argv[i];
        if let Some(n) = x.strip_prefix("--").filter(|n| !n.is_empty()) {
            if bools.contains(&n) {
                f.bools.push(n.to_string());
            } else if multi.contains(&n) {
                let v = f.multi.entry(n.to_string()).or_default();
                while i + 1 < argv.len() && !argv[i + 1].starts_with("--") {
                    i += 1;
                    v.push(argv[i].clone());
                }
            } else if vals.contains(&n) {
                i += 1;
                let v = argv
                    .get(i)
                    .ok_or_else(|| format!("argument {x}: expected one argument"))?;
                f.kv.insert(n.to_string(), v.clone());
            } else {
                let mut all: Vec<&str> = vals.iter().chain(bools).chain(multi).copied().collect();
                all.sort_unstable();
                return Err(format!(
                    "unrecognized arguments: {x} (allowed: {})",
                    all.iter().map(|n| format!("--{n}")).collect::<Vec<_>>().join(" ")
                ));
            }
        } else {
            f.pos.push(x.clone());
        }
        i += 1;
    }
    Ok(f)
}

/// The value flags of `make-doc` (`tools/pull/make_doc.py`).
const MAKE_DOC_FLAGS: &[&str] = &[
    "meta",
    "body-text",
    "body-html",
    "out-dir",
    "config-dir",
    "known",
    "log",
    "ingest",
];

fn read_text(p: &str) -> Result<String, String> {
    if p == "-" {
        let mut s = String::new();
        std::io::stdin()
            .read_to_string(&mut s)
            .map_err(|e| e.to_string())?;
        return Ok(s);
    }
    std::fs::read_to_string(expand_user(p)).map_err(|e| format!("{p}: {e}"))
}

fn make_doc_main(argv: &[String]) -> u8 {
    let run = || -> Result<(Value, Option<String>), String> {
        let f = parse(argv, MAKE_DOC_FLAGS, &[], &[])?;
        let cfg =
            f.kv.get("config-dir")
                .cloned()
                .or_else(|| std::env::var("TKS_PULL_CONFIG").ok().filter(|v| !v.is_empty()))
                .ok_or("--config-dir (or $TKS_PULL_CONFIG) is required")?;
        let mut meta: Value = tks_core::json::parse_str(&read_text(
            f.kv.get("meta")
                .ok_or("the following arguments are required: --meta")?,
        )?)
        .map_err(|e| e.to_string())?;
        if !meta.is_object() {
            return Err("the metadata file must hold one JSON object".into());
        }
        if let Some(t) = f.kv.get("body-text") {
            meta["body_text"] = json!(read_text(t)?);
        }
        if let Some(h) = f.kv.get("body-html") {
            meta["body_html"] = json!(read_text(h)?);
        }
        let known = match f.kv.get("known") {
            Some(k) => Some(tks_core::json::parse_str(&read_text(k)?).map_err(|e| e.to_string())?),
            None => None,
        };
        let out =
            f.kv.get("out-dir")
                .ok_or("the following arguments are required: --out-dir")?;
        let log = f.kv.get("log").map(|l| expand_user(l));
        let res = make_doc::make(
            &meta,
            &expand_user(out),
            &expand_user(&cfg),
            log.as_deref(),
            None,
            known.as_ref(),
        )
        .map_err(|e| e.to_string())?;
        Ok((res, f.kv.get("ingest").cloned()))
    };
    match run() {
        Err(e) => {
            eprintln!("error: {e}");
            make_doc::EXIT_REFUSED
        }
        Ok((res, ingest)) => {
            println!("{}", tks_core::pyjson::Dumps::default().sorted(true).dumps(&res));
            match res["status"].as_str() {
                Some("excluded") => make_doc::EXIT_EXCLUDED,
                Some("skipped") => make_doc::EXIT_KNOWN,
                _ => match ingest {
                    Some(cfg) => crate::cli::main(&[
                        "--config".into(),
                        expand_user(&cfg).to_string_lossy().to_string(),
                        "ingest".into(),
                        tks_pull::pyjson::py_str(&res["path"]),
                    ]),
                    None => make_doc::EXIT_OK,
                },
            }
        }
    }
}

fn state_main(argv: &[String]) -> u8 {
    let run = || -> Result<(), PullError> {
        let f = parse(argv, &["file"], &["force"], &["seen"]).map_err(PullError::Refused)?;
        let path = expand_user(
            f.kv.get("file")
                .ok_or_else(|| PullError::Refused("the following arguments are required: --file".into()))?,
        );
        match f.pos.first().map(String::as_str) {
            Some("get") => {
                let src = f.pos.get(1).cloned().unwrap_or_default();
                if !tks_pull::sources::valid_name(&src) {
                    return Err(PullError::Refused(format!(
                        "bad source name {src:?} ([a-z][a-z0-9_-]{{0,31}})"
                    )));
                }
                let st = state::load(&path)?;
                println!(
                    "{}",
                    st["sources"]
                        .get(&src)
                        .and_then(|x| x.get("last_pull"))
                        .filter(|v| tks_pull::pyjson::truthy(v))
                        .map_or_else(|| "none".into(), tks_pull::pyjson::py_str)
                );
            }
            Some("set") => {
                let (src, when) = (
                    f.pos.get(1).cloned().unwrap_or_default(),
                    f.pos.get(2).cloned().unwrap_or_default(),
                );
                let seen: Vec<Value> = f
                    .multi
                    .get("seen")
                    .map(|v| v.iter().map(|x| json!(x)).collect())
                    .unwrap_or_default();
                let st = state::update(&path, &src, &when, &seen, f.bools.iter().any(|b| b == "force"))?;
                println!(
                    "{}",
                    tks_core::pyjson::dumps(
                        &json!({"source": src, "last_pull": st["sources"][&src]["last_pull"], "seen": st["sources"][&src]["seen"].as_array().map_or(0, Vec::len)})
                    )
                );
            }
            Some("show") => println!(
                "{}",
                tks_core::pyjson::Dumps::default()
                    .indent(1)
                    .sorted(true)
                    .dumps(&state::load(&path)?)
            ),
            _ => {
                return Err(PullError::Refused(
                    "the following arguments are required: cmd".into(),
                ));
            }
        }
        Ok(())
    };
    match run() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e}");
            2
        }
    }
}

fn known_main(argv: &[String]) -> u8 {
    let f = match parse(argv, &["workspace"], &[], &[]) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("error: {e}");
            return 2;
        }
    };
    let Some(ws) = f.kv.get("workspace") else {
        eprintln!("error: the following arguments are required: --workspace");
        return 2;
    };
    match state::known_scan(&expand_user(ws)) {
        Ok((m, dups)) => {
            if !dups.is_empty() {
                eprintln!(
                    "warning: {} source id(s) appear in more than one document",
                    dups.len()
                );
            }
            println!(
                "{}",
                tks_core::pyjson::Dumps::default()
                    .indent(1)
                    .sorted(true)
                    .dumps(&Value::Object(m))
            );
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            2
        }
    }
}

fn html_main(argv: &[String]) -> u8 {
    match read_text(argv.first().map_or("-", String::as_str)) {
        Ok(t) => {
            println!("{}", html_to_text::convert(&t));
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

fn mcp_main(argv: &[String]) -> u8 {
    let f = match parse(argv, &["server", "out", "policy"], &["list", "keep-wrapper"], &[]) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("error: {e}");
            return 2;
        }
    };
    let server = f.kv.get("server").cloned().unwrap_or_default();
    // the read-only policy (`--policy FILE`, else `$TKS_MCP_POLICY`; `mcp::Policy`); none: nothing is allowed
    let env_policy = std::env::var("TKS_MCP_POLICY").ok().filter(|p| !p.is_empty());
    let policy = match f.kv.get("policy").or(env_policy.as_ref()) {
        None => mcp::Policy::default(),
        Some(p) => match read_text(p)
            .and_then(|t| tks_core::json::parse_str(&t).map_err(|e| e.to_string()))
            .and_then(|v| mcp::Policy::from_json(&v).map_err(|e| e.to_string()))
        {
            Ok(p) => p,
            Err(e) => {
                eprintln!("refused: {e}");
                return 2;
            }
        },
    };
    if f.bools.iter().any(|b| b == "list") {
        let mut t: Vec<&str> = policy
            .tools(&server)
            .map(|t| t.iter().map(String::as_str).collect())
            .unwrap_or_default();
        t.sort_unstable();
        println!("{}", t.join(" "));
        return 0;
    }
    let Some(tool) = f.pos.first() else {
        eprintln!("error: tool is required");
        return 2;
    };
    let args: Value = if let Ok(v @ Value::Object(_)) =
        tks_core::json::parse_str(f.pos.get(1).map_or("{}", String::as_str))
    {
        v
    } else {
        eprintln!("refused: arguments must be a JSON object");
        return 2;
    };
    let res = match mcp::call(&policy, &server, tool, &args) {
        Ok(r) => r,
        Err(mcp::McpError::Refused(e)) => {
            eprintln!("refused: {e}");
            return 2;
        }
        Err(mcp::McpError::Failed(e)) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let mut text = mcp::text_of(&res);
    if !f.bools.iter().any(|b| b == "keep-wrapper") {
        text = mcp::unwrap(&text);
    }
    if let Some(out) = f.kv.get("out") {
        if make_doc::write_private(&expand_user(out), &text).is_err() {
            return 1;
        }
    } else {
        print!("{text}{}", if text.ends_with('\n') { "" } else { "\n" });
    }
    u8::from(res.get("isError").is_some_and(tks_pull::pyjson::truthy))
}

/// `tks pull TOOL ...`.
pub fn main(argv: &[String]) -> u8 {
    let rest = argv.get(1..).unwrap_or_default();
    match argv.first().map(String::as_str) {
        Some("make-doc") => make_doc_main(rest),
        Some("state") => state_main(rest),
        Some("known-ids") => known_main(rest),
        Some("html-to-text") => html_main(rest),
        Some("mcp-read") => mcp_main(rest),
        _ => {
            eprintln!("usage: tks pull make-doc|state|known-ids|html-to-text|mcp-read ...");
            2
        }
    }
}

#[cfg(test)]
mod class_tests {
    use super::*;

    /// value flags, boolean flags, repeated flags, an accepted command line
    type Tool<'a> = (&'a [&'a str], &'a [&'a str], &'a [&'a str], &'a [&'a str]);

    /// UF-1, class `class_an_unknown_pull_flag_is_refused_not_ignored`: each `tks pull` tool refuses a flag it does not take and
    /// accepts every flag it does (value, boolean and repeated forms), as the reference's argparse does.
    #[test]
    fn class_an_unknown_pull_flag_is_refused_not_ignored() {
        let a = |v: &[&str]| v.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        let tools: [Tool; 4] = [
            (
                MAKE_DOC_FLAGS,
                &[],
                &[],
                &[
                    "--meta",
                    "m.json",
                    "--out-dir",
                    "/tmp/o",
                    "--config-dir",
                    "/tmp/c",
                    "--body-html",
                    "b",
                ],
            ),
            (
                &["file"],
                &["force"],
                &["seen"],
                &[
                    "--file",
                    "s.json",
                    "set",
                    "email",
                    "2030-05-01",
                    "--seen",
                    "a",
                    "b",
                    "--force",
                ],
            ),
            (&["workspace"], &[], &[], &["--workspace", "/tmp/ws"]),
            (
                &["server", "out", "policy"],
                &["list", "keep-wrapper"],
                &[],
                &[
                    "--server",
                    "notes-mcp",
                    "--policy",
                    "p.json",
                    "--list",
                    "--keep-wrapper",
                ],
            ),
        ];
        for (vals, bools, multi, ok) in tools {
            let f = parse(&a(ok), vals, bools, multi).unwrap_or_else(|e| panic!("{ok:?}: {e}"));
            assert!(!f.kv.is_empty() || !f.bools.is_empty(), "{ok:?}");
            for bad in ["--bogus", "--out_dir", "--max-items", "--metas", "--seenx"] {
                let mut argv = a(ok);
                argv.extend(a(&[bad, "1"]));
                let err = parse(&argv, vals, bools, multi)
                    .err()
                    .unwrap_or_else(|| panic!("{argv:?} accepted"));
                assert!(err.contains(bad) && err.starts_with("unrecognized"), "{err}");
            }
        }
        // a flag of one tool is refused by another
        assert!(
            parse(
                &a(&["--workspace", "/tmp/ws", "--force"]),
                &["workspace"],
                &[],
                &[]
            )
            .is_err()
        );
        assert!(
            parse(
                &a(&["--server", "s", "--seen", "k"]),
                &["server", "out"],
                &["list"],
                &[]
            )
            .is_err()
        );
    }
}
