//! D04 class test `class_append_after_a_torn_tail_keeps_every_committed_line` for `anchors/log.jsonl` (the `log` of apply,
//! evidence and undo): after a torn tail (1 byte, half a line, all but the newline, a whole object without its newline) every
//! committed line stays, every appended line is its own line and parses, and the fragment is in one side file
//! `log.jsonl.torn-<UTC>`; near-miss: a clean log moves nothing.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::too_many_lines)]

use super::log;
use serde_json::{Value, json};

#[test]
fn class_append_after_a_torn_tail_keeps_every_committed_line() {
    let ev = |i: usize, op: &str| json!({"event_id": format!("anc-{i:024x}"), "op": op, "at": format!("2029-0{}-0{}T07:30:00Z", 1 + i % 9, 1 + i % 8), "entities": i, "aliases": i % 3});
    let one = format!(
        "{}\n",
        tks_core::pyjson::dumps_compact(&ev(77, "anchors.apply"), false)
    );
    let frags: [(&str, Option<Vec<u8>>); 5] = [
        ("1 byte", Some(b"{".to_vec())),
        ("half a line", Some(one.as_bytes()[..one.len() / 2].to_vec())),
        ("all but the newline", Some(one.trim_end().as_bytes().to_vec())),
        (
            "a whole object without its newline",
            Some(br#"{"event_id": "anc-0", "op": "anchors.undo"}"#.to_vec()),
        ),
        ("clean log (near-miss)", None),
    ];
    let mut bad = Vec::new();
    for (what, frag) in &frags {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("anchors");
        for (i, op) in ["anchors.apply", "anchors.evidence"].iter().enumerate() {
            log(&d, &ev(i, op)).unwrap();
        }
        let p = d.join("log.jsonl");
        let committed = std::fs::read_to_string(&p).unwrap();
        if let Some(f) = frag {
            use std::io::Write as _;
            std::fs::OpenOptions::new()
                .append(true)
                .open(&p)
                .unwrap()
                .write_all(f)
                .unwrap();
        }
        for (i, op) in ["anchors.undo", "anchors.apply", "anchors.evidence"]
            .iter()
            .enumerate()
        {
            log(&d, &ev(10 + i, op)).unwrap();
        }
        let text = std::fs::read_to_string(&p).unwrap();
        if !text.starts_with(&committed) {
            bad.push(format!("{what}: a committed line changed: {text:?}"));
        }
        let lines: Vec<&str> = text.lines().collect();
        if lines.len() != 5
            || lines.iter().any(|l| serde_json::from_str::<Value>(l).is_err())
            || !text.ends_with('\n')
        {
            bad.push(format!(
                "{what}: {} lines, not the 2 committed + 3 appended, each parsing: {lines:?}",
                lines.len()
            ));
        }
        let sides: Vec<_> = std::fs::read_dir(&d)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("log.jsonl.torn-"))
            .map(|e| e.path())
            .collect();
        match frag {
            Some(f) if sides.len() != 1 || &std::fs::read(&sides[0]).unwrap() != f => {
                bad.push(format!(
                    "{what}: side files {sides:?}, expected one holding the fragment"
                ));
            }
            None if !sides.is_empty() => {
                bad.push(format!("{what}: side files {sides:?} although nothing was torn"));
            }
            _ => {}
        }
    }
    assert!(bad.is_empty(), "{} findings:\n{}", bad.len(), bad.join("\n"));
}
