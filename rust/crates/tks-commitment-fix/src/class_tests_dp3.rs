//! Class tests of dup-precision DP-3 / DP-4 (rederive-drift D1 / D4): the commitment fix plan is a fixed point, and a stored
//! correction does not go stale through its own effect.
//! * DP-3: a plan applied leaves nothing to plan. Rule `duplicate` reads only visible rows and skips a word of more than 50 rows, so
//!   hiding copies found by their quote brings other copies (the same text, another quote) into reach; one pass of the rules missed
//!   them and the next plan found them. Generated worlds: copies found by quote x copies only the text finds x mail / ticket / chat
//!   x 0 / 5 / 30 unrelated documents; near-miss: rows that only share the common words are never copies.
//! * DP-4: `commitments apply` inserts or ignores rows and derives their flags again, so a correction whose `set` already holds
//!   (the due a fix wrote) or whose marks the new flags lack was counted as changed and dropped. Table of row states x corrections.
//!   Invented names, years 2029-2031.
#![allow(
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::type_complexity
)] // class tests

use std::path::Path;

use serde_json::{Map, Value, json};
use tks_store::{OpenMode, SqliteStore, Store};
use tks_workspace::Workspace;

use crate::ops;

fn layout(root: &Path) {
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::create_dir_all(root.join("out")).unwrap();
    std::fs::write(root.join("seed.json"), "{}").unwrap();
    std::fs::write(root.join("manifest.json"), "{}").unwrap();
    let wj = json!({"created_at": "2030-01-01T00:00:00Z", "location": {"backend": "sqlite", "path": "tks.db"}, "name": "tks-orrin",
                    "ontology_version": 5, "poc": {"corpus_dir": ".", "out_dir": "out"}, "policies": {}});
    std::fs::write(root.join("workspace.json"), wj.to_string()).unwrap();
}

fn open(root: &Path) -> (Workspace, SqliteStore) {
    let ws = Workspace::open(root, false, None).unwrap();
    let st = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, "2031-01-10T00:00:00Z").unwrap();
    (ws, st)
}

fn add_doc(root: &Path, doc: &str, title: &str, text: &str) {
    std::fs::write(root.join("docs").join(format!("{doc}.md")), text).unwrap();
    let p = root.join("manifest.json");
    let mut m: Map<String, Value> = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    m.insert(
        doc.into(),
        json!({"file": format!("{doc}.md"), "date": "2030-05-03", "title": title}),
    );
    std::fs::write(&p, Value::Object(m).to_string()).unwrap();
}

#[allow(clippy::too_many_arguments)]
fn add_row(
    st: &SqliteStore,
    rid: &str,
    kind: &str,
    doc: &str,
    text: &str,
    quote: &str,
    observed: &str,
    flags: Option<&str>,
) {
    st.execute(
        "INSERT INTO commitments (rec_id, kind, text, status, source_doc, observed_at, quote, extractor_ver, flags) \
         VALUES (?,?,?,?,?,?,?,?,?)",
        &[
            json!(rid),
            json!(kind),
            json!(text),
            json!(if kind == "event" { "done" } else { "open" }),
            json!(doc),
            json!(observed),
            json!(quote),
            json!("t"),
            json!(flags),
        ],
    )
    .unwrap();
}

fn col(st: &SqliteStore, rid: &str, c: &str) -> Value {
    st.query(
        &format!("SELECT {c} FROM commitments WHERE rec_id=?"),
        &[json!(rid)],
    )
    .unwrap()
    .remove(0)
    .get(c)
    .cloned()
    .unwrap_or(Value::Null)
}

/// An invented word of its own for item `i`, slot `j` (letters only: no digit, no capital, so no row names a specific).
fn word(i: usize, j: usize) -> String {
    const SYL: [&str; 12] = [
        "bra", "cel", "dor", "fen", "gil", "hux", "jor", "kel", "lum", "mav", "nor", "pel",
    ];
    format!(
        "{}{}{}",
        SYL[i % 12],
        SYL[(i / 12 + j * 5) % 12],
        SYL[(j + 3) % 12]
    )
}

fn body(form: usize, i: usize, line: &str) -> (String, String) {
    match form {
        0 => (
            format!("Orrin note {i}"),
            format!(
                "Source: email\nSubject: Orrin note {i}\nFrom: orrin-informer\nDate: 2030-05-03\n\n{line}\n"
            ),
        ),
        1 => (
            format!("Orrin task {i}"),
            format!(
                "Source: ticket\nId: 5d0{i:03}e1f-0000-4000-8000-000000000000\nSubject: Orrin task {i}\nDate: 2030-05-03\n\n{line}\n"
            ),
        ),
        _ => (
            format!("#orrin-{i}: conversation"),
            format!(
                "Source: slack\nSubject: #orrin-{i}: conversation\nDate: 2030-05-03\n\n--- ymarr @ 2030-05-03T10:00:00Z\n{line}\n"
            ),
        ),
    }
}

/// `by_quote` pairs whose copies share a quote, `by_text` pairs that share only their text, `near` rows that share only the
/// common words: after one plan and apply, a second plan plans nothing, and every copy is hidden.
fn fixed_point(form: usize, kind: &str, by_quote: usize, by_text: usize, near: usize, grow: usize) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("tks-orrin");
    layout(&root);
    let n_docs = 2 * (by_quote + by_text) + near + 2;
    for i in 0..n_docs {
        let (t, b) = body(form, i, "The ferroline handover notes are below.");
        add_doc(&root, &format!("d{i}"), &t, &b);
    }
    for j in 0..grow {
        add_doc(
            &root,
            &format!("x{j}"),
            &format!("Kettle rota {j}"),
            &format!("Subject: Kettle rota {j}\n\nThe kettle needs descaling.\n"),
        );
    }
    let (ws, st) = open(&root);
    let text = |i: usize| {
        format!(
            "Ferroline handover {} {} {} {}.",
            word(i, 0),
            word(i, 1),
            word(i, 2),
            word(i, 3)
        )
    };
    let mut copies: Vec<String> = Vec::new();
    let mut k = 0usize;
    for i in 0..by_quote + by_text {
        for c in 0..2 {
            let quote = if i < by_quote {
                format!("The ferroline handover for {} is written up below.", word(i, 4))
            } else {
                format!("Copy {c}: the ferroline handover for {} is below.", word(i, 5))
            };
            let rid = format!("r{i}c{c}");
            add_row(
                &st,
                &rid,
                kind,
                &format!("d{k}"),
                &text(i),
                &quote,
                &format!("2030-05-{:02}T00:00:00Z", 1 + c),
                None,
            );
            if c == 0 {
                copies.push(rid);
            }
            k += 1;
        }
    }
    let mut own: Vec<String> = Vec::new();
    for j in 0..near {
        let rid = format!("n{j}");
        add_row(
            &st,
            &rid,
            kind,
            &format!("d{k}"),
            &text(1000 + j),
            &format!("A ferroline note of its own, {}.", word(j, 6)),
            "2030-05-01T00:00:00Z",
            None,
        );
        own.push(rid);
        k += 1;
    }
    let day = chrono::NaiveDate::from_ymd_opt(2030, 5, 20);
    let rules = ["duplicate", "template"];
    let name = format!("form {form} {kind} q{by_quote} t{by_text} n{near} +{grow}");
    let plan = ops::plan(&st, &ws, &rules, None, day).unwrap();
    ops::apply(&st, &ws, &plan, &ws.out_dir.join("undo-1.json"), false).unwrap();
    for r in &copies {
        assert!(
            col(&st, r, "flags").as_str().unwrap_or("").contains("duplicate"),
            "{name}: {r} shown"
        );
    }
    for r in &own {
        assert!(
            !col(&st, r, "flags").as_str().unwrap_or("").contains("duplicate"),
            "{name}: {r} hidden"
        );
    }
    let again = ops::plan(&st, &ws, &rules, None, day).unwrap();
    assert_eq!(
        again["corrections"],
        json!({}),
        "{name}: a second plan plans more"
    );
}

#[test]
fn class_dp_fix_plan_is_a_fixed_point() {
    for form in 0..3 {
        for kind in ["action", "event", "milestone"] {
            // 30 copies found by quote take the common words over 50 rows; the copies only the text finds come into reach once
            // they are hidden
            for (q, t, n) in [(28, 3, 0), (28, 1, 4), (36, 3, 2), (26, 2, 0)] {
                for grow in [0, 5, 30] {
                    fixed_point(form, kind, q, t, n, grow);
                }
            }
        }
    }
    // a world under the cut from the start: one plan finds everything (the plan stays what one pass gave)
    for grow in [0, 30] {
        fixed_point(1, "action", 3, 3, 3, grow);
    }
}

#[test]
fn class_dp_correction_survives_its_own_effect() {
    // (variant, row now: due, flags; correction: set, old; want: due, flags, reapplied, changed)
    let cases: Vec<(
        &str,
        Option<&str>,
        Option<&str>,
        Value,
        Value,
        Option<&str>,
        Option<&str>,
        usize,
        usize,
    )> = vec![
        (
            "the due the fix wrote stays, its mark is gone: the mark comes back",
            Some("2030-06-14"),
            None,
            json!({"due": "2030-06-14", "flags": "fix_due"}),
            json!({"due": null, "flags": null}),
            Some("2030-06-14"),
            Some("fix_due"),
            1,
            0,
        ),
        (
            "the same with record flags derived again",
            Some("2030-06-14"),
            Some("owner_unverified"),
            json!({"due": "2030-06-14", "flags": "due_period,fix_due"}),
            json!({"due": null, "flags": "due_period"}),
            Some("2030-06-14"),
            Some("owner_unverified,fix_due"),
            1,
            0,
        ),
        (
            "a duplicate mark lost when the flags were derived again",
            None,
            Some("owner_composite"),
            json!({"flags": "owner_composite,duplicate"}),
            json!({"flags": "owner_composite"}),
            None,
            Some("owner_composite,duplicate"),
            1,
            0,
        ),
        (
            "a flag the correction removed is derived again: removed again",
            None,
            Some("due_resolved_postpass,owner_unverified"),
            json!({"flags": "owner_unverified"}),
            json!({"flags": "due_resolved_postpass,owner_unverified"}),
            None,
            Some("owner_unverified"),
            1,
            0,
        ),
        (
            "the row still at old: the whole correction",
            None,
            None,
            json!({"due": "2030-07-01", "flags": "fix_due"}),
            json!({"due": null, "flags": null}),
            Some("2030-07-01"),
            Some("fix_due"),
            1,
            0,
        ),
        (
            "already applied: nothing to do",
            Some("2030-07-01"),
            Some("fix_due"),
            json!({"due": "2030-07-01", "flags": "fix_due"}),
            json!({"due": null, "flags": null}),
            Some("2030-07-01"),
            Some("fix_due"),
            0,
            0,
        ),
        (
            "near-miss: the due moved to a third day since: the correction is left",
            Some("2030-08-09"),
            None,
            json!({"due": "2030-07-01", "flags": "fix_due"}),
            json!({"due": null, "flags": null}),
            Some("2030-08-09"),
            None,
            0,
            1,
        ),
        (
            "near-miss: a record flag the correction did not set is not added back",
            None,
            None,
            json!({"flags": "owner_unverified,duplicate"}),
            json!({"flags": "owner_unverified"}),
            None,
            Some("duplicate"),
            1,
            0,
        ),
    ];
    for (name, due, flags, set, old, want_due, want_flags, re, ch) in cases {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("tks-orrin");
        layout(&root);
        let (ws, st) = open(&root);
        add_row(
            &st,
            "c1",
            "action",
            "d0",
            "Book the Saltreed review room.",
            "Please book the Saltreed review room.",
            "2030-06-01T00:00:00Z",
            flags,
        );
        st.execute("UPDATE commitments SET due=? WHERE rec_id='c1'", &[json!(due)])
            .unwrap();
        let e = json!({"rec_id": "c1", "doc": "d0", "rules": ["due"], "set": set, "old": old, "evidence": [], "source": "rule"});
        std::fs::create_dir_all(ws.corpus_out()).unwrap();
        std::fs::write(
            ws.corpus_out().join(crate::SIDECAR),
            json!({"version": crate::VERSION, "corrections": {"c1": e}}).to_string(),
        )
        .unwrap();
        let (r, c, _) = tks_engine::commitments::reapply_corrections(&st, &ws.corpus_out()).unwrap();
        assert_eq!((r, c), (re, ch), "{name}");
        assert_eq!(col(&st, "c1", "due"), json!(want_due), "{name}");
        assert_eq!(col(&st, "c1", "flags"), json!(want_flags), "{name}");
    }
}
