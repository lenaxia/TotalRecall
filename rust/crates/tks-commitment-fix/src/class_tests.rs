//! Class-level regression tests (rust-port-common "CLASS-LEVEL REGRESSION TESTS") for the stored-row fix rules: template text
//! (RX-2), the anchored-day repair (RX-1) and the thread repairs (RX-13). Generated documents and rows, invented names, years
//! 2029-2031, near-misses, and a corpus-growth variant for the template rule.
#![allow(
    clippy::format_push_string,
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::needless_pass_by_value,
    clippy::similar_names,
    clippy::items_after_statements,
    clippy::many_single_char_names,
    clippy::type_complexity,
    clippy::needless_range_loop,
    clippy::assert_is_empty,
    clippy::format_collect,
    clippy::single_match_else
)] // class tests: a test fails by panicking; tables and generated text

use std::collections::BTreeSet;

use chrono::{Datelike, Duration, NaiveDate, Weekday};
use serde_json::{Value, json};
use tks_store::{OpenMode, Row, SqliteStore};
use tks_workspace::Workspace;

use crate::rules::{DocCtx, rule_due, rule_thread};
use crate::template::{DocText, rule_template};

fn row(v: &Value) -> Row {
    v.as_object().unwrap().clone()
}

fn key(d: &str) -> String {
    d.trim_end_matches(".md").to_string()
}

const BOILERPLATE: [&str; 6] = [
    "Once your fix is ready, submit it for verification through the portal",
    "Please complete the quarterly access review survey before the window closes",
    "Reply to this message if you believe this notice was sent in error",
    "All owners must confirm their service inventory entries are accurate",
    "Remember to attach the rollback plan to every change request you file",
    "Kindly acknowledge receipt of this notice by replying to the sender",
];

/// `n` documents spread over `threads` thread titles, each carrying `line` (its surface varied: case, punctuation, a URL) beside an
/// ask of its own; document kinds rotate (ticket, mail, meeting, design).
fn corpus(line: &str, n: usize, threads: usize) -> Vec<DocText> {
    let titles = [
        "Re: Corvid importer lag {}",
        "FW: Halvard access review {}",
        "Tamsin sync {}",
        "Design: storage tier {}",
        "RE: Fwd: Quota bump {}",
    ];
    (0..n)
        .map(|i| {
            let t = i % threads;
            let title = titles[t % titles.len()].replace("{}", &format!("{t}"));
            let surface = match i % 3 {
                0 => format!("{line}."),
                1 => format!("{} (https://example.invalid/r/{i}).", line.to_uppercase()),
                _ => format!("- {}!", line.replace(',', "")),
            };
            DocText {
                doc: format!("d{i}"),
                title,
                text: format!(
                    "Subject: x\n\nThe probe {i} reads high.\n{surface}\nReplace probe {i} by Friday.\n"
                ),
            }
        })
        .collect()
}

fn rows_for(line: &str, docs: usize) -> Vec<Row> {
    let mut v = Vec::new();
    for i in 0..docs {
        let kind = ["action", "blocker", "milestone"][i % 3];
        v.push(row(
            &json!({"rec_id": format!("t{i}"), "source_doc": format!("d{i}.md"), "kind": kind,
                           "status": "open", "quote": line, "flags": null}),
        ));
        v.push(row(&json!({"rec_id": format!("own{i}"), "source_doc": format!("d{i}.md"), "kind": "action", "status": "open",
                           "quote": format!("Replace probe {i} by Friday."), "flags": null})));
    }
    v
}

/// RX-2: a line repeated in at least 5 documents of at least 4 threads (case, punctuation and URLs folded, 6+ words, no digit) is
/// template text: an open item quoting it is flagged `template`, and hidden beside its document's own ask; the document's own ask is
/// never flagged. Every boilerplate wording, title shape and document count at and above the threshold.
#[test]
fn class_template_lines_are_flagged_and_own_asks_never() {
    for line in BOILERPLATE {
        for (n, threads) in [(5, 4), (6, 5), (9, 4), (12, 6)] {
            let docs = corpus(line, n, threads);
            let rows = rows_for(line, n);
            let got = rule_template(&docs, &rows, &BTreeSet::new(), &key);
            let flagged: BTreeSet<&str> = got.iter().map(|(id, _)| id.as_str()).collect();
            let want: BTreeSet<String> = (0..n).map(|i| format!("t{i}")).collect();
            assert_eq!(
                flagged,
                want.iter().map(String::as_str).collect(),
                "{line:?} in {n} docs / {threads} threads"
            );
            for (_, c) in &got {
                assert_eq!(c.hide, Some("noise"), "beside the document's own ask: hidden");
                assert!(c.set["flags"].as_str().is_some_and(|f| f.contains("template")));
            }
        }
        // the only open item of its document: flagged, still visible
        let docs = corpus(line, 6, 5);
        let only = vec![row(
            &json!({"rec_id": "t0", "source_doc": "d0.md", "kind": "action", "status": "open", "quote": line, "flags": null}),
        )];
        let got = rule_template(&docs, &only, &BTreeSet::new(), &key);
        assert_eq!((got.len(), got[0].1.hide), (1, None), "{line:?}");
    }
}

/// RX-2 near-misses: below the thresholds (4 documents, or 3 threads), a short line, a line naming something specific (a digit),
/// a done item, or a row that stands for hidden copies of itself (a canonical duplicate) is not template text.
#[test]
fn class_template_near_misses_are_left_alone() {
    for line in BOILERPLATE {
        for (n, threads) in [(4, 4), (5, 3), (8, 2), (3, 3)] {
            let got = rule_template(
                &corpus(line, n, threads),
                &rows_for(line, n),
                &BTreeSet::new(),
                &key,
            );
            assert!(
                got.is_empty(),
                "{line:?} in {n} docs / {threads} threads: {got:?}"
            );
        }
        let docs = corpus(line, 6, 6);
        let done = vec![row(
            &json!({"rec_id": "t0", "source_doc": "d0.md", "kind": "action", "status": "done", "quote": line, "flags": null}),
        )];
        assert!(
            rule_template(&docs, &done, &BTreeSet::new(), &key).is_empty(),
            "done: {line:?}"
        );
        let canon: BTreeSet<String> = ["t0".to_string()].into();
        assert!(
            rule_template(&docs, &rows_for(line, 1), &canon, &key)
                .iter()
                .all(|(id, _)| id != "t0"),
            "canonical"
        );
    }
    let short = "Please reply to the sender";
    assert!(rule_template(&corpus(short, 8, 6), &rows_for(short, 8), &BTreeSet::new(), &key).is_empty());
    let digit = "Please complete the 2030 access review survey before the window closes";
    assert!(rule_template(&corpus(digit, 8, 6), &rows_for(digit, 8), &BTreeSet::new(), &key).is_empty());
}

/// RX-2 corpus growth: at 4 documents nothing is template; adding a fifth in a fourth thread flags the line; adding many unrelated
/// documents (other text) changes neither the flags nor the documents' own asks.
#[test]
fn class_template_flags_hold_as_the_corpus_grows() {
    let line = BOILERPLATE[2];
    let base = corpus(line, 4, 4);
    assert!(rule_template(&base, &rows_for(line, 4), &BTreeSet::new(), &key).is_empty());
    let five = corpus(line, 5, 4);
    let flagged = |docs: &[DocText]| {
        let mut f: Vec<String> = rule_template(docs, &rows_for(line, 5), &BTreeSet::new(), &key)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        f.sort();
        f
    };
    let want = flagged(&five);
    assert_eq!(want.len(), 5);
    for extra in [10, 40, 120] {
        let mut docs = five.clone();
        for j in 0..extra {
            docs.push(DocText {
                doc: format!("x{j}"),
                title: format!("Unrelated thread {j}"),
                text: format!(
                    "Subject: y\n\nThe heater {j} cycles twice an hour.\nOrder spare heater {j} parts.\n"
                ),
            });
        }
        assert_eq!(flagged(&docs), want, "after {extra} unrelated documents");
    }
}

fn temp_ws() -> (tempfile::TempDir, Workspace, SqliteStore) {
    let dir = tempfile::tempdir().unwrap();
    let c = dir.path().join("corpus");
    std::fs::create_dir_all(c.join("docs")).unwrap();
    std::fs::write(c.join("seed.json"), "{}").unwrap();
    std::fs::write(c.join("manifest.json"), "{}").unwrap();
    let ws = Workspace::at(
        dir.path().join("t.db"),
        &c,
        Some(dir.path().to_path_buf()),
        Some("corpus"),
    );
    let st = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, "2030-01-01T00:00:00Z").unwrap();
    (dir, ws, st)
}

fn labor_day(y: i32) -> NaiveDate {
    NaiveDate::from_weekday_of_month_opt(y, 9, Weekday::Mon, 1).unwrap()
}

fn coming(from: NaiveDate, wd: Weekday) -> NaiveDate {
    let mut d = from + Duration::days(1);
    while d.weekday() != wd {
        d += Duration::days(1);
    }
    d
}

/// RX-1 on stored rows: a row whose post-pass day came from the bare weekday of a longer anchored phrase (stored `raw` `Friday`,
/// the row's `due_raw` `the Friday after Labor Day`) gets the anchored day; written in a ticket message, a mail or a design note,
/// three years. A row already on that day, a row without the post-pass flag, or a plain weekday phrase is not changed by RX-1.
#[test]
fn class_a_stored_bare_weekday_of_an_anchored_phrase_is_repaired() {
    let (_d, ws, st) = temp_ws();
    for y in [2029, 2030, 2031] {
        let written = NaiveDate::from_ymd_opt(y, 8, 20).unwrap();
        let ld = labor_day(y);
        for (wname, wd) in [
            ("Friday", Weekday::Fri),
            ("Tuesday", Weekday::Tue),
            ("Thursday", Weekday::Thu),
        ] {
            let phrase = format!("the {wname} after Labor Day");
            let want = coming(ld, wd).to_string();
            let wrong = coming(written, wd).to_string();
            let quote = format!("Ivo Brandt will send the vendor list by {phrase}.");
            for text in [
                format!(
                    "Source: ticket\nSubject: Vendor list\nDate: {written}\n\nx\n\n--- quella @ {written}T09:00:00Z (reply)\n{quote}\n"
                ),
                format!(
                    "Subject: RE: vendor list\n\n--- Pell, Ansa <ansa@example.net> @ {written}T10:00:00Z\nHi, {quote}\n"
                ),
                format!("# Design: vendor intake\n\n## Plan\n\n{quote}\n"),
            ] {
                let meta = json!({"date": written.to_string(), "file": "d.md"});
                let ctx = DocCtx::new(&ws, &st, "d", meta, text);
                let basis = json!({"raw": wname, "basis": "relative:weekday", "iso": wrong}).to_string();
                let mk = |id: &str, due: &str, flags: &str, due_raw: &str| {
                    row(
                        &json!({"rec_id": id, "kind": "action", "quote": quote, "text": "send the vendor list", "status": "open", "due": due,
                                "due_raw": due_raw, "due_basis": basis, "flags": flags, "owner_surface": "Ivo Brandt"}),
                    )
                };
                let rows = vec![
                    mk("wrong", &wrong, "due_resolved_postpass", &phrase),
                    mk("right", &want, "due_resolved_postpass", &phrase),
                    mk("noflag", &wrong, "", &phrase),
                    mk("plain", &wrong, "due_resolved_postpass", wname),
                ];
                let got = rule_due(&ctx, &rows).unwrap();
                let by: std::collections::HashMap<&str, &crate::rules::Change> =
                    got.iter().map(|(id, c)| (id.as_str(), c)).collect();
                let c = by
                    .get("wrong")
                    .unwrap_or_else(|| panic!("{phrase} written {written}: no repair in {got:?}"));
                assert_eq!(c.set["due"], json!(want), "{phrase} written {written}");
                for id in ["right", "noflag", "plain"] {
                    assert!(
                        by.get(id).is_none_or(|c| !c.evidence.contains("RX-1")),
                        "{id}: {:?}",
                        by.get(id)
                    );
                }
            }
        }
    }
}

/// RX-13 on stored rows: through the fix rule the same repairs hold for every row shape: a done row whose quote only states a
/// condition for later is hedged, an owner text that is the reader's configured role becomes the reader; other rows are untouched.
#[test]
fn class_thread_repairs_apply_to_stored_rows() {
    let (_d, ws, st) = temp_ws();
    let names = |s: &str| matches!(s.to_lowercase().as_str(), "nell" | "nell fisk");
    let mentioned = |t: &str| t.contains("Nell");
    let reader = tks_threads::Reader {
        names: &names,
        mentioned_in: &mentioned,
        roles: vec!["manager".into()],
        display: "Nell Fisk".into(),
    };
    let text = "--- ivo @ 2030-02-02T10:00:00Z (correspondence)\nThanks Nell for covering.\nThis will be closed once the fix ships.\n";
    let ctx = DocCtx::new(&ws, &st, "d", json!({"date": "2030-02-03"}), text.to_string());
    let mk = |id: &str, kind: &str, status: &str, quote: &str, owner: &str| {
        row(
            &json!({"rec_id": id, "kind": kind, "status": status, "quote": quote, "text": "The team found it resolved", "owner_surface": owner, "flags": null}),
        )
    };
    let rows = vec![
        mk(
            "c1",
            "action",
            "done",
            "This will be closed once the fix ships",
            "Ivo",
        ),
        mk("c2", "event", "done", "It is ready if the load comes back", "Ivo"),
        mk(
            "c3",
            "milestone",
            "done",
            "we are all set for when the traffic is increased again",
            "Ivo",
        ),
        mk("r1", "action", "open", "set up the call", "interim manager"),
        mk("r2", "action", "open", "set up the call", "acting manager"),
        mk("r3", "action", "open", "set up the call", "manager"),
        mk(
            "n1",
            "decision",
            "done",
            "This will be closed once the fix ships",
            "Ivo",
        ),
        mk(
            "n2",
            "action",
            "done",
            "We fixed it once the config was changed",
            "Ivo",
        ),
        mk("n3", "action", "open", "set up the call", "managers"),
        mk("n4", "action", "open", "set up the call", "engineering lead"),
    ];
    let got = rule_thread(&ctx, &rows, Some((&reader, "nell-fisk")));
    let by: std::collections::HashMap<&str, &crate::rules::Change> =
        got.iter().map(|(id, c)| (id.as_str(), c)).collect();
    for id in ["c1", "c2", "c3"] {
        assert_eq!(by[id].set["status"], "hedged", "{id}");
    }
    for id in ["r1", "r2", "r3"] {
        assert_eq!(
            (
                by[id].set["owner_surface"].clone(),
                by[id].set["owner_entity_id"].clone()
            ),
            (json!("Nell Fisk"), json!("nell-fisk")),
            "{id}"
        );
    }
    for id in ["n1", "n2", "n3", "n4"] {
        assert!(!by.contains_key(id), "{id}: {:?}", by.get(id));
    }
}
