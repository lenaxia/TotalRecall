//! CA-1 class test: every way of naming a workspace writes its caches under the workspace's own cache directories, never under
//! `<ws>/out/cache`. Before CA-1 a relative invocation (`cd <ws> && tks --workspace . ...`, `cd <ws> && tks agent --config
//! tks-agent.toml ...`) left an EMPTY corpus directory once its `.` was dropped, so `corpus_out` was `out/` itself and the read caches,
//! `docstate-rs.sqlite` and `pair_scores.rs.bin` went to `out/cache` (vr-data D6: a stray 144.7 MB copy in every backup; the writer is
//! `critic/cmd/data/65_outcache_writer.sh`, whose four forms are (a)-(d) below). The forms are run on fresh copies of one live-layout
//! workspace (`poc.corpus_dir = "."`, as live) and must write exactly the cache paths the absolute form writes, with the same output.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // class tests: a test fails by panicking

use serde_json::json;
use std::collections::BTreeSet;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "tks-class-ca1-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Run `tks` in `cwd` with `home` as HOME; returns (exit code, stdout).
fn tks(cwd: &Path, home: &Path, args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_tks"))
        .current_dir(cwd)
        .env("HOME", home)
        .env_remove("TKS_WORKSPACE")
        .env_remove("TKS_HTTP_TOKEN")
        .env_remove("TKS_CORPUS")
        .env_remove("TKS_DB")
        .env_remove("TKS_INDEX_CACHE")
        .env("TKS_FIXED_NOW", "2030-06-03T09:00:00Z")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let code = out.status.code().unwrap_or(-1);
    if code != 0 {
        eprintln!(
            "tks {args:?} in {}: exit {code}: {}",
            cwd.display(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    (code, String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A workspace laid out as live at `parent/dir` (`workspace.json` name `name`, the corpus directory is the root, `out/`, a mode-600
/// `tks-agent.toml` with `workspace = "."`), with two documents written through `tks mcp`, and every cache it made removed.
fn live_layout(parent: &Path, dir: &str, name: &str, docs: &[(&str, &str)]) -> PathBuf {
    let root = parent.join(dir);
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::create_dir_all(root.join("out")).unwrap();
    std::fs::write(
        root.join("seed.json"),
        json!({"persons": {"ybrannoc": {"type": "Person", "name": "Ysolde Brannoc", "aliases": ["Ysolde Brannoc", "Ysolde", "ybrannoc"]}}})
            .to_string(),
    )
    .unwrap();
    std::fs::write(root.join("manifest.json"), "{}").unwrap();
    let wj = json!({"created_at": "2030-01-01T00:00:00Z", "location": {"backend": "sqlite", "path": "tks.db"}, "name": name,
                    "ontology_version": 5, "poc": {"corpus_dir": ".", "out_dir": "out"}, "policies": {"poc": {"owner": "ybrannoc"}}});
    std::fs::write(root.join("workspace.json"), wj.to_string()).unwrap();
    let cfg = root.join("tks-agent.toml");
    std::fs::write(&cfg, "workspace = \".\"\n\n[passes]\nrelations = 0\nreview = 0\n").unwrap();
    std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_tks"))
        .args(["mcp", "--workspace", root.to_str().unwrap(), "--tools", "owner"]) // SB-1: tks_add_document is an owner tool
        .env("TKS_FIXED_NOW", "2030-06-03T09:00:00Z")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        let mut msgs = vec![json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
            "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}})];
        for (i, (key, text)) in docs.iter().enumerate() {
            msgs.push(json!({"jsonrpc": "2.0", "id": i + 1, "method": "tools/call", "params": {"name": "tks_add_document",
                "arguments": {"external_key": key, "text": text, "date": "2030-05-14", "fidelity": "STT_SUMMARY",
                              "idempotency_key": format!("class-ca1-{key}")}}}));
        }
        for m in msgs {
            writeln!(stdin, "{m}").unwrap();
        }
    }
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
    clear_caches(&root);
    root
}

/// Every derived cache of a workspace: `out/cache`, `out/<x>/cache`, `cache/`.
fn clear_caches(root: &Path) {
    let _ = std::fs::remove_dir_all(root.join("out").join("cache"));
    let _ = std::fs::remove_dir_all(root.join("cache"));
    for e in std::fs::read_dir(root.join("out")).unwrap().flatten() {
        let _ = std::fs::remove_dir_all(e.path().join("cache"));
    }
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if e.file_type().unwrap().is_dir() {
            copy_tree(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).unwrap();
        }
    }
}

/// The relative paths of every file under `root`.
fn files(root: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            if e.file_type().unwrap().is_dir() {
                stack.push(e.path());
            } else {
                out.insert(e.path().strip_prefix(root).unwrap().display().to_string());
            }
        }
    }
    out
}

/// The cache directories a run created: the parent directory of every new file whose path holds a `cache` component, with a
/// per-key `rs-<hash>` directory reduced to `rs-*` (the hash is the binary's code key).
fn cache_dirs(before: &BTreeSet<String>, after: &BTreeSet<String>) -> BTreeSet<String> {
    after
        .difference(before)
        .filter(|p| p.split('/').any(|c| c == "cache"))
        .map(|p| {
            let parts: Vec<&str> = p.split('/').collect();
            let k = parts.iter().position(|c| *c == "cache").unwrap();
            let mut d: Vec<String> = parts[..=k].iter().map(|s| (*s).to_string()).collect();
            if parts.get(k + 1).is_some_and(|n| n.starts_with("rs-")) && k + 2 < parts.len() {
                d.push("rs-*".into());
            }
            d.join("/")
        })
        .collect()
}

/// One invocation form: where it runs (relative to the workspace's parent) and its arguments; `{ws}` is the workspace directory
/// name, `{abs}` its absolute path.
struct Form {
    label: &'static str,
    cwd: &'static str,
    args: &'static [&'static str],
}

const ASKS_FORMS: &[Form] = &[
    // the 65_outcache_writer forms that read (c), (d), and their relatives
    Form {
        label: "abs --workspace (reference)",
        cwd: "/tmp",
        args: &["--workspace", "{abs}", "asks"],
    },
    Form {
        label: "(c) cd ws && tks --workspace . asks",
        cwd: "{ws}",
        args: &["--workspace", ".", "asks"],
    },
    Form {
        label: "cd ws && tks --workspace ./ asks",
        cwd: "{ws}",
        args: &["--workspace", "./", "asks"],
    },
    Form {
        label: "cd ws/docs && tks --workspace .. asks",
        cwd: "{ws}/docs",
        args: &["--workspace", "..", "asks"],
    },
    Form {
        label: "cd ws/docs && tks --workspace ../. asks",
        cwd: "{ws}/docs",
        args: &["--workspace", "../.", "asks"],
    },
    Form {
        label: "cd parent && tks --workspace <dir> asks",
        cwd: "",
        args: &["--workspace", "{ws}", "asks"],
    },
    Form {
        label: "cd parent && tks --workspace ./<dir>/ asks",
        cwd: "",
        args: &["--workspace", "./{ws}/", "asks"],
    },
];

const AGENT_FORMS: &[Form] = &[
    // the 65_outcache_writer forms that run the agent (a), (b), and their relatives
    Form {
        label: "(a) tks agent --config <abs>/tks-agent.toml status",
        cwd: "/tmp",
        args: &["agent", "--config", "{abs}/tks-agent.toml", "status"],
    },
    Form {
        label: "(b) cd ws && tks agent --config tks-agent.toml status",
        cwd: "{ws}",
        args: &["agent", "--config", "tks-agent.toml", "status"],
    },
    Form {
        label: "cd ws && tks agent --config ./tks-agent.toml status",
        cwd: "{ws}",
        args: &["agent", "--config", "./tks-agent.toml", "status"],
    },
    Form {
        label: "cd ws/docs && tks agent --config ../tks-agent.toml status",
        cwd: "{ws}/docs",
        args: &["agent", "--config", "../tks-agent.toml", "status"],
    },
    Form {
        label: "cd parent && tks agent --config <dir>/tks-agent.toml status",
        cwd: "",
        args: &["agent", "--config", "{ws}/tks-agent.toml", "status"],
    },
];

/// Run every form of `forms` on a fresh copy of `fixture` (placed at `parent/<dir>`), and check each writes the same cache
/// directories as the first form, none of them `out/cache`, with the same exit code and output.
fn check_forms(
    case: &str,
    fixture: &Path,
    parent: &Path,
    dir: &str,
    home: &Path,
    forms: &[Form],
) -> BTreeSet<String> {
    let mut want: Option<(BTreeSet<String>, i32, String)> = None;
    for f in forms {
        let ws = parent.join(dir);
        let _ = std::fs::remove_dir_all(&ws);
        copy_tree(fixture, &ws);
        let before = files(&ws);
        let sub = |s: &str| s.replace("{abs}", ws.to_str().unwrap()).replace("{ws}", dir);
        let cwd = match f.cwd {
            "/tmp" => std::env::temp_dir(),
            c => parent.join(sub(c)),
        };
        let words: Vec<String> = f.args.iter().map(|a| sub(a)).collect();
        let argv: Vec<&str> = words.iter().map(String::as_str).collect();
        let (code, out) = tks(&cwd, home, &argv);
        let got = cache_dirs(&before, &files(&ws));
        assert!(
            !ws.join("out").join("cache").exists(),
            "{case} / {}: wrote {}/out/cache ({got:?})",
            f.label,
            ws.display()
        );
        let out = out.replace(ws.to_str().unwrap(), "<ws>");
        match &want {
            None => {
                assert_eq!(code, 0, "{case} / {}: exit {code}", f.label);
                assert!(
                    !got.is_empty(),
                    "{case} / {}: the reference form wrote no cache (vacuous)",
                    f.label
                );
                want = Some((got, code, out));
            }
            Some((w, wc, wo)) => {
                assert_eq!(
                    &got, w,
                    "{case} / {}: other cache directories than the absolute form",
                    f.label
                );
                assert_eq!(code, *wc, "{case} / {}: exit code", f.label);
                if f.args.contains(&"asks") {
                    assert_eq!(
                        &out, wo,
                        "{case} / {}: output differs from the absolute form",
                        f.label
                    );
                }
            }
        }
    }
    want.unwrap().0
}

const DOCS: [(&[(&str, &str)], &str); 3] = [
    (
        &[
            (
                "mail-2030-05-14-quill",
                "From: Ysolde Brannoc\nTo: Orrin Vale\n\nOrrin, can you send me the Quillmere cutover plan by Friday 2030-05-17?\n",
            ),
            (
                "meeting-2030-05-14-sync",
                "Weekly sync\n\nAction: Ysolde Brannoc to book the Halden review room for 2030-05-20.\n",
            ),
        ],
        "mail + meeting",
    ),
    (
        &[(
            "ticket-2031-02-03-77",
            "Ticket 77: the Tarrow export fails on 2031-02-03.\nAssigned to Ysolde Brannoc; due 2031-02-10.\n",
        )],
        "ticket",
    ),
    (
        &[
            (
                "design-2029-11-02-ledger",
                "| item | owner | due |\n|---|---|---|\n| ledger shard split | Ysolde Brannoc | 2029-11-30 |\n",
            ),
            (
                "chat-2029-11-03-ledger",
                "Orrin Vale: Ysolde, the ledger shard split slips to 2029-12-07.\n",
            ),
        ],
        "table + chat",
    ),
];

#[test]
fn class_cache_dir_every_invocation_form_writes_the_workspace_cache() {
    // (dir, workspace.json name, documents): a workspace named as its directory (live), a copy under another name whose own
    // `out/<name>/` exists (the critic's `wc` copy of `tks-live`), a third name
    let layouts: [(&str, &str, usize); 4] = [
        ("tks-live", "tks-live", 0),
        ("wc", "tks-live", 0),
        ("halden-ws", "halden-ws", 1),
        ("tks-orlo-copy", "tks-orlo", 2),
    ];
    for (dir, name, d) in layouts {
        let base = tmp(dir);
        let src = base.join("src");
        std::fs::create_dir_all(&src).unwrap();
        // build the fixture under its NAME, then move it under the directory name (a copy keeps `out/<name>/`)
        let fixture = live_layout(&src, name, name, DOCS[d].0);
        let fixture = if dir == name {
            fixture
        } else {
            let to = src.join(format!("{dir}-fixture"));
            std::fs::rename(&fixture, &to).unwrap();
            to
        };
        let parent = base.join("run");
        std::fs::create_dir_all(&parent).unwrap();
        let case = format!("{dir} (name {name}, {})", DOCS[d].1);
        let asks = check_forms(&case, &fixture, &parent, dir, &base, ASKS_FORMS);
        assert!(
            asks.iter().all(|p| !p.starts_with("out/cache")
                && (p.starts_with(&format!("out/{name}/")) || p.starts_with("cache"))),
            "{case}: asks caches outside out/{name}/cache and cache/: {asks:?}"
        );
        let agent = check_forms(&case, &fixture, &parent, dir, &base, AGENT_FORMS);
        assert!(
            agent.iter().all(|p| p.starts_with(&format!("out/{name}/cache"))),
            "{case}: agent caches outside out/{name}/cache: {agent:?}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}

#[test]
fn class_cache_dir_bare_command_in_the_default_workspace() {
    // (d) of 65_outcache_writer: `cd <ws> && tks asks` with no --workspace reads the default ~/tks-ws; here HOME is the test
    // directory, so the default IS the fixture, and the bare form must write what `--workspace <abs>` writes
    let base = tmp("bare");
    let parent = base.clone();
    let src = base.join("src");
    std::fs::create_dir_all(&src).unwrap();
    let fixture = live_layout(&src, "tks-ws", "tks-ws", DOCS[0].0);
    let forms = [
        Form {
            label: "abs --workspace (reference)",
            cwd: "/tmp",
            args: &["--workspace", "{abs}", "asks"],
        },
        Form {
            label: "(d) cd ws && tks asks",
            cwd: "{ws}",
            args: &["asks"],
        },
        Form {
            label: "cd elsewhere && tks asks",
            cwd: "/tmp",
            args: &["asks"],
        },
    ];
    check_forms("default workspace", &fixture, &parent, "tks-ws", &base, &forms);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn class_cache_dir_near_misses_keep_their_layout() {
    // negative variants: a standard layout (`corpus/` under the workspace, `tks init`) keeps `out/corpus/cache` under every form, and
    // a live layout whose name has no `out/<name>/` keeps `out/<dir>/` (FR-1 unchanged); neither ever writes `out/cache`
    let base = tmp("near");
    let src = base.join("src");
    std::fs::create_dir_all(&src).unwrap();
    let std_ws = src.join("std-ws");
    let (code, _) = tks(&src, &base, &["init", std_ws.to_str().unwrap()]);
    assert_eq!(code, 0);
    let parent = base.join("run");
    std::fs::create_dir_all(&parent).unwrap();
    let forms = [
        Form {
            label: "abs --workspace (reference)",
            cwd: "/tmp",
            args: &["--workspace", "{abs}", "asks"],
        },
        Form {
            label: "cd ws && tks --workspace . asks",
            cwd: "{ws}",
            args: &["--workspace", ".", "asks"],
        },
        Form {
            label: "cd parent && tks --workspace <dir> asks",
            cwd: "",
            args: &["--workspace", "{ws}", "asks"],
        },
    ];
    // the standard layout writes caches only once it holds a document; with none, every form writes the same (possibly nothing)
    let mut want = None;
    for f in &forms {
        let ws = parent.join("std-ws");
        let _ = std::fs::remove_dir_all(&ws);
        copy_tree(&std_ws, &ws);
        let before = files(&ws);
        let sub = |s: &str| s.replace("{abs}", ws.to_str().unwrap()).replace("{ws}", "std-ws");
        let cwd = if f.cwd == "/tmp" {
            std::env::temp_dir()
        } else {
            parent.join(sub(f.cwd))
        };
        let words: Vec<String> = f.args.iter().map(|a| sub(a)).collect();
        let argv: Vec<&str> = words.iter().map(String::as_str).collect();
        let (code, _) = tks(&cwd, &base, &argv);
        let got = cache_dirs(&before, &files(&ws));
        assert!(
            !ws.join("out").join("cache").exists(),
            "std layout / {}: out/cache",
            f.label
        );
        assert!(
            got.iter().all(|p| !p.starts_with("out/cache")),
            "std layout / {}: {got:?}",
            f.label
        );
        match &want {
            None => want = Some((got, code)),
            Some((w, c)) => assert_eq!((&got, &code), (w, c), "std layout / {}", f.label),
        }
    }
    // a live layout named `vessel` in a directory `quarry-copy` without `out/vessel/`: the corpus output stays `out/quarry-copy`
    let fixture = live_layout(&src, "quarry-copy", "vessel", DOCS[1].0);
    let _ = std::fs::remove_dir_all(fixture.join("out").join("vessel"));
    let got = check_forms(
        "no out/<name>",
        &fixture,
        &parent,
        "quarry-copy",
        &base,
        ASKS_FORMS,
    );
    assert!(
        got.iter()
            .all(|p| p.starts_with("out/quarry-copy/") || p.starts_with("cache")),
        "no out/<name>: {got:?}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn class_restore_rebuilds_the_caches_a_backup_leaves_out() {
    // CA-2: `tks backup` leaves every derived cache out (out/cache, out/<name>/cache, cache/rs-*); `tks restore` rebuilds the read
    // caches into the restored workspace's own cache directory, and the restored workspace answers byte for byte as the original
    for (dir, name, d) in [
        ("tks-live", "tks-live", 0),
        ("halden-ws", "halden-ws", 1),
        ("tks-orlo", "tks-orlo", 2),
    ] {
        let base = tmp(&format!("restore-{dir}"));
        let fixture = live_layout(&base.join("src"), dir, name, DOCS[d].0);
        // the stray caches a relative invocation of an older binary left, and a read of the original
        std::fs::create_dir_all(fixture.join("out").join("cache")).unwrap();
        std::fs::write(
            fixture.join("out").join("cache").join("pair_scores.rs.bin"),
            "stale",
        )
        .unwrap();
        let (code, want) = tks(&base, &base, &["--workspace", fixture.to_str().unwrap(), "asks"]);
        assert_eq!(code, 0, "{dir}");
        let (code, _) = tks(
            &base,
            &base,
            &[
                "backup",
                "--workspace",
                fixture.to_str().unwrap(),
                "--dest",
                base.join("bk").to_str().unwrap(),
                "--verify",
            ],
        );
        assert_eq!(code, 0, "{dir}: backup");
        let b = std::fs::read_dir(base.join("bk"))
            .unwrap()
            .flatten()
            .next()
            .unwrap()
            .path();
        let meta: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(b.join("backup.json")).unwrap()).unwrap();
        let backed: Vec<&String> = meta["files"].as_object().unwrap().keys().collect();
        assert!(
            backed.iter().all(|k| !k.starts_with("out/cache")
                && !k.contains("/cache/")
                && !k.starts_with("cache/rs-")),
            "{dir}: a derived cache is in the backup: {backed:?}"
        );
        let target = base.join("restored").join(dir);
        let (code, _) = tks(
            &base,
            &base,
            &[
                "restore",
                b.to_str().unwrap(),
                "--target",
                target.to_str().unwrap(),
            ],
        );
        assert_eq!(code, 0, "{dir}: restore");
        let rebuilt = files(&target);
        assert!(
            rebuilt.iter().any(
                |p| p.starts_with(&format!("out/{name}/cache/rs-")) && p.ends_with("search_index.rs.bin")
            ),
            "{dir}: restore did not rebuild the search index: {rebuilt:?}"
        );
        assert!(
            !target.join("out").join("cache").exists(),
            "{dir}: restore wrote out/cache"
        );
        let (code, got) = tks(&base, &base, &["--workspace", target.to_str().unwrap(), "asks"]);
        assert_eq!(code, 0, "{dir}");
        assert_eq!(got, want, "{dir}: the restored workspace answers otherwise");
        let _ = std::fs::remove_dir_all(&base);
    }
}
