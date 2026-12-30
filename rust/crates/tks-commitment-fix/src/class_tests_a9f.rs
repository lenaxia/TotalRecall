//! Class test of a9-fix A9F-4 (blind audit #9 W9-40 / W9-56 are DEV): an event that its own document reports by a broadcast line (a
//! bot's status line, an SLA notice: a line repeated verbatim in many documents of different threads) is that document's own event.
//! Rule `duplicate` no longer merges two such rows of two different subjects (tickets by their `Id:`, other documents by thread), and
//! a plan shows again a row an earlier run hid that way (`duplicate_split`); the plan converges. Generated workspaces, documents and
//! rows; invented names, years 2029-2031; near-misses; corpus growth (0 / 30 unrelated documents).
#![allow(
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::items_after_statements,
    clippy::type_complexity
)] // class tests: a test fails by panicking; tables and generated text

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

fn add_doc(root: &Path, doc: &str, date: &str, title: &str, text: &str) {
    std::fs::write(root.join("docs").join(format!("{doc}.md")), text).unwrap();
    let p = root.join("manifest.json");
    let mut m: Map<String, Value> = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    m.insert(
        doc.into(),
        json!({"file": format!("{doc}.md"), "date": date, "title": title}),
    );
    std::fs::write(&p, Value::Object(m).to_string()).unwrap();
}

fn add_row(st: &SqliteStore, rid: &str, kind: &str, doc: &str, text: &str, quote: &str, observed: &str) {
    st.execute(
        "INSERT INTO commitments (rec_id, kind, text, owner_surface, status, source_doc, observed_at, quote, extractor_ver) \
         VALUES (?,?,?,?,?,?,?,?,?)",
        &[
            json!(rid),
            json!(kind),
            json!(text),
            json!("orrin-autoops"),
            json!(if kind == "event" { "done" } else { "open" }),
            json!(doc),
            json!(observed),
            json!(quote),
            json!("t"),
        ],
    )
    .unwrap();
}

fn flags(st: &SqliteStore, rid: &str) -> String {
    st.query("SELECT flags FROM commitments WHERE rec_id=?", &[json!(rid)])
        .unwrap()
        .remove(0)
        .get("flags")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// A ticket of its own subject, with a worklog line of a bot.
fn ticket(id: &str, title: &str, line: &str) -> String {
    ticket_by(id, title, line, "orrin-autoops")
}

/// A ticket with a worklog line written by `author`.
fn ticket_by(id: &str, title: &str, line: &str, author: &str) -> String {
    format!(
        "Source: ticket\nId: {id}\nSubject: {title}\nFrom: orrin-informer (requester: orrin-informer)\nDate: 2030-04-0{}\n\n\
         Please build the {title} task.\n\n--- {author} @ 2030-04-03T10:00:00Z (worklog)\n{line}\n",
        1 + id.len() % 8
    )
}

/// (variant, line, documents (doc, title, text), rows (rec, kind, doc, text), rows that must stay visible, rows that must be hidden)
type Case = (
    &'static str,
    &'static str,
    Vec<(String, String, String)>,
    Vec<(String, &'static str, String)>,
    Vec<String>,
    Vec<String>,
);

fn run(case: &Case, grow: usize) {
    let (name, line, docs, rows, shown, hidden) = case;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("tks-orrin");
    layout(&root);
    for (d, t, x) in docs {
        add_doc(&root, d, "2030-04-03", t, x);
    }
    for j in 0..grow {
        add_doc(
            &root,
            &format!("x{j}"),
            "2030-04-02",
            &format!("Kettle rota {j}"),
            &format!("Subject: Kettle rota {j}\n\nThe kettle {j} needs descaling.\n"),
        );
    }
    {
        let (_ws, st) = open(&root);
        st.add_entity("ymarr", "Person", "Ysolde Marr", &["Marr, Ysolde".to_string()])
            .unwrap();
        for (i, (rid, kind, doc)) in rows.iter().enumerate() {
            let text = "The orrin triage bot could not handle the item and stopped after three failed tries.";
            add_row(
                &st,
                rid,
                kind,
                doc,
                text,
                line,
                &format!("2030-04-{}T00:00:00Z", 10 + i),
            );
        }
    }
    let (ws, st) = open(&root);
    let plan = ops::plan(
        &st,
        &ws,
        &["duplicate"],
        None,
        chrono::NaiveDate::from_ymd_opt(2030, 4, 9),
    )
    .unwrap();
    ops::apply(&st, &ws, &plan, &ws.out_dir.join("undo-1.json"), false).unwrap();
    for r in shown {
        assert!(
            !flags(&st, r).contains("duplicate"),
            "{name} (+{grow}): {r} hidden: {plan}"
        );
    }
    for r in hidden {
        assert!(
            flags(&st, r).contains("duplicate"),
            "{name} (+{grow}): {r} shown: {plan}"
        );
    }
    // converges
    let again = ops::plan(
        &st,
        &ws,
        &["duplicate"],
        None,
        chrono::NaiveDate::from_ymd_opt(2030, 4, 9),
    )
    .unwrap();
    assert_eq!(again["corrections"], json!({}), "{name} (+{grow}): not converged");
}

#[test]
fn class_a9f_broadcast_event_is_its_own_documents() {
    let bot =
        "[orrin-ops] Halting after 3 failed runs in a row; next retry in roughly 24h, or trigger it by hand.";
    let sla = "Team Queue [orrin-appsec](https://tickets.example.invalid/rg/orrin-appsec) failed the Initial Reply SLA. Queues can adjust their SLA targets.";
    let human = "The defect that caused the missing Quillon updates is fixed, so stale rows will not recur after the cleanup.";
    let titles = [
        "Build QAD9 tracking",
        "Build QAD7 tracking",
        "Finding: orphaned host group",
        "Finding: orphaned host group",
        "Finding: open API",
        "Portal link replacement",
    ];
    let tickets = |line: &str, n: usize| -> Vec<(String, String, String)> {
        (0..n)
            .map(|i| {
                let id = format!("7f0{i}a1b2-0000-4000-8000-00000000000{i}");
                (
                    format!("tk-{i}"),
                    titles[i % titles.len()].to_string(),
                    ticket(&id, titles[i % titles.len()], line),
                )
            })
            .collect()
    };
    let ev = |i: usize| (format!("e{i}"), "event", format!("tk-{i}"));
    let ids = |r: std::ops::Range<usize>| r.map(|i| format!("e{i}")).collect::<Vec<_>>();
    let mut cases: Vec<Case> = vec![
        // a bot status line on 6 tickets: 6 events
        (
            "bot status line",
            bot,
            tickets(bot, 6),
            (0..6).map(ev).collect(),
            ids(0..6),
            vec![],
        ),
        // an SLA notice on 6 tickets, two of them sharing one title (two tickets, two `Id:`s)
        (
            "SLA notice, a shared title",
            sla,
            tickets(sla, 6),
            (0..6).map(ev).collect(),
            ids(0..6),
            vec![],
        ),
        // a resolving comment pasted on 5 tickets of 5 subjects
        (
            "a resolving comment on many tickets",
            human,
            tickets(human, 5),
            (0..5).map(ev).collect(),
            ids(0..5),
            vec![],
        ),
    ];
    // a broadcast line in mails of different threads (a status digest mailed to 5 lists)
    let mails: Vec<(String, String, String)> = (0..5)
        .map(|i| {
            let t = format!("Weekly digest {i}");
            (
                format!("em-{i}"),
                t.clone(),
                format!("Source: email\nSubject: {t}\nFrom: orrin-informer\nDate: 2030-04-03\n\n--- orrin-informer @ 2030-04-03T08:00:00Z\n{bot}\n"),
            )
        })
        .collect();
    cases.push((
        "mails of different threads",
        bot,
        mails,
        (0..5)
            .map(|i| (format!("m{i}"), "event", format!("em-{i}")))
            .collect(),
        (0..5).map(|i| format!("m{i}")).collect(),
        vec![],
    ));
    // near-miss: a person pasted the same comment on 5 tickets: one statement of hers, its copies stay hidden (login and `Last, First`)
    for (variant, who) in [
        ("a person's comment pasted on many tickets", "ymarr"),
        (
            "the same, author as `Last, First`",
            "Marr, Ysolde <ymarr@example.invalid>",
        ),
    ] {
        let docs: Vec<(String, String, String)> = (0..5)
            .map(|i| {
                let id = format!("9e0{i}a1b2-0000-4000-8000-00000000000{i}");
                (
                    format!("tk-{i}"),
                    titles[i % titles.len()].to_string(),
                    ticket_by(&id, titles[i % titles.len()], human, who),
                )
            })
            .collect();
        cases.push((
            variant,
            human,
            docs,
            (0..5).map(ev).collect(),
            vec!["e4".into()],
            ids(0..4),
        ));
    }
    // near-miss: a line in only 2 tickets is no broadcast line: the copy stays one item
    cases.push((
        "only two documents",
        bot,
        tickets(bot, 2),
        (0..2).map(ev).collect(),
        vec!["e1".into()],
        vec!["e0".into()],
    ));
    // near-miss: actions quoting a broadcast line are still one item (rule `template` handles them)
    cases.push((
        "actions, not events",
        bot,
        tickets(bot, 6),
        (0..6)
            .map(|i| (format!("a{i}"), "action", format!("tk-{i}")))
            .collect(),
        vec!["a5".into()],
        (0..5).map(|i| format!("a{i}")).collect(),
    ));
    // near-miss: two mails of ONE thread quoting the same broadcast line (a reply quotes it) are one event
    let mut thread: Vec<(String, String, String)> = (0..4)
        .map(|i| {
            let t = format!("Weekly digest {i}");
            (
                format!("em-{i}"),
                t.clone(),
                format!("Source: email\nSubject: {t}\nFrom: orrin-informer\nDate: 2030-04-03\n\n--- orrin-informer @ 2030-04-03T08:00:00Z\n{bot}\n"),
            )
        })
        .collect();
    thread.push((
        "em-9".into(),
        "Re: Weekly digest 0".into(),
        format!(
            "Source: email\nSubject: Re: Weekly digest 0\nFrom: orrin-informer\nDate: 2030-04-04\n\n--- orrin-informer @ 2030-04-04T08:00:00Z\n> {bot}\n"
        ),
    ));
    cases.push((
        "a reply in the same thread",
        bot,
        thread,
        vec![
            ("m0".into(), "event", "em-0".into()),
            ("m9".into(), "event", "em-9".into()),
        ],
        vec!["m9".into()],
        vec!["m0".into()],
    ));
    let mut n = 0;
    for c in &cases {
        for grow in [0usize, 30] {
            run(c, grow);
            n += 1;
        }
    }
    assert_eq!(n, 18);
}

/// A9F-4 split: a row an earlier run hid as a cross-document copy of a broadcast event is shown again by the next plan (rule
/// `duplicate_split`, `hide` and `canonical` cleared in the sidecar), and the plan then converges; a hidden copy of an action, or a
/// copy hidden in its own document, stays hidden.
#[test]
fn class_a9f_an_earlier_broadcast_hide_is_split() {
    let bot = "[orrin-ops] Completed. Disposition: error. Halting after 3 failed runs in a row, retry in roughly 24h.";
    for grow in [0usize, 30] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("tks-orrin");
        layout(&root);
        for i in 0..6 {
            let id = format!("5c1{i}d2e3-0000-4000-8000-00000000000{i}");
            add_doc(
                &root,
                &format!("tk-{i}"),
                "2031-02-03",
                &format!("Build QUB{i} tracking"),
                &ticket(&id, &format!("Build QUB{i} tracking"), bot),
            );
        }
        for j in 0..grow {
            add_doc(
                &root,
                &format!("x{j}"),
                "2031-02-02",
                &format!("Tea rota {j}"),
                &format!("Subject: Tea rota {j}\n\nTea {j}.\n"),
            );
        }
        {
            let (_ws, st) = open(&root);
            let text = "The orrin triage bot could not handle the item and stopped after three failed tries.";
            for i in 0..6 {
                add_row(
                    &st,
                    &format!("e{i}"),
                    "event",
                    &format!("tk-{i}"),
                    text,
                    bot,
                    "2031-02-03T00:00:00Z",
                );
            }
            add_row(
                &st,
                "a0",
                "action",
                "tk-0",
                "Brannoc must rebuild the QUB0 task.",
                bot,
                "2031-02-03T00:00:00Z",
            );
            add_row(
                &st,
                "a1",
                "action",
                "tk-1",
                "Brannoc must rebuild the QUB0 task.",
                bot,
                "2031-02-04T00:00:00Z",
            );
        }
        let (ws, st) = open(&root);
        // what an earlier run wrote: e1..e5 and a0 hidden as copies of e0 / a1
        let mut corr = Map::new();
        for (r, c) in [
            ("e1", "e0"),
            ("e2", "e0"),
            ("e3", "e0"),
            ("e4", "e0"),
            ("e5", "e0"),
            ("a0", "a1"),
        ] {
            st.execute(
                "UPDATE commitments SET flags='duplicate' WHERE rec_id=?",
                &[json!(r)],
            )
            .unwrap();
            corr.insert(
                r.into(),
                json!({"rec_id": r, "doc": "", "rules": ["duplicate"], "set": {"flags": "duplicate"}, "old": {"flags": null},
                       "evidence": ["duplicate: the same item again in tk-0 (2031-02-03)"], "hide": "duplicate",
                       "canonical": c, "source": "rule"}),
            );
        }
        std::fs::create_dir_all(ws.corpus_out()).unwrap();
        std::fs::write(
            ws.corpus_out().join(crate::SIDECAR),
            json!({"version": crate::VERSION, "corrections": corr}).to_string(),
        )
        .unwrap();
        let plan = ops::plan(
            &st,
            &ws,
            &["duplicate"],
            None,
            chrono::NaiveDate::from_ymd_opt(2031, 2, 9),
        )
        .unwrap();
        let split: Vec<&String> = plan["corrections"]
            .as_object()
            .unwrap()
            .iter()
            .filter(|(_, e)| e["rules"] == json!(["duplicate_split"]))
            .map(|(k, _)| k)
            .collect();
        assert_eq!(split, vec!["e1", "e2", "e3", "e4", "e5"], "+{grow}: {plan}");
        ops::apply(&st, &ws, &plan, &ws.out_dir.join("undo-1.json"), false).unwrap();
        for i in 0..6 {
            assert!(
                !flags(&st, &format!("e{i}")).contains("duplicate"),
                "+{grow}: e{i}"
            );
        }
        assert!(
            flags(&st, "a0").contains("duplicate"),
            "+{grow}: the action copy stays hidden"
        );
        let side = crate::load_sidecar(&ws.corpus_out());
        assert_eq!(side["corrections"]["e1"]["hide"], Value::Null, "+{grow}: {side}");
        assert_eq!(side["corrections"]["a0"]["hide"], json!("duplicate"));
        let again = ops::plan(
            &st,
            &ws,
            &["duplicate"],
            None,
            chrono::NaiveDate::from_ymd_opt(2031, 2, 9),
        )
        .unwrap();
        assert_eq!(again["corrections"], json!({}), "+{grow}: not converged");
        // the corrections map no longer lists e1..e5 as copies of e0
        assert!(
            !crate::corrections_map(&ws.corpus_out())
                .also_in
                .contains_key("e0")
        );
    }
}
