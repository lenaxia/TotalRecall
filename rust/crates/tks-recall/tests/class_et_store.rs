//! Class-level regression test of ET-1's store side (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; empty-titles, 12-26):
//! `recall.doc_titles` answers every document's title the way the document catalogue gives a search row its `doc_title`: the
//! file's `Subject:` / `Title:` header, its first Markdown heading or its first line; a document with no file, its manifest title,
//! else the head of its current revision's text. Six source kinds (ticket, mail, meeting summary, chat DM, design doc, KT doc),
//! each with a `Subject:` line, a `Title:` line, a heading only, or a first line only; stored through `documents.put` and as a
//! corpus file with a manifest entry with and without a title, and as a manifest entry with a title and no file. Near misses: an unknown id is left out (no title is invented), no
//! ids is an error. Growth 0 / 5 / 30 unrelated documents. Invented names, 2029-2031.
#![allow(clippy::unwrap_used, clippy::panic, clippy::too_many_lines)] // class tests: a test fails by panicking

use serde_json::{Value, json};
use std::sync::Arc;
use tks_recall::doc_titles;
use tks_sdk::{Api, CreateOptions, OpenOptions, Tks};
use tks_workspace::SettableClock;

fn workspace(dir: &std::path::Path) -> Tks {
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_930_000_000))),
        require_keys: false,
        ..OpenOptions::default()
    };
    Tks::create(dir.join("ws"), &CreateOptions::default(), &opts).unwrap()
}

/// (source kind, a subject line of that kind)
const KINDS: [(&str, &str); 6] = [
    ("ticket", "Quellbrook ledger rollout stuck in gamma"),
    ("email", "Re: Marrowfen intake plan for the spring"),
    ("meeting-summary", "Meeting summary: Tessaly standup"),
    (
        "slack",
        "DM with Orla Vintry: can you look at the Kestrow alarm ...",
    ),
    ("design", "Saltreed Cache Design"),
    ("design", "KT: Pellucid Rule Engine"),
];

/// The text of a document whose title is `title`, said the `form` way, and the title the catalogue reads from it.
fn text(kind: &str, id: &str, date: &str, title: &str, form: usize) -> (String, String) {
    let head = format!("Source: {kind}\nId: {id}\n");
    match form {
        0 => (
            format!("{head}Subject: {title}\nDate: {date}\n\nThe Zarrow feed moved.\n"),
            title.to_string(),
        ),
        1 => (
            format!("{head}Title: {title}\nDate: {date}\n\nThe Zarrow feed moved.\n"),
            title.to_string(),
        ),
        2 => (
            format!("{head}Date: {date}\n\n# {title}\n\nThe Zarrow feed moved.\n"),
            title.to_string(),
        ),
        _ => (
            format!("{head}Date: {date}\n\n{title} and the Zarrow feed moved.\n"),
            format!("{title} and the Zarrow feed moved."),
        ),
    }
}

/// `class_every_document_has_a_title_store`: see the module doc.
#[test]
fn class_every_document_has_a_title_store() {
    let mut bad = Vec::new();
    for grow in [0usize, 5, 30] {
        let dir = tempfile::tempdir().unwrap();
        let tks = workspace(dir.path());
        let corpus = tks.with_dispatcher(|d| d.tks.ws.corpus_dir.clone()).unwrap();
        std::fs::create_dir_all(corpus.join("docs")).unwrap();
        let mut manifest = serde_json::Map::new();
        let mut want: Vec<(String, String)> = Vec::new();
        for g in 0..grow {
            let id = format!("em-20300610-{g:02}");
            let (t, _) = text("email", &id, "2030-06-10", &format!("Lunch order {g}"), 0);
            tks.call(
                "documents.put",
                &json!({"external_key": id, "text": t, "date": "2030-06-10", "doc_id": id,
                                               "fidelity": "RAW_TRANSCRIPT"}),
            )
            .unwrap();
        }
        for (v, (kind, title)) in KINDS.iter().enumerate() {
            let year = 2029 + v % 3;
            let date = format!("{year}-04-1{v}");
            for form in 0..4 {
                // stored through documents.put (no corpus file: the head of the revision's text)
                let id = format!("p{v}{form}-{year}0410");
                let (t, w) = text(kind, &id, &date, title, form);
                tks.call(
                    "documents.put",
                    &json!({"external_key": id, "text": t, "date": date, "doc_id": id,
                                                   "fidelity": "RAW_TRANSCRIPT"}),
                )
                .unwrap();
                want.push((id, w));
                // a corpus file and a manifest entry without a title (the live case: `documents.get` gives none)
                let id = format!("f{v}{form}-{year}0410");
                let (t, w) = text(kind, &id, &date, title, form);
                std::fs::write(corpus.join("docs").join(format!("{id}.md")), t).unwrap();
                manifest.insert(
                    id.clone(),
                    json!({"file": format!("{id}.md"), "type": "RAW_TRANSCRIPT", "date": date}),
                );
                want.push((id, w));
                // the same with a manifest title: the file's title, as every search row's `doc_title`
                let id = format!("m{v}{form}-{year}0410");
                let (t, w) = text(kind, &id, &date, title, form);
                std::fs::write(corpus.join("docs").join(format!("{id}.md")), t).unwrap();
                manifest.insert(
                    id.clone(),
                    json!({"file": format!("{id}.md"), "type": "RAW_TRANSCRIPT", "date": date,
                                                   "title": format!("{title} (manifest)")}),
                );
                want.push((id, w));
                // a manifest title and no file: the manifest title
                let id = format!("n{v}{form}-{year}0410");
                manifest.insert(
                    id.clone(),
                    json!({"file": format!("{id}.md"), "type": "RAW_TRANSCRIPT", "date": date,
                                                   "title": format!("{title} (manifest)")}),
                );
                want.push((id, format!("{title} (manifest)")));
            }
        }
        std::fs::write(corpus.join("manifest.json"), Value::Object(manifest).to_string()).unwrap();
        let ids: Vec<&str> = want
            .iter()
            .map(|(i, _)| i.as_str())
            .chain(["zz-unknown-20300101"])
            .collect();
        let r = doc_titles(&tks, &json!({"ids": ids})).unwrap();
        for (id, w) in &want {
            let got = r["titles"][id].as_str().unwrap_or("");
            if got != w {
                bad.push(format!("grow {grow}: {id}: {got:?}, want {w:?}"));
            }
        }
        if r["titles"].get("zz-unknown-20300101").is_some() {
            bad.push(format!("grow {grow}: an unknown document got a title"));
        }
        if doc_titles(&tks, &json!({"ids": []})).is_ok() {
            bad.push(format!("grow {grow}: no ids answered"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
