//! CH-1 (tokfold2) class test: every subcommand of `tks` reads `-h` / `--help` as help and does nothing else, wherever it stands
//! among real arguments, and a flag it does not take is refused without doing anything. Found on live: `tks backup --workspace X
//! --dest Y -h` made a real backup. Driven by the guard's own table, which a second test checks against `main`'s dispatch.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    dead_code
)] // class tests

#[path = "../src/guard.rs"]
mod guard;
// the usage texts guard.rs borrows from the binary's modules
mod mcp {
    pub(crate) const USAGE: &str = "usage: tks mcp";
}
mod sections {
    pub(crate) const USAGE: &str = "usage: tks sections";
}

use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Stdio};

fn snap(d: &Path, out: &mut BTreeMap<String, (u64, std::time::SystemTime)>) {
    for e in std::fs::read_dir(d).unwrap().flatten() {
        let p = e.path();
        let m = std::fs::symlink_metadata(&p).unwrap();
        out.insert(p.display().to_string(), (m.len(), m.modified().unwrap()));
        if m.is_dir() {
            snap(&p, out);
        }
    }
}

fn state(d: &Path) -> BTreeMap<String, (u64, std::time::SystemTime)> {
    let mut m = BTreeMap::new();
    snap(d, &mut m);
    m
}

struct Box_ {
    _tmp: tempfile::TempDir,
    root: std::path::PathBuf,
    ws: std::path::PathBuf,
}

fn sandbox() -> Box_ {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    std::fs::create_dir_all(root.join("home")).unwrap();
    let ws = root.join("ws2030");
    let out = tks(&root).args(["init", ws.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    Box_ { _tmp: tmp, root, ws }
}

fn tks(root: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_tks"));
    c.env_remove("TKS_HTTP_TOKEN")
        .env_remove("TKS_CORPUS")
        .env_remove("TKS_DB")
        .env("HOME", root.join("home"))
        .env("TKS_WORKSPACE", root.join("ws2030"))
        .current_dir(root)
        .stdin(Stdio::null());
    c
}

fn argv(sub: &guard::Sub, b: &Box_, tail: &[String]) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    if sub.ws {
        a.extend(["--workspace".to_string(), b.ws.display().to_string()]);
    }
    a.push(sub.name.to_string());
    a.extend(tail.iter().cloned());
    a
}

/// The real arguments a subcommand might be given, so that the help flag stands beside arguments that would make it act.
fn real(b: &Box_) -> Vec<String> {
    let ws = b.ws.display().to_string();
    let dest = b.root.join("dest-2031").display().to_string();
    vec!["--workspace".into(), ws, "--dest".into(), dest]
}

#[test]
fn class_every_subcommand_reads_help_as_help_and_does_nothing_else() {
    let b = sandbox();
    let mut failures = Vec::new();
    for sub in &guard::subcommands() {
        let r = real(&b);
        // six surfaces: -h / --help, alone, first, last, between the real arguments
        let variants: Vec<Vec<String>> = vec![
            vec!["-h".into()],
            vec!["--help".into()],
            [vec!["-h".to_string()], r.clone()].concat(),
            [r.clone(), vec!["-h".to_string()]].concat(),
            [r[..2].to_vec(), vec!["--help".to_string()], r[2..].to_vec()].concat(),
            [vec!["list".to_string()], r.clone(), vec!["--help".to_string()]].concat(),
        ];
        for v in variants {
            let a = argv(sub, &b, &v);
            let before = state(&b.root);
            let out = tks(&b.root).args(&a).output().unwrap();
            let after = state(&b.root);
            let text = String::from_utf8_lossy(&out.stdout).to_lowercase()
                + &String::from_utf8_lossy(&out.stderr).to_lowercase();
            if out.status.code() != Some(0) || before != after || !text.contains("usage") {
                failures.push(format!(
                    "{a:?}: exit {:?}, {} files changed, {:?}",
                    out.status.code(),
                    before.iter().filter(|(k, v)| after.get(*k) != Some(v)).count()
                        + after.len().saturating_sub(before.len()),
                    text.lines().next().unwrap_or("")
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn class_every_subcommand_refuses_a_flag_it_does_not_take() {
    let b = sandbox();
    let mut failures = Vec::new();
    for sub in &guard::subcommands() {
        let r = real(&b);
        for v in [
            vec!["--zz-unknown-2029".to_string()],
            vec!["--zz-unknown-2029=1".to_string()],
            [r.clone(), vec!["--zz-unknown-2030".to_string()]].concat(),
            [vec!["--keeep".to_string(), "3".to_string()], r.clone()].concat(),
        ] {
            let a = argv(sub, &b, &v);
            let before = state(&b.root);
            let out = tks(&b.root).args(&a).output().unwrap();
            let after = state(&b.root);
            // refused: a usage error, and nothing written (a refusal that names the subcommand's flags is the guard's)
            if out.status.code() == Some(0) || before != after {
                failures.push(format!(
                    "{a:?}: exit {:?}, changed {}",
                    out.status.code(),
                    before != after
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn class_known_flags_still_reach_the_subcommand() {
    // near misses: a flag the subcommand takes is not refused
    let b = sandbox();
    let ws = b.ws.display().to_string();
    let dest = b.root.join("bk-2030").display().to_string();
    for a in [
        vec!["check".to_string(), "--workspace".into(), ws.clone()],
        vec!["check".to_string(), format!("--workspace={ws}")],
        vec![
            "backups".to_string(),
            "--dest".into(),
            dest.clone(),
            "--json".into(),
        ],
        vec![
            "--workspace".to_string(),
            ws.clone(),
            "clarify".into(),
            "list".into(),
            "--all".into(),
        ],
        vec![
            "--workspace".to_string(),
            ws.clone(),
            "search".into(),
            "Halvard".into(),
        ],
        vec![
            "backup".to_string(),
            "--workspace".into(),
            ws.clone(),
            "--dest".into(),
            dest.clone(),
            "--keep".into(),
            "2".into(),
        ],
    ] {
        let out = tks(&b.root).args(&a).output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{a:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert!(Path::new(&dest).is_dir(), "the backup with known flags ran");
}

#[test]
fn class_the_guard_table_names_every_subcommand_of_the_dispatch() {
    let main = include_str!("../src/main.rs");
    let api = include_str!("../src/api.rs");
    let mut names: Vec<(bool, String)> = Vec::new();
    // `Some("name")` arms of the dispatch, and the `--workspace DIR name` forms
    for (i, _) in main.match_indices("Some(\"") {
        let rest = &main[i + 6..];
        let n = &rest[..rest.find('"').unwrap()];
        let ctx = &main[main[..i].rfind('\n').unwrap_or(0)..i];
        let ws = ctx.contains("args.get(2)") || ctx.contains("=> return");
        if n.starts_with('-') || n == "help" {
            continue;
        }
        names.push((ws, n.to_string()));
    }
    // `Some(cmd @ ("backup" | "verify" | ...))` and the launcher list of `api::run`
    for (open, close) in [
        ("Some(cmd @ (", "))"),
        ("if [\"--workspace\", \"--db\", \"--corpus\",", "]"),
    ] {
        for (i, _) in main.match_indices(open) {
            let body = &main[i + open.len()..];
            let body = &body[..body.find(close).unwrap()];
            names.extend(
                body.split(['|', ','])
                    .map(|x| x.trim().trim_matches('"').to_string())
                    .filter(|x| !x.is_empty() && !x.starts_with('-'))
                    .map(|x| (false, x)),
            );
        }
    }
    for list in [
        "pub const COMMANDS: &[&str] = &[",
        "pub const LEVEL2: &[&str] = &[",
    ] {
        let at = api.find(list).unwrap() + list.len();
        let body = &api[at..at + api[at..].find(']').unwrap()];
        names.extend(
            body.split(',')
                .map(|x| x.trim().trim_matches('"').to_string())
                .filter(|x| !x.is_empty())
                .map(|x| (false, x)),
        );
    }
    assert!(names.len() >= 55, "the dispatch scan found only {names:?}");
    let table = guard::subcommands();
    assert!(table.len() >= 55, "the table reads {} entries", table.len());
    let missing: Vec<&(bool, String)> = names
        .iter()
        .filter(|(ws, n)| !table.iter().any(|s| s.name == n && (s.ws == *ws || !*ws)))
        .collect();
    assert!(
        missing.is_empty(),
        "subcommands without a CH-1 entry: {missing:?}"
    );
}
