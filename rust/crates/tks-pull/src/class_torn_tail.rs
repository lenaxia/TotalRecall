//! D04 class test `class_append_after_a_torn_tail_keeps_every_committed_line` for the private JSON-lines logs of this crate's
//! [`crate::make_doc::append_private`]: the exclusion log (`excluded.log.jsonl`) and the run logs (`runs/<id>.jsonl`, the daily
//! run's log). After a torn tail (1 byte, half a line, all but the newline, a whole object without its newline) every committed
//! line stays, every appended line is its own line, the fragment is in one side file `<log>.torn-<UTC>` (0600 like the log);
//! near-miss: a clean log moves nothing.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::too_many_lines)]

use crate::make_doc::append_private;
use std::path::{Path, PathBuf};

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

#[test]
fn class_append_after_a_torn_tail_keeps_every_committed_line() {
    let line = |i: usize| {
        format!(
            "{{\"at\": \"2031-04-0{}T10:00:00Z\", \"event\": \"phase\", \"key\": \"quarry-note-{i}\", \"reason\": \"kiln roster of Anouk Brede\"}}\n",
            1 + i % 9
        )
    };
    let whole = line(99);
    let frags: [(&str, Option<Vec<u8>>); 5] = [
        ("1 byte", Some(b"{".to_vec())),
        ("half a line", Some(whole.as_bytes()[..whole.len() / 2].to_vec())),
        ("all but the newline", Some(whole.trim_end().as_bytes().to_vec())),
        (
            "a whole object without its newline",
            Some(b"{\"at\": \"2030-12-01T00:00:00Z\", \"event\": \"stop\"}".to_vec()),
        ),
        ("clean log (near-miss)", None),
    ];
    let logs = [
        "excluded.log.jsonl",
        "runs/2030-12-01-a.jsonl",
        "state/runs/r-0007.jsonl",
    ];
    let mut bad = Vec::new();
    for log_name in logs {
        for (what, frag) in &frags {
            let d = tempfile::tempdir().unwrap();
            let log = d.path().join(log_name);
            let committed: Vec<String> = (0..3).map(line).collect();
            for l in &committed {
                append_private(&log, l).unwrap();
            }
            if let Some(f) = frag {
                use std::io::Write as _;
                std::fs::OpenOptions::new()
                    .append(true)
                    .open(&log)
                    .unwrap()
                    .write_all(f)
                    .unwrap();
            }
            let later: Vec<String> = (10..13).map(line).collect();
            for l in &later {
                append_private(&log, l).unwrap();
            }
            let text = std::fs::read_to_string(&log).unwrap();
            let want: String = committed.iter().chain(later.iter()).cloned().collect();
            if text != want {
                bad.push(format!(
                    "{log_name} {what}: the log is {:?}",
                    text.lines().collect::<Vec<_>>()
                ));
            }
            if text
                .lines()
                .any(|l| serde_json::from_str::<serde_json::Value>(l).is_err())
            {
                bad.push(format!("{log_name} {what}: a line does not parse"));
            }
            let sides = side_files(&log);
            match frag {
                Some(f) => {
                    if sides.len() != 1 || &std::fs::read(&sides[0]).unwrap() != f {
                        bad.push(format!(
                            "{log_name} {what}: side files {sides:?}, expected one holding the fragment"
                        ));
                    } else {
                        use std::os::unix::fs::PermissionsExt as _;
                        let m = std::fs::metadata(&sides[0]).unwrap().permissions().mode() & 0o777;
                        if m != 0o600 {
                            bad.push(format!(
                                "{log_name} {what}: the side file has mode {m:o}, the log is 0600"
                            ));
                        }
                    }
                }
                None => {
                    if !sides.is_empty() {
                        bad.push(format!(
                            "{log_name} {what}: side files {sides:?} although nothing was torn"
                        ));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} findings:\n{}", bad.len(), bad.join("\n"));
}
