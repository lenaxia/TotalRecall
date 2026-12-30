//! Class-level regression test of HD-1's store side (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; heads-dates, 12-26):
//! `recall.doc_dates` gives a document the date a search row of it carries (the catalogue's), else its current revision's anchor,
//! else the day its title states. Six source kinds (ticket, mail, meeting summary, chat DM, design doc, KT doc), each stored through
//! `documents.put`, as a corpus file with a dated manifest entry, and as a manifest entry with no date whose title states one (ISO,
//! slashed, US). Near misses: an unknown id and an undated manifest entry whose title states no day are left out (no date is
//! invented); no ids is an error. Growth 0 / 5 / 30 unrelated documents. Invented names, 2029-2031.
#![allow(clippy::unwrap_used, clippy::panic, clippy::too_many_lines)] // class tests: a test fails by panicking

use serde_json::{Value, json};
use std::sync::Arc;
use tks_recall::doc_dates;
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

const KINDS: [(&str, &str); 6] = [
    ("ticket", "Quellbrook ledger rollout stuck in gamma"),
    ("email", "Re: Marrowfen intake plan for the spring"),
    ("meeting-summary", "Meeting summary: Tessaly standup"),
    ("slack", "DM with Orla Vintry: can you look at the Kestrow alarm"),
    ("design", "Saltreed Cache Design"),
    ("design", "KT: Pellucid Rule Engine"),
];

/// `class_every_document_has_a_date_store`: see the module doc.
#[test]
fn class_every_document_has_a_date_store() {
    let mut bad = Vec::new();
    for grow in [0usize, 5, 30] {
        let dir = tempfile::tempdir().unwrap();
        let tks = workspace(dir.path());
        let corpus = tks.with_dispatcher(|d| d.tks.ws.corpus_dir.clone()).unwrap();
        std::fs::create_dir_all(corpus.join("docs")).unwrap();
        let mut manifest = serde_json::Map::new();
        let mut want: Vec<(String, String)> = Vec::new();
        let mut none: Vec<String> = vec!["zz-unknown-20300101".into()];
        for g in 0..grow {
            let id = format!("em-20300610-{g:02}");
            let t = format!(
                "Source: email\nId: {id}\nSubject: Lunch order {g}\nDate: 2030-06-10\n\nThe Zarrow feed.\n"
            );
            tks.call(
                "documents.put",
                &json!({"external_key": id, "text": t, "date": "2030-06-10", "doc_id": id, "fidelity": "RAW_TRANSCRIPT"}),
            )
            .unwrap();
        }
        for (v, (kind, title)) in KINDS.iter().enumerate() {
            let year = 2029 + v % 3;
            let date = format!("{year}-04-1{v}");
            // stored through documents.put
            let id = format!("p{v}-{year}0410");
            let t = format!(
                "Source: {kind}\nId: {id}\nSubject: {title}\nDate: {date}\n\nThe Zarrow feed moved.\n"
            );
            tks.call(
                "documents.put",
                &json!({"external_key": id, "text": t, "date": date, "doc_id": id, "fidelity": "RAW_TRANSCRIPT"}),
            )
            .unwrap();
            want.push((id, date.clone()));
            // a corpus file with a dated manifest entry
            let id = format!("f{v}-{year}0410");
            let t = format!("Source: {kind}\nId: {id}\nSubject: {title}\n\nThe Zarrow feed moved.\n");
            std::fs::write(corpus.join("docs").join(format!("{id}.md")), t).unwrap();
            manifest.insert(
                id.clone(),
                json!({"file": format!("{id}.md"), "type": "RAW_TRANSCRIPT", "date": date}),
            );
            want.push((id, date.clone()));
            // an undated manifest entry whose title states its day
            let (stated, day) = [
                (
                    format!("{title} {year}-05-0{}", 1 + v % 8),
                    format!("{year}-05-0{}", 1 + v % 8),
                ),
                (
                    format!("{title} {year}/05/0{}", 1 + v % 8),
                    format!("{year}-05-0{}", 1 + v % 8),
                ),
                (
                    format!("{title}: 05/0{}/{year}", 1 + v % 8),
                    format!("{year}-05-0{}", 1 + v % 8),
                ),
            ][v % 3]
                .clone();
            let id = format!("t{v}-{year}0410");
            manifest.insert(
                id.clone(),
                json!({"file": format!("{id}.md"), "type": "RAW_TRANSCRIPT", "title": stated}),
            );
            want.push((id, day));
            // near miss: undated, its title states no day
            let id = format!("u{v}-{year}0410");
            manifest.insert(
                id.clone(),
                json!({"file": format!("{id}.md"), "type": "RAW_TRANSCRIPT", "title": format!("{title} issue 20301399")}),
            );
            none.push(id);
        }
        std::fs::write(corpus.join("manifest.json"), Value::Object(manifest).to_string()).unwrap();
        let ids: Vec<&str> = want
            .iter()
            .map(|(i, _)| i.as_str())
            .chain(none.iter().map(String::as_str))
            .collect();
        let r = doc_dates(&tks, &json!({"ids": ids})).unwrap();
        for (id, w) in &want {
            let got = r["dates"][id]["date"].as_str().unwrap_or("");
            if got != w {
                bad.push(format!(
                    "grow {grow}: {id}: {got:?} ({}), want {w:?}",
                    r["dates"][id]["basis"]
                ));
            }
        }
        for id in &none {
            if r["dates"].get(id).is_some() {
                bad.push(format!("grow {grow}: {id} got a date: {}", r["dates"][id]));
            }
        }
        if doc_dates(&tks, &json!({"ids": []})).is_ok() {
            bad.push(format!("grow {grow}: no ids answered"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
