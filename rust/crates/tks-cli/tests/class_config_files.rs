//! WP17 (D32, D33). Two classes of the workspace configuration files:
//!
//! - `class_present_config_files_are_read_or_refused` (D32): a configuration file that is present but does not parse, or holds a
//!   value of the wrong type, is refused the same way by every reader (`alias_guard.json` and its word files, `entity_anchors.json`,
//!   `holidays.json`, `tks-agent.toml` sections and `[passes]` keys, `seed.json`), naming the file and the key and never the value; a
//!   reader that cannot refuse without stopping reads warns once. Near misses: valid files with unknown keys, empty lists, the
//!   smallest allowed values are read. Word files: an entry is cut at `/`, TAB or space, and a `#` line is skipped. Anchor names are
//!   trimmed once. A duplicate seed entity id is a named warning.
//! - `class_workspace_config_has_one_directory` (D33): `alias_guard.json`, `entity_anchors.json` and `holidays.json` are read from
//!   `<root>/config` first, else from `<corpus>/config`; both holding one is a warning naming the file; `corpus_dir` of `corpus`,
//!   `data/corpus` and `.` (one directory: no warning).
//!
//! Only APIs and commands that exist before WP17 are used (the binary's `alias_guard` and `passes`, `Calendar::from_json`,
//! `load_config`, `tks_anchors::policy` / `plan`, `seed`), so the tests run, and fail, on the base. Invented names only.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::many_single_char_names,
    clippy::similar_names
)] // class tests: a test fails by panicking

use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tks_sdk::{CreateOptions, OpenOptions, Tks};

/// A marker put inside every refused value: a refusal must never print it.
const MARK: &str = "Vantrelisk";

fn seed() -> Value {
    json!({"services": {"service:quillmark": {"type": "Service", "name": "Quillmark Station",
        "aliases": ["ferrisk", "quillet", "orchel", "lanternix", "marrowind"]}}})
}

/// A fresh workspace under `dir` whose corpus is `corpus_dir` (`corpus`, `data/corpus` or `.`).
fn workspace(dir: &Path, corpus_dir: &str) -> (PathBuf, PathBuf) {
    let root = dir.join("ws");
    drop(
        Tks::create(
            &root,
            &CreateOptions {
                seed: Some(seed()),
                ..CreateOptions::default()
            },
            &OpenOptions::default(),
        )
        .unwrap(),
    );
    if corpus_dir == "corpus" {
        return (root.clone(), root.join("corpus"));
    }
    let manifest = root.join("workspace.json");
    let mut m: Value = serde_json::from_str(&std::fs::read_to_string(&manifest).unwrap()).unwrap();
    m["poc"]["corpus_dir"] = json!(corpus_dir);
    std::fs::write(&manifest, serde_json::to_string(&m).unwrap()).unwrap();
    let to = root.join(corpus_dir);
    std::fs::create_dir_all(&to).unwrap();
    for e in std::fs::read_dir(root.join("corpus")).unwrap() {
        let e = e.unwrap();
        std::fs::rename(e.path(), to.join(e.file_name())).unwrap();
    }
    std::fs::remove_dir(root.join("corpus")).ok();
    (root, to)
}

fn put(dir: &Path, file: &str, text: &str) {
    std::fs::create_dir_all(dir.join("config")).unwrap();
    std::fs::write(dir.join("config").join(file), text).unwrap();
}

/// `tks alias_guard --workspace W <args>`: (exit code, stdout, stderr).
fn guard(root: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_tks"))
        .arg("alias_guard")
        .arg("--workspace")
        .arg(root)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// The aliases `alias_guard check` calls unspecific.
fn flagged(stdout: &str) -> Vec<String> {
    let mut v: Vec<String> = ["ferrisk", "quillet", "orchel", "lanternix", "marrowind"]
        .iter()
        .filter(|a| {
            stdout
                .lines()
                .any(|l| l.contains(&format!("'{a}'")) && l.contains("common_word"))
        })
        .map(|a| (*a).to_string())
        .collect();
    v.sort();
    v
}

fn names_key_not_value(what: &str, msg: &str, file: &str, key: &str) -> Option<String> {
    if !msg.contains(file) || !msg.contains(key) {
        return Some(format!(
            "{what}: the refusal does not name {file} and {key}: {msg}"
        ));
    }
    msg.contains(MARK)
        .then(|| format!("{what}: the refusal prints the value: {msg}"))
}

#[test]
fn class_present_config_files_are_read_or_refused() {
    let mut bad: Vec<String> = Vec::new();

    // ---- alias_guard.json: refused by the guard's own commands, in both configuration directories
    let guard_bad = [
        (r#"{"allow": ["Vantrelisk""#, "is not valid JSON"),
        (r#"["Vantrelisk"]"#, "must hold an object"),
        (r#"{"word_files": "Vantrelisk.dic"}"#, "word_files"),
        (r#"{"word_files": [""]}"#, "word_files[0]"),
        (r#"{"word_files": ["Vantrelisk.dic", 4]}"#, "word_files[1]"),
        (r#"{"allow": [true]}"#, "allow[0]"),
        (r#"{"extra_words": {"Vantrelisk": 1}}"#, "extra_words"),
        (r#"{"min_chars": 0}"#, "min_chars"),
        (r#"{"min_chars": "4"}"#, "min_chars"),
        (r#"{"min_chars": 2.5}"#, "min_chars"),
    ];
    for (n, (text, key)) in guard_bad.iter().enumerate() {
        let t = tempfile::tempdir().unwrap();
        let (root, corpus) = workspace(t.path(), "corpus");
        put(if n % 2 == 0 { &root } else { &corpus }, "alias_guard.json", text);
        let (code, out, err) = guard(&root, &["check"]);
        if code == 0 {
            bad.push(format!(
                "alias_guard #{n} ({key}): `check` read a bad file: {out}"
            ));
        } else if let Some(m) =
            names_key_not_value(&format!("alias_guard #{n}"), &err, "alias_guard.json", key)
        {
            bad.push(m);
        }
        let (code, out, _) = guard(
            &root,
            &[
                "remove",
                "--entity",
                "service:quillmark",
                "--alias",
                "orchel",
                "--reason",
                "r",
                "--dry-run",
            ],
        );
        if code == 0 {
            bad.push(format!(
                "alias_guard #{n} ({key}): `remove --dry-run` read a bad file: {out}"
            ));
        }
    }
    // near misses: read, unknown keys kept
    for text in [
        "{}",
        r#"{"min_chars": 1}"#,
        r#"{"allow": ["orchel"], "owner_note": "kept"}"#,
        r#"{"word_files": [], "extra_words": []}"#,
    ] {
        let t = tempfile::tempdir().unwrap();
        let (root, _) = workspace(t.path(), "corpus");
        put(&root, "alias_guard.json", text);
        let (code, _, err) = guard(&root, &["check"]);
        if code != 0 {
            bad.push(format!("alias_guard {text}: a valid file is refused: {err}"));
        }
    }

    // ---- word files: cut at `/`, TAB or space; `#` lines skipped; a `#` inside an entry is kept
    let dics = [
        "4\nferrisk\tpo:noun\n# orchel\nlanternix/S\nquillet st:quill\n",
        "4\r\nferrisk\tpo:noun\r\n# orchel\r\nlanternix/S\r\nquillet st:quill\r\n",
        "quillet ph:kwilet\n   # orchel and marrowind are team words\nferrisk\t\tis:pl\nlanternix/SM\n",
        "lanternix\n#orchel\nferrisk/ po:x\nquillet\tst:q\torchel#x\n",
        "orchel#note\nquillet/S\nferrisk ferrisk\n  lanternix  \n#\n",
        "12\nferrisk\nquillet\nlanternix\n",
    ];
    for (n, dic) in dics.iter().enumerate() {
        let t = tempfile::tempdir().unwrap();
        let (root, _) = workspace(t.path(), "corpus");
        put(&root, "team.dic", dic);
        put(&root, "alias_guard.json", r#"{"word_files": ["team.dic"]}"#);
        let (code, out, err) = guard(&root, &["check"]);
        let got = flagged(&out);
        if code != 0 || got != ["ferrisk", "lanternix", "quillet"] {
            bad.push(format!(
                "word file #{n}: exit {code}, unspecific {got:?} (want ferrisk, lanternix, quillet): {err}"
            ));
        }
    }

    // ---- entity_anchors.json: names trimmed once; a bad file refused by plan
    let anchors_bad = [
        (r#"{"service_names": ["Vantrelisk Hub""#, "is not valid JSON"),
        (r#"["Vantrelisk Hub"]"#, "must hold an object"),
        (r#"{"service_names": "Vantrelisk Hub"}"#, "service_names"),
        (r#"{"service_names": ["Orchel Relay", 7]}"#, "service_names[1]"),
        (r#"{"service_names": [null]}"#, "service_names[0]"),
        (r#"{"service_names": ["  V  "]}"#, "service_names[0]"),
    ];
    for (n, (text, key)) in anchors_bad.iter().enumerate() {
        let t = tempfile::tempdir().unwrap();
        let (root, corpus) = workspace(t.path(), "corpus");
        put(&corpus, "entity_anchors.json", text);
        let ws = tks_workspace::Workspace::open(&root, true, None).unwrap();
        let store = ws.open_store_raw(true).unwrap();
        match tks_anchors::plan(&ws, &store) {
            Ok(_) => bad.push(format!("entity_anchors #{n} ({key}): plan read a bad file")),
            Err(e) => {
                if let Some(m) = names_key_not_value(
                    &format!("entity_anchors #{n}"),
                    &e.message,
                    "entity_anchors.json",
                    key,
                ) {
                    bad.push(m);
                }
            }
        }
    }
    for (text, want) in [
        (
            r#"{"service_names": [" Orchel Relay ", "\tQuillmark Hub"]}"#,
            vec!["Orchel Relay", "Quillmark Hub"],
        ),
        (
            r#"{"service_names": ["Orchel Relay"], "note": "kept"}"#,
            vec!["Orchel Relay"],
        ),
        (r#"{"service_names": []}"#, vec![]),
        ("{}", vec![]),
    ] {
        let t = tempfile::tempdir().unwrap();
        let (root, corpus) = workspace(t.path(), "corpus");
        put(&corpus, "entity_anchors.json", text);
        let got = tks_anchors::policy(Some(&root), &corpus).cfg.service_names;
        if got != want {
            bad.push(format!("entity_anchors {text}: names {got:?}, want {want:?}"));
        }
        let ws = tks_workspace::Workspace::open(&root, true, None).unwrap();
        let store = ws.open_store_raw(true).unwrap();
        if let Err(e) = tks_anchors::plan(&ws, &store) {
            bad.push(format!(
                "entity_anchors {text}: plan refused a valid file: {}",
                e.message
            ));
        }
    }

    // ---- holidays.json: every wrong type refused the same way
    let h =
        |extra: &str| format!(r#"{{"holidays": [{{"name": "Vantrelisk Day", "date": "03-14"{extra}}}]}}"#);
    let holidays_bad = [
        (h(r#", "through": 5"#), "holidays[0].through"),
        (h(r#", "through": "Vantrelisk""#), "holidays[0].through"),
        (h(r#", "major": "Vantrelisk""#), "holidays[0].major"),
        (h(r#", "major": 1"#), "holidays[0].major"),
        (h(r#", "aliases": "Vantrelisk""#), "holidays[0].aliases"),
        (h(r#", "aliases": {"a": "Vantrelisk"}"#), "holidays[0].aliases"),
        (h(r#", "aliases": [3]"#), "holidays[0].aliases[0]"),
        (r#"{"holidays": {"Vantrelisk": 1}}"#.to_string(), "holidays"),
        (r#"{"holidays": ["Vantrelisk Day"]}"#.to_string(), "holidays[0]"),
        (
            r#"{"holidays": [{"name": "Vantrelisk Day", "date": "Vantrelisk"}]}"#.to_string(),
            "holidays[0].date",
        ),
    ];
    for (n, (text, key)) in holidays_bad.iter().enumerate() {
        match tks_dates::anchored::Calendar::from_json(text) {
            Ok(_) => bad.push(format!("holidays #{n} ({key}): a bad file is read")),
            Err(e) => {
                if let Some(m) = names_key_not_value(&format!("holidays #{n}"), &e, "holidays.json", key) {
                    bad.push(m);
                }
            }
        }
    }
    for extra in [
        "",
        r#", "through": "03-15", "major": true"#,
        r#", "aliases": [], "major": false, "note": "kept""#,
        r#", "aliases": ["orchel day"]"#,
    ] {
        if let Err(e) = tks_dates::anchored::Calendar::from_json(&h(extra)) {
            bad.push(format!("holidays {extra}: a valid file is refused: {e}"));
        }
    }

    // ---- tks-agent.toml: a section that is not a table, and `[passes]` keys and values
    let agent_bad = [
        ("client = \"Vantrelisk\"\n", "[client]"),
        ("passes = 3\n", "[passes]"),
        ("drain = [\"Vantrelisk\"]\n", "[drain]"),
        ("[passes]\nchunk_target = \"Vantrelisk\"\n", "chunk_target"),
        ("[passes]\nchunk_tarjet = 500\n", "chunk_tarjet"),
        ("[passes]\ncompact = true\n", "compact"),
        ("[passes]\nrelations = 1.5\n", "relations"),
    ];
    let agent = |n: usize, text: &str| {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join(format!("agent-{n}.toml"));
        std::fs::write(&p, text).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        tks_agent::config::load_config(
            Some(p.to_string_lossy().as_ref()),
            tks_agent::config::Env::new(),
            None,
            &[],
        )
        .map(|_| ())
        .map_err(|e| e.0)
    };
    for (n, (text, key)) in agent_bad.iter().enumerate() {
        match agent(n, text) {
            Ok(()) => bad.push(format!("agent #{n} ({key}): a bad file is read")),
            Err(e) => {
                if let Some(m) = names_key_not_value(
                    &format!("agent #{n}"),
                    &e,
                    if key.starts_with('[') { "toml" } else { "passes" },
                    key,
                ) {
                    bad.push(m);
                }
            }
        }
    }
    for (n, text) in [
        "[passes]\nchunk_target = 2400\nrelations = 0\n",
        "[passes]\n",
        "[drain]\nworkers = 2\n",
    ]
    .iter()
    .enumerate()
    {
        if let Err(e) = agent(100 + n, text) {
            bad.push(format!("agent {text:?}: a valid file is refused: {e}"));
        }
    }

    // ---- seed.json: a non-string alias refused; a duplicate entity id warned about by name
    let seed_bad = [
        (
            json!({"g": {"person:ada": {"type": "Person", "name": "Ada Quell", "aliases": ["Ada", 7]}}}),
            "aliases[1]",
        ),
        (
            json!({"g": {"person:ada": {"type": "Person", "name": "Ada Quell", "aliases": "Vantrelisk"}}}),
            "aliases",
        ),
        (
            json!({"g": {"person:ada": {"type": 3, "name": "Ada Quell", "aliases": []}}}),
            "type",
        ),
        (
            json!({"g": {"person:ada": {"type": "Person", "name": ["Vantrelisk"], "aliases": []}}}),
            "name",
        ),
        (
            json!({"g": {"person:ada": {"type": "Person", "name": "Ada Quell", "aliases": [null]}}}),
            "aliases[0]",
        ),
        (json!({"g": {"person:ada": "Vantrelisk"}}), "person:ada"),
    ];
    for (n, (s, key)) in seed_bad.iter().enumerate() {
        let t = tempfile::tempdir().unwrap();
        let (root, corpus) = workspace(t.path(), "corpus");
        std::fs::write(corpus.join("seed.json"), s.to_string()).unwrap();
        let ws = tks_workspace::Workspace::open(&root, false, None).unwrap();
        let store = ws.open_store_raw(false).unwrap();
        match tks_engine::seed::seed(&store, &corpus) {
            Ok(()) => bad.push(format!("seed #{n} ({key}): a bad seed is applied")),
            Err(e) => {
                if let Some(m) = names_key_not_value(&format!("seed #{n}"), &e.message, "seed.json", key) {
                    bad.push(m);
                }
            }
        }
    }
    for (n, (s, dup)) in [
        (json!({"people": {"person:ada": {"type": "Person", "name": "Ada Quell", "aliases": ["Ada"]}},
                "leads": {"person:ada": {"type": "Person", "name": "Ada Quell", "aliases": ["A. Quell"]}}}), true),
        (json!({"a": {"service:orchel": {"type": "Service", "name": "Orchel", "aliases": []}},
                "b": {"service:quill": {"type": "Service", "name": "Quill", "aliases": []}},
                "c": {"service:orchel": {"type": "Service", "name": "Orchel Relay", "aliases": ["orchel relay"]}}}), true),
        (json!({"people": {"person:ada": {"type": "Person", "name": "Ada Quell", "aliases": ["Ada"]},
                           "person:bo": {"type": "Person", "name": "Bo Quell", "aliases": ["Bo"]}}}), false),
        (json!({}), false),
    ]
    .iter()
    .enumerate()
    {
        let t = tempfile::tempdir().unwrap();
        let (root, corpus) = workspace(t.path(), "corpus");
        std::fs::write(corpus.join("seed.json"), s.to_string()).unwrap();
        let (code, out, err) = guard(&root, &["remove", "--entity", "x:none", "--alias", "none", "--reason", "r", "--dry-run"]);
        let warned = err.lines().any(|l| l.starts_with("WARNING: seed.json: entity ") && l.contains(" is in group "));
        if warned != *dup {
            bad.push(format!("seed dup #{n}: warned {warned}, want {dup} (exit {code}): {out} {err}"));
        }
    }

    assert!(bad.is_empty(), "{} findings:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn class_workspace_config_has_one_directory() {
    let mut bad: Vec<String> = Vec::new();
    // (corpus_dir, in root, in corpus)
    let layouts = [
        ("corpus", true, false),
        ("corpus", false, true),
        ("corpus", true, true),
        ("corpus", false, false),
        ("data/corpus", true, false),
        ("data/corpus", false, true),
        ("data/corpus", true, true),
        (".", true, false),
    ];
    for (n, (cd, in_root, in_corpus)) in layouts.iter().enumerate() {
        let what = format!("layout #{n} corpus_dir {cd} root {in_root} corpus {in_corpus}");
        let t = tempfile::tempdir().unwrap();
        let (root, corpus) = workspace(t.path(), cd);
        let one_dir = *cd == ".";
        // alias_guard.json: the root's marks ferrisk, the corpus's quillet
        if *in_root {
            put(
                &root,
                "alias_guard.json",
                r#"{"word_files": [], "extra_words": ["ferrisk"]}"#,
            );
        }
        if *in_corpus {
            put(
                &corpus,
                "alias_guard.json",
                r#"{"word_files": [], "extra_words": ["quillet"]}"#,
            );
        }
        let (code, out, err) = guard(&root, &["check"]);
        let want: Vec<String> = if *in_root {
            vec!["ferrisk".into()]
        } else if *in_corpus {
            vec!["quillet".into()]
        } else {
            vec![]
        };
        if code != 0 || flagged(&out) != want {
            bad.push(format!(
                "{what}: alias guard flagged {:?}, want {want:?} (exit {code}): {err}",
                flagged(&out)
            ));
        }
        let warned = err
            .lines()
            .any(|l| l.starts_with("WARNING: alias_guard.json is in "));
        if warned != (*in_root && *in_corpus && !one_dir) {
            bad.push(format!("{what}: alias guard both-places warning {warned}: {err}"));
        }
        // entity_anchors.json: the root's names Orchel Relay, the corpus's Quillmark Hub
        if *in_root {
            put(
                &root,
                "entity_anchors.json",
                r#"{"service_names": ["Orchel Relay"]}"#,
            );
        }
        if *in_corpus {
            put(
                &corpus,
                "entity_anchors.json",
                r#"{"service_names": ["Quillmark Hub"]}"#,
            );
        }
        let got = tks_anchors::policy(Some(&root), &corpus).cfg.service_names;
        let want: Vec<String> = if *in_root {
            vec!["Orchel Relay".into()]
        } else if *in_corpus {
            vec!["Quillmark Hub".into()]
        } else {
            vec![]
        };
        if got != want {
            bad.push(format!("{what}: anchors read {got:?}, want {want:?}"));
        }
        // holidays.json: the corpus's copy is unreadable, so `tks passes` refuses exactly when it is the one read
        if *in_root {
            put(
                &root,
                "holidays.json",
                r#"{"holidays": [{"name": "Orchel Day", "date": "03-14"}]}"#,
            );
        }
        if *in_corpus && !one_dir {
            put(&corpus, "holidays.json", r#"{"holidays": "#);
        }
        let ws = tks_workspace::Workspace::open(&root, false, None).unwrap();
        let (mut o, mut e) = (Vec::new(), Vec::new());
        let rc = tks_passes_cli::run_on(&ws, &["status".to_string()], &mut o, &mut e);
        let refused = rc != 0 && String::from_utf8_lossy(&e).contains("holidays.json");
        if refused != (*in_corpus && !*in_root && !one_dir) {
            bad.push(format!(
                "{what}: passes refused the calendar {refused} (exit {rc}): {}",
                String::from_utf8_lossy(&e)
            ));
        }
        tks_dates::anchored::set_calendar(tks_dates::anchored::Calendar::default_calendar());
    }
    assert!(bad.is_empty(), "{} findings:\n{}", bad.len(), bad.join("\n"));
}
