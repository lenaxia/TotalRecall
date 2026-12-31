//! D04 class test `class_append_after_a_torn_tail_keeps_every_committed_line`: a crash in the middle of a registry append leaves
//! the log's last line without its newline. The next append must not glue its first line onto that fragment: every committed
//! line stays byte-identical and readable (strict and non-strict), every new line is its own line, the fragment is moved to one
//! side file `<log>.torn-<UTC>` holding exactly its bytes, a read before that append (strict: the replay on open) sees the committed
//! lines and not the fragment, and a read that skips a line says so once on stderr.
//! Variants differ in the fragment (1 byte, half a line, all but the newline, a whole JSON object without its newline, a cut
//! inside a multi-byte character), the events (claim dismissals, answers, retypes, invented names, 2029-2031), how many appends
//! follow (1 to 3, one with several events), and a rolled-back unit; near-misses (a clean log, an empty log, no log) move nothing.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::too_many_lines)]

use crate::{append, read};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const NOW: &str = "2030-03-14T09:26:53Z";

fn events(tag: &str, n: usize) -> Vec<Value> {
    let names = [
        "Brindlecomb",
        "Ostrel Quay",
        "Tamsin Vell",
        "Halloran Spur",
        "Quillon Yard",
    ];
    (0..n)
        .map(|i| match i % 3 {
            0 => json!({"status": "junk", "claim_key": format!("ck-{tag}-{i}"), "reason": "wrong row",
                        "created_at": format!("2029-0{}-1{}T08:00:00Z", 1 + i % 9, i % 10)}),
            1 => json!({"surface": names[i % names.len()], "status": "alias", "entity_id": format!("ent-{tag}-{i}"),
                        "kind": "person"}),
            _ => json!({"surface": format!("ent-{tag}-{i}"), "status": "retype", "entity_id": format!("ent-{tag}-{i}"),
                        "kind": "Service", "note": format!("moved on 2031-1{}-0{}", i % 3, 1 + i % 8)}),
        })
        .collect()
}

fn side_files(log: &Path) -> Vec<PathBuf> {
    let name = format!("{}.torn-", log.file_name().unwrap().to_str().unwrap());
    let mut v: Vec<PathBuf> = std::fs::read_dir(log.parent().unwrap())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_str().unwrap().starts_with(&name))
        .map(|e| e.path())
        .collect();
    v.sort();
    v
}

/// The fragment a crash leaves of the line `next` (the line the interrupted append was writing).
#[derive(Clone, Copy, Debug)]
enum Frag {
    OneByte,
    Half,
    AllButNewline,
    /// a whole JSON object without its newline (the write stopped just before it)
    WholeObject,
    /// cut inside a multi-byte character (`é` of `Rénata`)
    MidChar,
}

fn fragment(f: Frag) -> Vec<u8> {
    let next = r#"{"status": "junk", "claim_key": "ck-torn", "reason": "Rénata Oduya said so on 2030-02-11", "event_id": "rev-0000000000000000000000aa"}"#;
    let b = next.as_bytes();
    match f {
        Frag::OneByte => b[..1].to_vec(),
        Frag::Half => b[..b.len() / 2].to_vec(),
        Frag::AllButNewline | Frag::WholeObject => b.to_vec(),
        Frag::MidChar => {
            let at = next.find('é').unwrap();
            b[..=at].to_vec()
        }
    }
}

struct Case {
    what: &'static str,
    committed: usize,
    frag: Option<Frag>,
    /// events per later append
    appends: &'static [usize],
    /// the log does not exist / is empty before the appends (near-misses)
    start: Start,
}

#[derive(Clone, Copy, PartialEq)]
enum Start {
    Lines,
    Empty,
    Missing,
}

#[test]
fn class_append_after_a_torn_tail_keeps_every_committed_line() {
    let cases = [
        Case {
            what: "1 byte after 3 lines",
            committed: 3,
            frag: Some(Frag::OneByte),
            appends: &[1],
            start: Start::Lines,
        },
        Case {
            what: "half a line after 5 lines",
            committed: 5,
            frag: Some(Frag::Half),
            appends: &[1, 1, 1],
            start: Start::Lines,
        },
        Case {
            what: "all but the newline",
            committed: 2,
            frag: Some(Frag::AllButNewline),
            appends: &[2],
            start: Start::Lines,
        },
        Case {
            what: "a whole object, no newline",
            committed: 4,
            frag: Some(Frag::WholeObject),
            appends: &[1, 3],
            start: Start::Lines,
        },
        Case {
            what: "cut inside a character",
            committed: 1,
            frag: Some(Frag::MidChar),
            appends: &[1],
            start: Start::Lines,
        },
        Case {
            what: "the log is only a fragment",
            committed: 0,
            frag: Some(Frag::Half),
            appends: &[1, 1],
            start: Start::Lines,
        },
        Case {
            what: "one append of 3 events",
            committed: 6,
            frag: Some(Frag::OneByte),
            appends: &[3],
            start: Start::Lines,
        },
        // near-misses: nothing is torn, nothing is moved
        Case {
            what: "clean log",
            committed: 3,
            frag: None,
            appends: &[1, 2],
            start: Start::Lines,
        },
        Case {
            what: "empty log",
            committed: 0,
            frag: None,
            appends: &[1],
            start: Start::Empty,
        },
        Case {
            what: "no log yet",
            committed: 0,
            frag: None,
            appends: &[2],
            start: Start::Missing,
        },
    ];
    let mut bad = Vec::new();
    for (ci, c) in cases.iter().enumerate() {
        let d = tempfile::tempdir().unwrap();
        let log = d.path().join("registry_log.jsonl");
        match c.start {
            Start::Missing => {}
            Start::Empty => std::fs::write(&log, "").unwrap(),
            Start::Lines => {
                std::fs::write(&log, "").unwrap();
                if c.committed > 0 {
                    append(
                        &log,
                        &events(&format!("c{ci}"), c.committed),
                        None,
                        Some("orla"),
                        NOW,
                    )
                    .unwrap();
                }
            }
        }
        let before: Vec<String> = std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect();
        let frag = c.frag.map(fragment);
        if let Some(f) = &frag {
            use std::io::Write as _;
            std::fs::OpenOptions::new()
                .append(true)
                .open(&log)
                .unwrap()
                .write_all(f)
                .unwrap();
        }
        // before any append: a strict read (the replay on open) and a non-strict one see the committed lines, not the fragment
        for strict in [true, false] {
            match read(&log, strict) {
                Ok(evs) if evs.len() == before.len() => {}
                Ok(evs) => bad.push(format!(
                    "{}: read (strict {strict}) before the append: {} events, expected the {} committed",
                    c.what,
                    evs.len(),
                    before.len()
                )),
                Err(e) => bad.push(format!(
                    "{}: read (strict {strict}) before the append fails: {}",
                    c.what, e.message
                )),
            }
        }
        let mut written: Vec<String> = Vec::new();
        for (ai, n) in c.appends.iter().enumerate() {
            match append(
                &log,
                &events(&format!("a{ci}-{ai}"), *n),
                None,
                Some("teodor"),
                NOW,
            ) {
                Ok(l) => written.extend(l),
                Err(e) => bad.push(format!("{}: append {ai}: {}", c.what, e.message)),
            }
        }
        let bytes = std::fs::read(&log).unwrap();
        let Ok(text) = String::from_utf8(bytes.clone()) else {
            bad.push(format!("{}: the log is not UTF-8 after the appends", c.what));
            continue;
        };
        if !text.ends_with('\n') {
            bad.push(format!("{}: the log does not end in a newline", c.what));
        }
        let now: Vec<&str> = text.lines().collect();
        let want: Vec<&str> = before
            .iter()
            .map(String::as_str)
            .chain(written.iter().map(String::as_str))
            .collect();
        if now != want {
            bad.push(format!(
                "{}: lines {:?}..., expected the {} committed then the {} written ({:?}...)",
                c.what,
                now.iter()
                    .map(|l| l.chars().take(50).collect::<String>())
                    .collect::<Vec<_>>(),
                before.len(),
                written.len(),
                want.iter()
                    .map(|l| l.chars().take(50).collect::<String>())
                    .collect::<Vec<_>>()
            ));
        }
        match read(&log, true) {
            Ok(evs) if evs.len() == want.len() => {}
            Ok(evs) => bad.push(format!(
                "{}: strict read {} events, expected {}",
                c.what,
                evs.len(),
                want.len()
            )),
            Err(e) => bad.push(format!("{}: strict read fails: {}", c.what, e.message)),
        }
        if let Ok(evs) = read(&log, false)
            && evs.len() != want.len()
        {
            bad.push(format!(
                "{}: non-strict read {} events, expected {}",
                c.what,
                evs.len(),
                want.len()
            ));
        }
        let sides = side_files(&log);
        match &frag {
            Some(f) => {
                if sides.len() == 1 {
                    let got = std::fs::read(&sides[0]).unwrap();
                    if &got != f {
                        bad.push(format!(
                            "{}: the side file holds {:?}, not the fragment {:?}",
                            c.what,
                            String::from_utf8_lossy(&got),
                            String::from_utf8_lossy(f)
                        ));
                    }
                } else {
                    bad.push(format!(
                        "{}: {} side files, expected 1 holding the fragment",
                        c.what,
                        sides.len()
                    ));
                }
            }
            None => {
                if !sides.is_empty() {
                    bad.push(format!("{}: nothing was torn, but side files {sides:?}", c.what));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} findings:\n{}", bad.len(), bad.join("\n"));
}

/// A rolled-back unit restores the log WITHOUT the torn tail (it was moved aside before the unit remembered the file); the side
/// file keeps the fragment, and the next append is clean.
#[test]
fn class_append_after_a_torn_tail_keeps_every_committed_line_rolled_back_unit() {
    use tks_store::{OpenMode, SqliteStore, Store};
    let d = tempfile::tempdir().unwrap();
    let log = d.path().join("registry_log.jsonl");
    append(&log, &events("rb", 3), None, Some("yusra"), NOW).unwrap();
    let committed = std::fs::read_to_string(&log).unwrap();
    {
        use std::io::Write as _;
        std::fs::OpenOptions::new()
            .append(true)
            .open(&log)
            .unwrap()
            .write_all(&fragment(Frag::Half))
            .unwrap();
    }
    let st = SqliteStore::open(":memory:", OpenMode::ReadWrite, NOW).unwrap();
    let r: Result<(), tks_core::Error> = tks_store::in_transaction(&st, || {
        append(
            &log,
            &events("rb-x", 2),
            Some(&st as &dyn Store),
            Some("bram"),
            NOW,
        )?;
        Err(tks_core::Error::new(
            tks_core::ErrorCode::InvalidRequest,
            "the unit fails after the log write",
        ))
    });
    assert!(r.is_err());
    let mut bad = Vec::new();
    let after = std::fs::read_to_string(&log).unwrap();
    if after != committed {
        bad.push(format!(
            "after the rollback the log is {:?}, expected the committed lines alone",
            after.lines().last()
        ));
    }
    let sides = side_files(&log);
    if sides.len() != 1 || std::fs::read(&sides[0]).unwrap() != fragment(Frag::Half) {
        bad.push(format!("side files {sides:?}: expected one holding the fragment"));
    }
    let l = append(&log, &events("rb-y", 1), None, Some("ines"), NOW).unwrap();
    let want = format!("{committed}{}\n", l[0]);
    if std::fs::read_to_string(&log).unwrap() != want {
        bad.push("the append after the rollback is not one clean line after the committed ones".into());
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

const CHILD: &str = "TKS_CLASS_TORN_CHILD";

/// The reader warns once: a non-strict read that skips a line (a torn tail, or an old glued line) prints ONE warning per process
/// on stderr with the count and the line numbers, and names the side files of earlier torn tails. Run in a child process (this
/// test binary again) so its stderr can be read.
#[test]
fn class_append_after_a_torn_tail_keeps_every_committed_line_reader_warns() {
    if let Ok(dir) = std::env::var(CHILD) {
        let log = Path::new(&dir).join("registry_log.jsonl");
        for _ in 0..3 {
            let _ = read(&log, false);
        }
        let _ = crate::parse(["{\"status\": \"junk\"}", "{\"stat"], false);
        let _ = crate::parse(["{\"status\": \"junk\"}", "{\"stat"], false);
        return;
    }
    let cases: [(&str, &str, Option<&str>, &[&str]); 3] = [
        // (what, log text, a side file of an earlier torn tail, phrases the warning must hold)
        (
            "a torn tail",
            "{\"status\": \"junk\", \"claim_key\": \"ck-1\"}\n{\"status\": \"ali",
            None,
            &["skipped 1 unreadable line", "line 2", "no newline"],
        ),
        (
            "an old glued line, side file kept",
            "{\"status\": \"junk\", \"claim_key\": \"ck-1\"}\n{\"st{\"status\": \"junk\"}\n{\"status\": \"retype\"}\n",
            Some("registry_log.jsonl.torn-20300101T000000Z"),
            &[
                "skipped 1 unreadable line",
                "line 2",
                "registry_log.jsonl.torn-20300101T000000Z",
            ],
        ),
        (
            "two bad lines",
            "[1]\n{\"status\": \"junk\"}\nnot json\n",
            None,
            &["skipped 2 unreadable line", "lines 1, 3"],
        ),
    ];
    let exe = std::env::current_exe().unwrap();
    let mut bad = Vec::new();
    for (what, text, side, phrases) in cases {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("registry_log.jsonl"), text).unwrap();
        if let Some(s) = side {
            std::fs::write(d.path().join(s), "{\"x").unwrap();
        }
        let out = std::process::Command::new(&exe)
            .args([
                "--exact",
                "class_torn_tail::class_append_after_a_torn_tail_keeps_every_committed_line_reader_warns",
                "--nocapture",
                "--test-threads",
                "1",
            ])
            .env(CHILD, d.path())
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        let warned: Vec<&str> = err
            .lines()
            .filter(|l| l.contains("registry_log.jsonl: skipped"))
            .collect();
        if warned.len() == 1 {
            for p in phrases {
                if !warned[0].contains(p) {
                    bad.push(format!("{what}: the warning lacks {p:?}: {}", warned[0]));
                }
            }
        } else {
            bad.push(format!(
                "{what}: {} reader warnings for 3 reads, expected 1: {err:?}",
                warned.len()
            ));
        }
        let lines_warn = err
            .lines()
            .filter(|l| l.contains("registry log lines: skipped"))
            .count();
        if lines_warn != 1 {
            bad.push(format!(
                "{what}: {lines_warn} warnings for two parses of stored lines that skip one, expected 1"
            ));
        }
    }
    // near-miss: a clean log read non-strictly prints nothing
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("registry_log.jsonl"), "{\"status\": \"junk\"}\n").unwrap();
    let out = std::process::Command::new(&exe)
        .args([
            "--exact",
            "class_torn_tail::class_append_after_a_torn_tail_keeps_every_committed_line_reader_warns",
            "--nocapture",
            "--test-threads",
            "1",
        ])
        .env(CHILD, d.path())
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    if err.lines().any(|l| l.contains("registry_log.jsonl: skipped")) {
        bad.push(format!("clean log: a warning anyway: {err:?}"));
    }
    assert!(bad.is_empty(), "{} findings:\n{}", bad.len(), bad.join("\n"));
}
