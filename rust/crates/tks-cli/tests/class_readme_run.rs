//! docs-cli DC-1 / DC-4: the README's `Run` section showed `tks --workspace ~/tks-ws init`, which the dispatch sent to the read
//! commands' parser (`invalid choice: 'init'`), and a bare `tks asks` right after it, which fails with "the workspace has no owner"
//! without saying how to set one. The classes:
//!
//! * `class_workspace_flag_init_is_init`: `tks --workspace DIR init [flags]` creates the same workspace as `tks init DIR [flags]`,
//!   for several directories, names and seeds (`--owner` included); near misses: a second directory, an unknown flag and an
//!   `--owner` that is no entity of the seed are usage errors that create nothing; an existing workspace is refused.
//! * `class_asks_without_an_owner_says_how_to_set_one`: whatever the workspace (no seed, a seed without the owner), `asks` without
//!   `--person` names `--person`, the `workspace.json` key and the init flag; with `--owner` at init (or the key written by hand)
//!   the same bare `asks` answers for the owner.
//! * `class_every_readme_run_line_parses`: every `tks` line of the README's `Run` block runs against a fresh workspace without a
//!   usage error (the model run is given no transport: it must fail as a configuration error, not a usage error; mcp and serve
//!   run under a deadline).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::many_single_char_names
)] // class tests

use serde_json::Value;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn tks(home: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_tks"));
    c.env_remove("TKS_HTTP_TOKEN")
        .env_remove("TKS_CORPUS")
        .env_remove("TKS_DB")
        .env_remove("TKS_WORKSPACE")
        .env_remove("TKS_OWNER")
        .env_remove("TKS_SITE")
        .env("HOME", home)
        .current_dir(home)
        .stdin(Stdio::null());
    c
}

fn run(home: &Path, args: &[&str]) -> Output {
    tks(home).args(args).output().unwrap()
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn manifest(dir: &Path) -> Value {
    let mut v: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("workspace.json")).unwrap()).unwrap();
    let o = v.as_object_mut().unwrap();
    for k in ["created_at", "workspace_id"] {
        o.remove(k);
    }
    v
}

const SEEDS: [&str; 3] = [
    r#"{"people": {"ada": {"type": "Person", "name": "Ada Brook", "aliases": ["Ada"]}}}"#,
    r#"{"persons": {"r-halloway": {"type": "Person", "name": "Riya Halloway", "aliases": []}},
        "services": {"halden": {"type": "Service", "name": "Halden Cache", "aliases": ["halden"]}}}"#,
    r#"{"team": {"pv": {"type": "Person", "name": "Pascoe Venn", "aliases": ["Pascoe", "pvenn@example.com"]}}}"#,
];
const OWNERS: [&str; 3] = ["ada", "r-halloway", "pv"];

#[test]
fn class_workspace_flag_init_is_init() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    for (n, (seed, owner)) in SEEDS.iter().zip(OWNERS).enumerate() {
        let seed_file = home.join(format!("seed{n}.json"));
        std::fs::write(&seed_file, seed).unwrap();
        let s = seed_file.display().to_string();
        let name = format!("ws-2030-{n}");
        for (v, extra) in [
            vec![],
            vec!["--name", name.as_str()],
            vec!["--seed", s.as_str()],
            vec!["--seed", s.as_str(), "--owner", owner],
            vec!["--owner", owner, "--seed", s.as_str(), "--name", name.as_str()],
        ]
        .into_iter()
        .enumerate()
        {
            let a = home.join(format!("a{n}-{v}"));
            let b = home.join(format!("b{n}-{v}"));
            let mut x = vec!["--workspace", a.to_str().unwrap(), "init"];
            x.extend(&extra);
            let o = run(home, &x);
            assert!(o.status.success(), "{x:?}: {}", text(&o));
            let mut y = vec!["init", b.to_str().unwrap()];
            y.extend(&extra);
            let o2 = run(home, &y);
            assert!(o2.status.success(), "{y:?}: {}", text(&o2));
            let (ma, mut mb) = (manifest(&a), manifest(&b));
            if !extra.contains(&"--name") {
                mb["name"] = ma["name"].clone(); // the default name is the directory name
            }
            assert_eq!(ma, mb, "{extra:?}");
            assert!(a.join("out/tks.db").is_file() && a.join("corpus/seed.json").is_file());
            let want = extra.contains(&"--owner").then_some(owner);
            assert_eq!(
                ma.pointer("/policies/poc/owner").and_then(Value::as_str),
                want,
                "{extra:?}"
            );
            // an existing workspace is refused
            let again = run(home, &x);
            assert_eq!(again.status.code(), Some(2), "{x:?}");
            assert!(text(&again).contains("WORKSPACE_EXISTS"));
        }
        // near misses: nothing is created
        let c = home.join(format!("c{n}"));
        let cs = c.to_str().unwrap();
        for bad in [
            vec!["--workspace", cs, "init", "elsewhere"],
            vec!["--workspace", cs, "init", "--bogus"],
            vec!["--workspace", cs, "init", "--owner", "nobody-2031"],
            vec![
                "--workspace",
                cs,
                "init",
                "--seed",
                s.as_str(),
                "--owner",
                "nobody-2031",
            ],
            vec!["--workspace", cs, "init", "--owner", ""],
            vec!["init", cs, "--owner", owner],
        ] {
            let o = run(home, &bad);
            assert_eq!(o.status.code(), Some(2), "{bad:?}: {}", text(&o));
            assert!(
                text(&o).contains("usage: tks --workspace DIR init") || text(&o).contains("seed.json"),
                "{bad:?}: {}",
                text(&o)
            );
            assert!(!c.join("workspace.json").exists(), "{bad:?} created a workspace");
            assert!(!home.join("elsewhere").exists());
        }
    }
    // the help of both forms is the one usage line
    for h in [vec!["--workspace", "w", "init", "-h"], vec!["init", "--help"]] {
        let o = run(home, &h);
        assert!(o.status.success(), "{h:?}");
        assert!(
            text(&o).contains("tks --workspace DIR init"),
            "{h:?}: {}",
            text(&o)
        );
    }
}

#[test]
fn class_asks_without_an_owner_says_how_to_set_one() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    for (n, (seed, owner)) in SEEDS.iter().zip(OWNERS).enumerate() {
        let seed_file = home.join(format!("seed{n}.json"));
        std::fs::write(&seed_file, seed).unwrap();
        let s = seed_file.display().to_string();
        for (k, init) in [vec![], vec!["--seed", s.as_str()]].into_iter().enumerate() {
            let w = home.join(format!("no-owner-{n}-{k}"));
            let ws = w.to_str().unwrap();
            let mut a = vec!["--workspace", ws, "init"];
            a.extend(&init);
            let o = run(home, &a);
            assert!(o.status.success(), "{}", text(&o));
            assert!(
                text(&o).contains("policies.poc.owner"),
                "init says how: {}",
                text(&o)
            );
            let o = run(home, &["--workspace", ws, "asks"]);
            assert!(!o.status.success());
            let t = text(&o);
            for must in [
                "--person",
                r#""policies": {"poc": {"owner": "ID"}}"#,
                "workspace.json",
                "--owner ID",
            ] {
                assert!(t.contains(must), "{must:?} missing: {t}");
            }
            // with --person it answers
            let o = run(home, &["--workspace", ws, "asks", "--person", owner]);
            assert!(o.status.success(), "{}", text(&o));
            if k == 1 {
                // the key written by hand, as the message says
                let mut m: Value =
                    serde_json::from_str(&std::fs::read_to_string(w.join("workspace.json")).unwrap())
                        .unwrap();
                m["policies"]["poc"]["owner"] = Value::String(owner.to_string());
                std::fs::write(
                    w.join("workspace.json"),
                    serde_json::to_string_pretty(&m).unwrap(),
                )
                .unwrap();
                let o = run(home, &["--workspace", ws, "asks"]);
                assert!(o.status.success(), "{}", text(&o));
                assert!(text(&o).contains(&format!("for {owner}")), "{}", text(&o));
            }
        }
        // --owner at init: bare asks answers for the owner
        let w = home.join(format!("owned-{n}"));
        let ws = w.to_str().unwrap();
        let o = run(home, &["--workspace", ws, "init", "--seed", &s, "--owner", owner]);
        assert!(o.status.success(), "{}", text(&o));
        let o = run(home, &["--workspace", ws, "asks"]);
        assert!(o.status.success(), "{}", text(&o));
        assert!(text(&o).contains(&format!("for {owner}")), "{}", text(&o));
    }
}

/// The lines of the README's `Run` block in order, `~` as `home`, comments dropped: `(true, tks line)` or `(false, shell line)`.
fn readme_run(home: &Path) -> Vec<(bool, String)> {
    let readme = include_str!("../../../../README.md");
    let at = readme.find("## Run").unwrap();
    let block = &readme[at..];
    let start = block.find("```bash\n").unwrap() + 8;
    let body = &block[start..start + block[start..].find("```").unwrap()];
    let mut out = Vec::new();
    let mut cont = String::new();
    for l in body.lines() {
        let l = format!("{cont}{l}");
        cont.clear();
        if l.matches('\'').count() % 2 == 1 {
            cont = l + "\n";
            continue;
        }
        let code = l
            .split("  #")
            .next()
            .unwrap()
            .trim()
            .replace('~', &home.display().to_string());
        if !code.is_empty() {
            out.push((code.starts_with("tks "), code));
        }
    }
    out
}

#[test]
fn class_every_readme_run_line_parses() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let lines = readme_run(home);
    let tks_lines: Vec<&String> = lines.iter().filter(|x| x.0).map(|x| &x.1).collect();
    assert!(tks_lines.len() >= 9, "{lines:?}");
    assert!(
        tks_lines[0].contains("--workspace") && tks_lines[0].contains(" init"),
        "{lines:?}"
    );
    assert!(
        lines.iter().any(|(t, l)| !t && l.contains("seed.json")),
        "{lines:?}"
    );
    std::fs::write(
        home.join("notes.md"),
        "Subject: Billing sync\nDate: 2030-01-10\n\nIris Moll owns the billing migration.\n",
    )
    .unwrap();
    // the README runs from the repository root: its docs/examples
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    std::fs::create_dir_all(home.join("docs")).unwrap();
    std::os::unix::fs::symlink(repo.join("docs/examples"), home.join("docs/examples")).unwrap();
    let mut ran = 0;
    for (is_tks, l) in &lines {
        if !is_tks {
            let o = Command::new("sh")
                .arg("-c")
                .arg(l)
                .current_dir(home)
                .env("HOME", home)
                .output()
                .unwrap();
            assert!(o.status.success(), "{l}: {}", text(&o));
            continue;
        }
        let words = shell_words(l);
        let deadline = matches!(words[1].as_str(), "mcp" | "serve");
        let model_run = words[1] == "agent" && words.iter().any(|w| w == "run");
        let mut args: Vec<&str> = words[1..].iter().map(String::as_str).collect();
        if model_run {
            args.extend(["--max-steps", "2"]); // the copied example's program does not exist here; its steps would be retried
        }
        if words[1] == "serve" {
            args.extend(["--bind", "127.0.0.1:0"]); // not the fixed port: tests run in parallel
        }
        let mut c = tks(home);
        c.args(&args);
        let o = if deadline {
            let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(1500));
            let alive = child.try_wait().unwrap().is_none();
            let _ = child.kill();
            let o = child.wait_with_output().unwrap();
            assert!(alive || o.status.success(), "{l}: {}", text(&o));
            o
        } else {
            c.output().unwrap()
        };
        let t = text(&o);
        assert!(
            !t.contains("invalid choice") && !t.contains("usage:") && !t.contains("unknown flag"),
            "{l}: a usage error: {t}"
        );
        // the model run: the example's program is missing, a transport failure (never a usage error, exit 2)
        if model_run {
            assert_ne!(o.status.code(), Some(2), "{l}: {t}");
        } else if !deadline {
            assert!(o.status.success(), "{l}: {t}");
        }
        ran += 1;
    }
    assert_eq!(ran, tks_lines.len());
}

/// Split a README line into words (double and single quotes).
fn shell_words(l: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut q: Option<char> = None;
    let mut any = false;
    for ch in l.chars() {
        match (q, ch) {
            (None, '"' | '\'') => {
                q = Some(ch);
                any = true;
            }
            (Some(x), c) if c == x => q = None,
            (None, ' ') => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            (_, c) => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}
