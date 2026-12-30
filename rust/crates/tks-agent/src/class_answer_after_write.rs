//! PC-4 (pc-followups, the 12-23 1 PM daily): an extractor wrote its answer file and ran `tks agent answer` in the same parallel
//! step, so `answer` could read the file before the write (or an edit of it) had landed and store the earlier version. The class
//! `class_answer_reports_a_file_changed_after_read`: whatever document kind and whatever the late write changes (a flag of one fact,
//! a quote, an added record, a category), `answer` reports `changed_after_read` (and the text line `CHANGED_AFTER_READ`) when the
//! file holds a different answer after the submit than the one it read. Near misses that must NOT report: no late write, the same
//! bytes written again, the same answer reformatted (whitespace, key order), a write that landed before `answer` read the file, and an
//! accepted answer file in the queue directory (deleted by `answer` itself).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)] // class tests: a test fails by panicking

use crate::client::L1;
use crate::drain::EXTRACTION_KINDS;
use crate::pull::{Pull, format_answer};
use serde_json::{Value, json};

const KINDS: [&str; 6] = ["mail", "ticket", "meeting", "design", "chat", "table"];
const NAMES: [&str; 6] = [
    "Ilka Dravenmoor",
    "Pascoe Venn",
    "Riya Halloway",
    "Ewart Junot",
    "Mireille Asante",
    "Tobiah Kerrow",
];

fn put(l1: &L1, kind: &str, v: usize) -> String {
    let year = 2029 + (v % 3);
    let day = format!("{year}-{:02}-{:02}", 1 + (v % 11), 1 + (v % 27));
    let who = NAMES[v % NAMES.len()];
    let head = match kind {
        "mail" => format!(
            "Source: email\nSubject: RE: sluice {v}\nFrom: {who} <s{v}@example.invalid>\nDate: {day}\n"
        ),
        "ticket" => format!("Source: ticket\nSubject: Ticket {v}: sluice gate\nDate: {day}\n"),
        "meeting" => format!("Source: meeting-summary\nSubject: Sluice weekly {v}\nDate: {day}\n"),
        "design" => format!("# Sluice design {v}\n\nAuthor: {who}\nDate: {day}\n"),
        "chat" => format!("Source: slack\nSubject: #sluice-{v}: thread\nDate: {day}\nChannel: #sluice-{v}\n"),
        _ => format!("# Sluice gates {v}\n\nDate: {day}\n\n| gate | owner |\n|---|---|\n| g1 | {who} |\n"),
    };
    let text = format!(
        "{head}\n{who} will reseal sluice gate {v} by {day}.\n\nThe gate {v} survey is blocked on a permit.\n"
    );
    let key = format!("caw-{kind}-{v}");
    let r = l1
        .call(
            "documents.put",
            &json!({"external_key": key, "text": text, "date": day, "fidelity": "RAW_TRANSCRIPT", "idempotency_key": format!("put-{key}")}),
        )
        .unwrap();
    r["doc_id"]
        .as_str()
        .or_else(|| r["document"]["doc_id"].as_str())
        .unwrap()
        .to_string()
}

fn categorization(kind: &str, v: usize) -> Value {
    json!({"category": "thread", "category_type": if kind == "chat" { "chat" } else { "meeting_notes" },
           "expected_item_kinds": [], "key_terms": [], "purpose": format!("Synthetic {v}."), "reading_notes": "Short.",
           "suggested_chunking": [], "topics": []})
}

/// What the late write does to the answer of variant `v` (the first six change it; the rest are near misses).
#[derive(Clone, Copy, Debug)]
enum Late {
    Flag,
    Quote,
    Topics,
    Category,
    Purpose,
    Envelope,
    None,
    SameBytes,
    Reformatted,
    BeforeRead,
}

const CHANGES: [Late; 6] = [
    Late::Flag,
    Late::Quote,
    Late::Topics,
    Late::Category,
    Late::Purpose,
    Late::Envelope,
];
const MISSES: [Late; 4] = [Late::None, Late::SameBytes, Late::Reformatted, Late::BeforeRead];

fn late_answer(late: Late, ans: &Value) -> Value {
    let mut a = ans.clone();
    match late {
        Late::Flag => a["retracts"] = json!(true),
        Late::Quote => a["reading_notes"] = json!("Short; the second paragraph names the blocker."),
        Late::Topics => a["topics"] = json!(["permit"]),
        Late::Category => a["category_type"] = json!("ticket"),
        Late::Purpose => a["purpose"] = json!("Synthetic, revised."),
        Late::Envelope => return json!({"answered_by": "caw-x-2", "answer": {"category": "other"}}),
        _ => {}
    }
    a
}

/// Pretty JSON with the keys in reverse order: the same answer written differently.
fn reformatted(v: &Value) -> String {
    let m = v.as_object().unwrap();
    let parts: Vec<String> = m
        .iter()
        .rev()
        .map(|(k, x)| format!("  {}:   {}", json!(k), x))
        .collect();
    format!("{{\n{}\n}}\n", parts.join(",\n"))
}

#[test]
fn class_answer_reports_a_file_changed_after_read() {
    let tmp = tempfile::tempdir().unwrap();
    let tks = tks_sdk::Tks::create(
        tmp.path().join("ws"),
        &tks_sdk::CreateOptions::default(),
        &tks_sdk::OpenOptions::default(),
    )
    .unwrap();
    let l1 = L1::new(Box::new(tks), "inprocess");
    let briefs = tmp.path().join("briefs");
    std::fs::create_dir_all(&briefs).unwrap();
    let qdir = tmp.path().join("queue");
    std::fs::create_dir_all(&qdir).unwrap();
    let cases: Vec<(Late, bool)> = CHANGES
        .iter()
        .map(|l| (*l, true))
        .chain(MISSES.iter().map(|l| (*l, false)))
        .collect();
    let mut accepted_changed = 0;
    for (v, (late, want)) in cases.iter().enumerate() {
        let kind = KINDS[v % KINDS.len()];
        let doc = put(&l1, kind, v);
        let mut p = Pull::new(
            &l1,
            "caw-x-2",
            qdir.clone(),
            vec![doc.clone()],
            vec![],
            600,
            Some(EXTRACTION_KINDS.iter().map(|s| (*s).to_string()).collect()),
        )
        .unwrap();
        let res = p.next(5).unwrap();
        let item = &res["items"].as_array().unwrap()[0];
        assert_eq!(item["kind"], "categorize_document", "{res}");
        let wid = item["work_item_id"].as_str().unwrap().to_string();
        let file = briefs.join(format!("{wid}.answer.json"));
        let first = categorization(kind, v);
        let first_text = tks_core::pyjson::dumps(&first);
        std::fs::write(&file, &first_text).unwrap();
        if matches!(late, Late::BeforeRead) {
            // the edit returned before `answer` ran: sequential, the correct order
            std::fs::write(
                &file,
                tks_core::pyjson::dumps(&late_answer(Late::Purpose, &first)),
            )
            .unwrap();
        }
        let f = file.clone();
        let late_c = *late;
        let first_c = first.clone();
        let during = move |_: &std::path::Path| match late_c {
            Late::None | Late::BeforeRead => {}
            Late::SameBytes => std::fs::write(&f, &first_text).unwrap(),
            Late::Reformatted => std::fs::write(&f, reformatted(&first_c)).unwrap(),
            other => std::fs::write(&f, tks_core::pyjson::dumps(&late_answer(other, &first_c))).unwrap(),
        };
        let ans = p
            .answer_with(&[file.to_string_lossy().to_string()], None, &during)
            .unwrap();
        let r = &ans["results"][0];
        let text = format_answer(&ans);
        assert_eq!(
            r.get("changed_after_read").is_some(),
            *want,
            "variant {v} {kind} {late:?}: {r}"
        );
        assert_eq!(
            text.contains("CHANGED_AFTER_READ"),
            *want,
            "variant {v} {late:?}: {text}"
        );
        if *want {
            if r["outcome"] == "accepted" {
                accepted_changed += 1;
            }
            let c = &r["changed_after_read"];
            assert!(c["read_at"].as_str().unwrap().ends_with('Z'), "{c}");
            assert!(text.contains(&file.to_string_lossy().to_string()), "{text}");
        }
    }
    assert!(
        accepted_changed >= 1,
        "at least one changed file was an accepted answer (the stored answer is the earlier one)"
    );

    // near miss: an accepted answer file in the queue directory is deleted by `answer`; no report
    let doc = put(&l1, "mail", 40);
    let mut p = Pull::new(
        &l1,
        "caw-x-3",
        qdir.clone(),
        vec![doc],
        vec![],
        600,
        Some(EXTRACTION_KINDS.iter().map(|s| (*s).to_string()).collect()),
    )
    .unwrap();
    let res = p.next(5).unwrap();
    let wid = res["items"][0]["work_item_id"].as_str().unwrap().to_string();
    let file = p.answer_path(&wid);
    std::fs::write(&file, tks_core::pyjson::dumps(&categorization("mail", 40))).unwrap();
    let ans = p.answer(&[file.to_string_lossy().to_string()], None).unwrap();
    let r = &ans["results"][0];
    assert_eq!(r["outcome"], "accepted", "{r}");
    assert!(!file.exists());
    assert!(r.get("changed_after_read").is_none(), "{r}");
    assert!(!format_answer(&ans).contains("CHANGED_AFTER_READ"));
}
