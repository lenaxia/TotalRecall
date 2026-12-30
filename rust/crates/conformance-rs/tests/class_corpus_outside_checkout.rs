//! DI-2 (debuginfo), class `class_generated_corpus_stays_out_of_checkout`: the scale area's corpus generator wrote into the repository.
//! `conformance/tools/corpusgen/lanterns.py` defaulted its output to `conformance/tools/scale/corpus` beside itself and ignored
//! `--help`, so a bare run (or `--help`) left 450 untracked documents in `git status`. The fix: `--out` is required (a bare run, a
//! `--seed` alone or a dangling `--out` print the usage and write nothing), and conformance-rs passes an `--out` under its scratch root.
//!
//! Variants: the generator with no arguments, `--help`, `-h`, `--seed` alone, `--out` as the last argument with no value, from the
//! checkout's root and from the generator's own directory. Near misses (must still write): `--out DIR`, `--seed N --out DIR`, `--out DIR
//! --seed N`, each of them only under DIR. A conformance-rs run of a real scale case with a working interpreter leaves the checkout
//! byte for byte as it was (`--ignored`: it builds the scale workspace).
#![allow(clippy::expect_used, clippy::panic, clippy::too_many_lines)]
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("repo")
}

/// The interpreter the scale area uses (`$TKS_CONF_PYTHON`, else the first `python3` on PATH).
fn python() -> PathBuf {
    if let Some(p) = std::env::var_os("TKS_CONF_PYTHON") {
        return PathBuf::from(p);
    }
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|d| d.join("python3"))
        .find(|p| p.is_file())
        .expect("python3 on PATH (or TKS_CONF_PYTHON)")
}

/// Every file under `dir` with its bytes (symlinks recorded by target, not followed).
fn tree(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut m = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).expect("read_dir") {
            let e = e.expect("entry");
            let p = e.path();
            let t = e.file_type().expect("file type");
            let rel = p.strip_prefix(dir).expect("rel").to_path_buf();
            if t.is_symlink() {
                m.insert(
                    rel,
                    std::fs::read_link(&p)
                        .expect("link")
                        .to_string_lossy()
                        .as_bytes()
                        .to_vec(),
                );
            } else if t.is_dir() {
                stack.push(p);
            } else {
                m.insert(rel, std::fs::read(&p).expect("read"));
            }
        }
    }
    m
}

/// A checkout copy: `conformance/tools` copied (the generator's own directory is real, so a write beside it lands in the copy),
/// `conformance/cases` holding `cases` alone, every other entry linked to the real repository.
fn checkout(cases: &[(&str, String)]) -> tempfile::TempDir {
    let real = repo();
    let r = tempfile::tempdir().expect("tempdir");
    for e in std::fs::read_dir(&real).expect("repo dir") {
        let e = e.expect("entry");
        if e.file_name() != "conformance" && !e.file_name().to_string_lossy().starts_with("target") {
            std::os::unix::fs::symlink(e.path(), r.path().join(e.file_name())).expect("link");
        }
    }
    let conf = r.path().join("conformance");
    let gen_dir = conf.join("tools/corpusgen");
    std::fs::create_dir_all(&gen_dir).expect("mkdir");
    std::fs::copy(
        real.join("conformance/tools/corpusgen/lanterns.py"),
        gen_dir.join("lanterns.py"),
    )
    .expect("copy generator");
    std::fs::create_dir_all(conf.join("cases")).expect("mkdir");
    for e in std::fs::read_dir(real.join("conformance")).expect("conformance dir") {
        let e = e.expect("entry");
        if e.file_name() != "cases" && e.file_name() != "tools" {
            std::os::unix::fs::symlink(e.path(), conf.join(e.file_name())).expect("link");
        }
    }
    for (file, text) in cases {
        std::fs::write(conf.join("cases").join(file), text).expect("case file");
    }
    r
}

#[test]
fn class_generated_corpus_stays_out_of_checkout() {
    let py = python();
    // refused: no output named; nothing may be written anywhere in the checkout
    let refused: Vec<(&str, Vec<&str>, &str)> = vec![
        ("no arguments", vec![], ""),
        ("--help", vec!["--help"], ""),
        ("-h", vec!["-h"], "conformance/tools/corpusgen"),
        ("--seed alone", vec!["--seed", "20291111"], ""),
        (
            "--seed alone, from the generator's directory",
            vec!["--seed", "20300401"],
            "conformance/tools/corpusgen",
        ),
        ("dangling --out", vec!["--seed", "20310101", "--out"], ""),
    ];
    for (what, args, cwd) in refused {
        let r = checkout(&[]);
        let before = tree(r.path());
        let st = Command::new(&py)
            .arg(r.path().join("conformance/tools/corpusgen/lanterns.py"))
            .args(&args)
            .current_dir(r.path().join(cwd))
            .stdin(Stdio::null())
            .output()
            .expect("spawn generator");
        assert!(
            String::from_utf8_lossy(&st.stderr).contains("usage: lanterns.py --out DIR"),
            "{what}: no usage message"
        );
        if args.iter().any(|a| *a == "--help" || *a == "-h") {
            assert!(st.status.success(), "{what}: help exits 0");
        } else {
            assert_eq!(
                st.status.code(),
                Some(2),
                "{what}: a missing --out is a usage error"
            );
        }
        assert_eq!(
            tree(r.path()),
            before,
            "{what}: the generator wrote into the checkout"
        );
    }
    // near misses: an explicit --out still writes the corpus, and only there
    let written: Vec<(&str, Vec<&str>)> = vec![
        ("--out DIR", vec!["--out", "@"]),
        ("--seed N --out DIR", vec!["--seed", "20291111", "--out", "@"]),
        ("--out DIR --seed N", vec!["--out", "@", "--seed", "20300401"]),
    ];
    for (what, args) in written {
        let r = checkout(&[]);
        let out = tempfile::tempdir().expect("out dir");
        let before = tree(r.path());
        let args: Vec<String> = args
            .iter()
            .map(|a| {
                if *a == "@" {
                    out.path().to_string_lossy().to_string()
                } else {
                    (*a).to_string()
                }
            })
            .collect();
        let st = Command::new(&py)
            .arg(r.path().join("conformance/tools/corpusgen/lanterns.py"))
            .args(&args)
            .current_dir(r.path())
            .stdin(Stdio::null())
            .output()
            .expect("spawn generator");
        assert!(
            st.status.success(),
            "{what}: {}",
            String::from_utf8_lossy(&st.stderr)
        );
        for f in ["manifest.json", "ground_truth.json", "questions.json"] {
            assert!(
                out.path().join(f).is_file(),
                "{what}: {f} not written under --out"
            );
        }
        assert!(
            std::fs::read_dir(out.path().join("docs")).expect("docs").count() > 100,
            "{what}: the documents are not under --out"
        );
        assert_eq!(
            tree(r.path()),
            before,
            "{what}: the generator wrote into the checkout"
        );
    }
}

/// The end-to-end variant: conformance-rs over a real scale case (the generator succeeds) leaves the checkout as it was. Building the
/// scale workspace takes ~4.5 min in a debug build, so it runs on request: `cargo test -p conformance-rs --test
/// class_corpus_outside_checkout -- --ignored` (and `conformance-rs --gate all` followed by `git status` checks the same).
#[test]
#[ignore = "builds the scale workspace (~4.5 min in a debug build); run with --ignored"]
fn class_generated_corpus_stays_out_of_checkout_conformance_run() {
    let py = python();
    let text = std::fs::read_to_string(repo().join("conformance/cases/l1.scale_session+r2.jsonl"))
        .expect("scale cases");
    let case = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .min_by_key(|l| l.len())
        .expect("a scale case");
    let id = serde_json::from_str::<Value>(case).expect("case json")["id"]
        .as_str()
        .expect("case id")
        .to_string();
    let r = checkout(&[("l1.scale_session+di.jsonl", format!("{case}\n"))]);
    let before = tree(r.path());
    let res_dir = tempfile::tempdir().expect("results dir");
    let res = res_dir.path().join("results.json");
    let st = Command::new(env!("CARGO_BIN_EXE_conformance-rs"))
        .arg("--repo")
        .arg(r.path())
        .args(["--only", "l1.scale_session", "--out"])
        .arg(&res)
        .env("TKS_CONF_PYTHON", &py)
        .env("TMPDIR", res_dir.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("spawn conformance-rs");
    assert!(st.code().is_some(), "conformance-rs killed by a signal");
    let out: Value =
        serde_json::from_str(&std::fs::read_to_string(&res).expect("results")).expect("results json");
    let got = &out["cases"][id.as_str()];
    assert!(!got.is_null(), "scale case {id} did not run");
    assert_eq!(
        got.get("status").and_then(Value::as_str),
        Some("pass"),
        "scale case {id} with a working generator: {got}"
    );
    assert_eq!(tree(r.path()), before, "conformance-rs wrote into the checkout");
}
