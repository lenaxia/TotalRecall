//! Class tests of dup-precision DP-1 / DP-2 (rederive-drift D2): rule `duplicate` across documents hides a row only when the two
//! rows concern one object. Two rows of two documents that name different objects (a person or login, a ticket or change id, an
//! account, a region) are two items, however alike they read (DP-1); templated boilerplate of a document (a template line no person
//! wrote, naming nothing specific) is about that document's own subject, and never a copy of the same line in a document of
//! another subject (DP-2). Generated workspaces: ask / event / action x the object slots x chat / mail / ticket documents; the
//! near-misses that must still be hidden (the same message quoted in two threads, a forwarded mail, a row that names fewer objects
//! than its copy, a templated line with its own date, a person's comment pasted on many tickets); 0 / 5 / 30 unrelated documents;
//! a row an earlier run hid that way is shown again; every plan converges. Invented names, years 2029-2031.
#![allow(
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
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

/// One stored row: (rec id, kind, doc, text, quote, owner surface, owner entity).
#[derive(Clone)]
struct Rw {
    id: String,
    kind: &'static str,
    doc: String,
    text: String,
    quote: String,
    owner: Option<&'static str>,
    owner_id: Option<&'static str>,
}

fn add_row(st: &SqliteStore, r: &Rw, observed: &str) {
    st.execute(
        "INSERT INTO commitments (rec_id, kind, text, owner_surface, owner_entity_id, status, source_doc, observed_at, quote, \
         extractor_ver) VALUES (?,?,?,?,?,?,?,?,?,?)",
        &[
            json!(r.id),
            json!(r.kind),
            json!(r.text),
            json!(r.owner),
            json!(r.owner_id),
            json!(if r.kind == "event" { "done" } else { "open" }),
            json!(r.doc),
            json!(observed),
            json!(r.quote),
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

const PEOPLE: [(&str, &str, &[&str]); 4] = [
    ("btull", "Brannoc Tull", &["Brannoc", "Tull, Brannoc"]),
    ("ymarr", "Ysolde Marr", &["Ysolde", "Marr, Ysolde"]),
    ("crook", "Caspian Rook", &["Caspian", "Rook, Caspian"]),
    ("tgale", "Tamsin Gale", &["Tamsin"]),
];

/// The document forms: a chat day of a channel (one message block), a mail of its own subject, a ticket of its own `Id:`.
#[derive(Clone, Copy, Debug)]
enum Form {
    Chat,
    Mail,
    Ticket,
}

/// A document of `form`, numbered `i`, holding `line`; `author` writes the message (chat, ticket) or nobody (`None`: the body).
fn document(form: Form, i: usize, title: &str, line: &str, author: Option<&str>) -> (String, String, String) {
    let block = |l: &str| {
        author.map_or_else(
            || l.to_string(),
            |a| format!("--- {a} @ 2030-04-0{}T10:00:00Z (correspondence)\n{l}", 1 + i % 8),
        )
    };
    match form {
        Form::Chat => (
            format!("sl-{i}"),
            format!("#{title}: conversation"),
            format!(
                "Source: slack\nSubject: #{title}: conversation\nDate: 2030-04-03\nChannel: #{title}\n\n{}\n",
                block(line)
            ),
        ),
        Form::Mail => (
            format!("em-{i}"),
            title.to_string(),
            format!(
                "Source: email\nSubject: {title}\nFrom: orrin-informer\nDate: 2030-04-03\n\n{}\n",
                block(line)
            ),
        ),
        Form::Ticket => (
            format!("tk-{i}"),
            title.to_string(),
            format!(
                "Source: ticket\nId: 4c0{i}e1f2-0000-4000-8000-00000000000{i}\nSubject: {title}\nDate: 2030-04-03\n\n{}\n",
                block(line)
            ),
        ),
    }
}

/// A world: its documents and rows; the rows that must stay visible and the rows that must be hidden as copies.
struct Case {
    name: String,
    docs: Vec<(String, String, String)>,
    rows: Vec<Rw>,
    shown: Vec<String>,
    hidden: Vec<String>,
}

fn run(case: &Case, grow: usize) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("tks-orrin");
    layout(&root);
    for (d, t, x) in &case.docs {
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
        for (id, name, aliases) in PEOPLE {
            let a: Vec<String> = aliases.iter().map(|x| (*x).to_string()).collect();
            st.add_entity(id, "Person", name, &a).unwrap();
        }
        for (i, r) in case.rows.iter().enumerate() {
            add_row(&st, r, &format!("2030-04-{}T00:00:00Z", 10 + i));
        }
        for j in 0..grow {
            add_row(
                &st,
                &Rw {
                    id: format!("g{j}"),
                    kind: "action",
                    doc: format!("x{j}"),
                    text: format!("Descale the kettle {j} on the third floor before the visit."),
                    quote: format!("The kettle {j} needs descaling."),
                    owner: None,
                    owner_id: None,
                },
                "2030-04-02T00:00:00Z",
            );
        }
    }
    let (ws, st) = open(&root);
    let day = chrono::NaiveDate::from_ymd_opt(2030, 4, 20);
    let plan = ops::plan(&st, &ws, &["duplicate"], None, day).unwrap();
    ops::apply(&st, &ws, &plan, &ws.out_dir.join("undo-1.json"), false).unwrap();
    let name = &case.name;
    for r in &case.shown {
        assert!(
            !flags(&st, r).contains("duplicate"),
            "{name} (+{grow}): {r} hidden: {plan}"
        );
    }
    for r in &case.hidden {
        assert!(
            flags(&st, r).contains("duplicate"),
            "{name} (+{grow}): {r} shown: {plan}"
        );
    }
    let again = ops::plan(&st, &ws, &["duplicate"], None, day).unwrap();
    assert_eq!(again["corrections"], json!({}), "{name} (+{grow}): not converged");
}

/// The object slots, each with two values that tell two objects apart, and the text and quote of an item about one value.
fn slot_items() -> Vec<(&'static str, [&'static str; 2], fn(&str) -> String, &'static str)> {
    vec![
        (
            "person (login)",
            ["ymarr", "crook"],
            |v| format!("Run the leaver checklist in the roster tool for {v}@ before the team move."),
            "Please run the leaver checklist for this teammate in the roster tool.",
        ),
        (
            "person (login), a hand-over",
            ["tgale", "ymarr"],
            |v| format!("Move the pager rota entries of {v} to the new team before the transfer."),
            "Please move the pager rota entries of the departing engineer to the new team.",
        ),
        (
            "person (name)",
            ["Ysolde Marr", "Caspian Rook"],
            |v| format!("Collect the Saltreed badge and laptop from {v} on the last working day."),
            "Please collect the badge and the laptop from the departing employee.",
        ),
        (
            "change id",
            ["RV-48211", "RV-48377"],
            |v| format!("Review {v} for the Pennant schema migration before the weekly window."),
            "Please review the attached change before the next deployment window.",
        ),
        (
            "change request id",
            ["CHG-77120", "CHG-77954"],
            |v| format!("Approve {v} so the Ossory backup rotation can run on the hosts."),
            "Approve the change request so that the rotation can run on schedule.",
        ),
        (
            "ticket id",
            ["V2093114", "V2093785"],
            |v| format!("Resolve {v} after the Brisklane capacity alarm is tuned."),
            "Resolve the linked ticket once the alarm is tuned and quiet.",
        ),
        (
            "account",
            ["ACCT-21098765432", "ACCT-34567890123"],
            |v| format!("Rotate the Tidewell access keys in account {v} before they expire."),
            "Rotate the access keys in the account listed below before they expire.",
        ),
        (
            "region",
            ["pod-west-3", "pod-southeast-4"],
            |v| format!("Enable the Wrenfield canary in {v} after the bake time passes."),
            "Enable the canary in the region below after the bake time passes.",
        ),
    ]
}

fn row(id: &str, kind: &'static str, doc: &str, text: &str, quote: &str) -> Rw {
    let ask = kind == "ask";
    Rw {
        id: id.to_string(),
        kind: if ask { "action" } else { kind },
        doc: doc.to_string(),
        text: text.to_string(),
        quote: quote.to_string(),
        owner: if ask { Some("Brannoc") } else { None },
        owner_id: if ask { Some("btull") } else { None },
    }
}

#[test]
fn class_dp_rows_of_different_objects_are_not_copies() {
    let mut cases: Vec<Case> = Vec::new();
    let forms = [Form::Chat, Form::Mail, Form::Ticket];
    for (slot, vals, text, quote) in slot_items() {
        for kind in ["ask", "event", "action"] {
            for (fi, form) in forms.iter().enumerate() {
                // two documents of one form, two objects: both rows stay
                let docs: Vec<_> = (0..2)
                    .map(|i| {
                        document(
                            *form,
                            i,
                            &format!("Orrin request {i}"),
                            quote,
                            Some("Marr, Ysolde <ymarr@example.invalid>"),
                        )
                    })
                    .collect();
                let rows: Vec<Rw> = (0..2)
                    .map(|i| row(&format!("r{i}"), kind, &docs[i].0, &text(vals[i]), quote))
                    .collect();
                cases.push(Case {
                    name: format!("{slot} / {kind} / {form:?}: two objects"),
                    docs,
                    rows,
                    shown: vec!["r0".into(), "r1".into()],
                    hidden: vec![],
                });
                // the near-misses below compare texts that differ in a login only: a text naming another specific (a capitalised
                // name, an id, a number) is already a sibling of rule `duplicate` and is never merged
                if !slot.starts_with("person (login)") {
                    continue;
                }
                // near-miss: a row names the object again together with another one (its objects hold the other row's): one item
                let other = forms[(fi + 1) % 3];
                let docs = vec![
                    document(
                        *form,
                        0,
                        "Orrin request A",
                        quote,
                        Some("Marr, Ysolde <ymarr@example.invalid>"),
                    ),
                    document(
                        other,
                        1,
                        "Orrin request B",
                        quote,
                        Some("Marr, Ysolde <ymarr@example.invalid>"),
                    ),
                ];
                let rows = vec![
                    row("s0", kind, &docs[0].0, &text(vals[0]), quote),
                    row(
                        "s1",
                        kind,
                        &docs[1].0,
                        &format!(
                            "{} it also covers {}@.",
                            text(vals[0]).trim_end_matches('.'),
                            vals[1]
                        ),
                        quote,
                    ),
                ];
                cases.push(Case {
                    name: format!("{slot} / {kind} / {form:?}+{other:?}: one object named again with another (near-miss)"),
                    docs,
                    rows,
                    shown: vec!["s1".into()],
                    hidden: vec!["s0".into()],
                });
                // near-miss: one row names the object, its copy does not (the same item told with less detail): one item
                let docs = vec![
                    document(
                        *form,
                        0,
                        "Orrin request A",
                        quote,
                        Some("Marr, Ysolde <ymarr@example.invalid>"),
                    ),
                    document(
                        other,
                        1,
                        "Orrin request A",
                        quote,
                        Some("Marr, Ysolde <ymarr@example.invalid>"),
                    ),
                ];
                let rows = vec![
                    row("t0", kind, &docs[0].0, &text(vals[0]), quote),
                    row(
                        "t1",
                        kind,
                        &docs[1].0,
                        &text("the departing engineer")
                            .replace(" the departing engineer@", " the departing engineer"),
                        quote,
                    ),
                ];
                cases.push(Case {
                    name: format!(
                        "{slot} / {kind} / {form:?}+{other:?}: one row omits the object (near-miss)"
                    ),
                    docs,
                    rows,
                    shown: vec!["t1".into()],
                    hidden: vec!["t0".into()],
                });
            }
        }
    }
    // near-miss: the same message quoted in two threads (a chat message, then a mail of another subject quoting it), and a
    // forwarded mail: one item, the older copy hidden
    let msg = "Can you review RV-48211 for the Pennant schema migration by Friday?";
    for kind in ["ask", "event", "action"] {
        let text = "Review RV-48211 for the Pennant schema migration by Friday, as Ysolde asked.";
        let docs = vec![
            document(
                Form::Chat,
                0,
                "orrin-schema",
                msg,
                Some("Marr, Ysolde <ymarr@example.invalid>"),
            ),
            document(
                Form::Mail,
                1,
                "Pennant weekly notes",
                &format!("> {msg}"),
                Some("Gale, Tamsin <tgale@example.invalid>"),
            ),
        ];
        let rows = vec![
            row("q0", kind, "sl-0", text, msg),
            row("q1", kind, "em-1", text, msg),
        ];
        cases.push(Case {
            name: format!("{kind}: one message quoted in two threads (near-miss)"),
            docs,
            rows,
            shown: vec!["q1".into()],
            hidden: vec!["q0".into()],
        });
        let docs = vec![
            document(
                Form::Mail,
                0,
                "Pennant schema review",
                msg,
                Some("Marr, Ysolde <ymarr@example.invalid>"),
            ),
            document(
                Form::Mail,
                1,
                "Fw: Pennant schema review",
                msg,
                Some("Marr, Ysolde <ymarr@example.invalid>"),
            ),
        ];
        let rows = vec![
            row("f0", kind, "em-0", text, msg),
            row("f1", kind, "em-1", text, msg),
        ];
        cases.push(Case {
            name: format!("{kind}: a forwarded mail (near-miss)"),
            docs,
            rows,
            shown: vec!["f1".into()],
            hidden: vec!["f0".into()],
        });
    }
    for c in &cases {
        for grow in [0, 5, 30] {
            run(c, grow);
        }
    }
}

#[test]
fn class_dp_templated_rows_are_their_documents_own() {
    let mut cases: Vec<Case> = Vec::new();
    let titles = [
        "Finding: orphaned host group",
        "Finding: open API",
        "Finding: weak logging",
        "Finding: stale certificate",
        "Finding: public bucket",
        "Finding: orphaned host group",
    ];
    let boiler = "When your patch is ready, hand the ticket to the checking desk through the remedy portal.";
    let notice = "The Orrin sweeper found a weakness in one or more resources that belong to your group.";
    let dated =
        "Every open ticket lacking a target date in the details pane is raised to priority 2 on 03/15/2030.";
    let pasted = "The bug behind the missing Quillon rows is fixed, so the old rows will not come back once the sweep runs.";
    for form in [Form::Ticket, Form::Mail, Form::Chat] {
        let make = |line: &str, author: Option<&str>| -> Vec<(String, String, String)> {
            (0..6)
                .map(|i| document(form, i, &format!("{} {i}", titles[i]), line, author))
                .collect()
        };
        let author = match form {
            Form::Chat => Some("orrin-autoops"),
            _ => None,
        };
        for (kind, line, text) in [
            (
                "ask",
                boiler,
                "When the patch is ready, hand the ticket to the checking desk through the remedy portal.",
            ),
            (
                "action",
                boiler,
                "When the patch is ready, the assignee hands the ticket to the checking desk.",
            ),
            (
                "event",
                notice,
                "The Orrin sweeper found a weakness in the group's resources and raised this ticket.",
            ),
        ] {
            let docs = make(line, author);
            let rows: Vec<Rw> = docs
                .iter()
                .enumerate()
                .map(|(i, d)| row(&format!("b{i}"), kind, &d.0, text, line))
                .collect();
            cases.push(Case {
                name: format!("{kind} / {form:?}: templated boilerplate on 6 documents of 6 subjects"),
                docs,
                rows,
                shown: (0..6).map(|i| format!("b{i}")).collect(),
                hidden: vec![],
            });
        }
        // near-miss: a templated line with its own date is one rule every document carries: copies stay hidden
        let docs = make(dated, author);
        let rows: Vec<Rw> = docs
            .iter()
            .enumerate()
            .map(|(i, d)| {
                row(
                    &format!("d{i}"),
                    "milestone",
                    &d.0,
                    "Open tickets lacking a target date are raised to priority 2 on 2030-03-15.",
                    dated,
                )
            })
            .collect();
        cases.push(Case {
            name: format!("milestone / {form:?}: a templated line with its own date (near-miss)"),
            docs,
            rows,
            shown: vec!["d5".into()],
            hidden: (0..5).map(|i| format!("d{i}")).collect(),
        });
        // near-miss: a person's comment pasted on 6 documents is one statement of hers
        if !matches!(form, Form::Mail) {
            let docs = make(pasted, Some("Marr, Ysolde <ymarr@example.invalid>"));
            let rows: Vec<Rw> = docs
                .iter()
                .enumerate()
                .map(|(i, d)| {
                    row(
                        &format!("p{i}"),
                        "event",
                        &d.0,
                        "Ysolde reported that the Quillon bug is fixed.",
                        pasted,
                    )
                })
                .collect();
            cases.push(Case {
                name: format!("event / {form:?}: a person's comment pasted on many documents (near-miss)"),
                docs,
                rows,
                shown: vec!["p5".into()],
                hidden: (0..5).map(|i| format!("p{i}")).collect(),
            });
        }
    }
    // near-miss: two documents of one subject (the same ticket `Id:` twice) holding the templated line: one item
    let a = document(Form::Ticket, 0, "Finding: weak logging", boiler, None);
    let mut docs: Vec<_> = (1..6)
        .map(|i| document(Form::Ticket, i, titles[i - 1], boiler, None))
        .collect();
    let mut b = a.clone();
    b.0 = "tk-0b".into();
    docs.push(a);
    docs.push(b);
    let rows = vec![
        row(
            "s0",
            "action",
            "tk-0",
            "Hand the ticket to the checking desk.",
            boiler,
        ),
        row(
            "s1",
            "action",
            "tk-0b",
            "Hand the ticket to the checking desk.",
            boiler,
        ),
    ];
    cases.push(Case {
        name: "action / ticket: one subject in two documents (near-miss)".into(),
        docs,
        rows,
        shown: vec!["s1".into()],
        hidden: vec!["s0".into()],
    });
    for c in &cases {
        for grow in [0, 5, 30] {
            run(c, grow);
        }
    }
}

/// A row an earlier run hid as a cross-document copy of a row about another object is shown again (`duplicate_split`), and the
/// plan then converges; a right hide stays.
#[test]
fn class_dp_an_earlier_hide_of_another_object_is_split() {
    tks_site::with_site(
        tks_site::Site::example(),
        class_dp_an_earlier_hide_of_another_object_is_split_body,
    );
}

fn class_dp_an_earlier_hide_of_another_object_is_split_body() {
    for (slot, vals, text, quote) in slot_items() {
        for grow in [0, 30] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("tks-orrin");
            layout(&root);
            let docs: Vec<_> = (0..3)
                .map(|i| {
                    document(
                        Form::Ticket,
                        i,
                        &format!("Orrin request {i}"),
                        quote,
                        Some("Marr, Ysolde <ymarr@example.invalid>"),
                    )
                })
                .collect();
            for (d, t, x) in &docs {
                add_doc(&root, d, "2030-04-03", t, x);
            }
            for j in 0..grow {
                add_doc(
                    &root,
                    &format!("x{j}"),
                    "2030-04-02",
                    &format!("Kettle rota {j}"),
                    "The kettle needs descaling.\n",
                );
            }
            let (ws, st) = open(&root);
            for (id, name, aliases) in PEOPLE {
                let a: Vec<String> = aliases.iter().map(|x| (*x).to_string()).collect();
                st.add_entity(id, "Person", name, &a).unwrap();
            }
            // h0 names another object than h1 (a wrong hide); h2 is a verbatim copy of h1 (a right hide)
            add_row(
                &st,
                &row("h0", "ask", "tk-0", &text(vals[0]), quote),
                "2030-04-10T00:00:00Z",
            );
            add_row(
                &st,
                &row("h1", "ask", "tk-1", &text(vals[1]), quote),
                "2030-04-12T00:00:00Z",
            );
            add_row(
                &st,
                &row("h2", "ask", "tk-2", &text(vals[1]), quote),
                "2030-04-11T00:00:00Z",
            );
            let mut corr = Map::new();
            for r in ["h0", "h2"] {
                st.execute(
                    "UPDATE commitments SET flags='duplicate' WHERE rec_id=?",
                    &[json!(r)],
                )
                .unwrap();
                corr.insert(
                    r.into(),
                    json!({"rec_id": r, "doc": "", "rules": ["duplicate"], "set": {"flags": "duplicate"}, "old": {"flags": null},
                           "evidence": ["duplicate: the same item again in tk-1 (2030-04-12)"], "hide": "duplicate",
                           "canonical": "h1", "source": "rule"}),
                );
            }
            std::fs::create_dir_all(ws.corpus_out()).unwrap();
            std::fs::write(
                ws.corpus_out().join(crate::SIDECAR),
                json!({"version": crate::VERSION, "corrections": corr}).to_string(),
            )
            .unwrap();
            let day = chrono::NaiveDate::from_ymd_opt(2030, 4, 20);
            let plan = ops::plan(&st, &ws, &["duplicate"], None, day).unwrap();
            let split: Vec<&String> = plan["corrections"]
                .as_object()
                .unwrap()
                .iter()
                .filter(|(_, e)| e["rules"] == json!(["duplicate_split"]))
                .map(|(k, _)| k)
                .collect();
            assert_eq!(split, vec!["h0"], "{slot} +{grow}: {plan}");
            ops::apply(&st, &ws, &plan, &ws.out_dir.join("undo-1.json"), false).unwrap();
            assert!(!flags(&st, "h0").contains("duplicate"), "{slot} +{grow}");
            assert!(flags(&st, "h2").contains("duplicate"), "{slot} +{grow}");
            let again = ops::plan(&st, &ws, &["duplicate"], None, day).unwrap();
            assert_eq!(again["corrections"], json!({}), "{slot} +{grow}: not converged");
        }
    }
}

/// The slot reader itself: people by login, name and alias (a form two people share stands for itself), ids by shape; a slot
/// differs only when both rows fill it and neither holds the other's values.
#[test]
fn class_dp_object_slots() {
    tks_site::with_site(tks_site::Site::example(), class_dp_object_slots_body);
}

fn class_dp_object_slots_body() {
    use tks_asks::objects::{People, differ, slots};
    let rows: Vec<Map<String, Value>> = [
        ("ymarr", "ymarr"),
        ("ymarr", "Ysolde Marr"),
        ("ymarr", "Ysolde"),
        ("crook", "crook"),
        ("crook", "Caspian Rook"),
        ("tgale", "Tamsin Gale"),
        ("tgale", "Ysolde"),
    ]
    .iter()
    .map(|(i, s)| json!({"id": i, "s": s}).as_object().unwrap().clone())
    .collect();
    let p = People::from_rows(&rows);
    let sl = |t: &str| slots(t, None, None, &p);
    for (a, b, want) in [
        ("Offboard ymarr@ today.", "Offboard crook@ today.", true),
        ("Offboard Ysolde Marr today.", "Offboard ymarr today.", false),
        ("Offboard Caspian Rook today.", "Offboard ymarr today.", true),
        ("Offboard the employee today.", "Offboard crook today.", false),
        ("Review RV-48211.", "Review RV-48377.", true),
        ("Review RV-48211.", "Review RV-48211 and RV-48377.", false),
        ("Approve CHG-77120.", "Approve chg-77120.", false),
        ("Resolve V2093114.", "Resolve V2093785.", true),
        ("Keys in ACCT-21098765432.", "Keys in ACCT-34567890123.", true),
        ("Canary in pod-west-3.", "Canary in pod-southeast-4.", true),
        ("Canary in pod-gvwest-1.", "Canary in pod-gvwest-1.", false),
        (
            "Ticket 4c01e1f2-0000-4000-8000-000000000001.",
            "Ticket 4c02e1f2-0000-4000-8000-000000000002.",
            true,
        ),
        // near-misses: dates, versions, severities and plain words are no objects
        (
            "Escalates to Sev-2 on 2030-03-15.",
            "Escalates to Sev-3 on 2030-04-15.",
            false,
        ),
        (
            "Upgrade to v2.31.4 by Friday.",
            "Upgrade to v2.40.1 by Friday.",
            false,
        ),
        ("Review the will and the mark.", "Review the plan.", false),
        // a first name two people share names neither of them: no slot
        ("Ask Ysolde.", "Ask crook.", false),
    ] {
        assert_eq!(differ(&sl(a), &sl(b)), want, "{a} | {b}");
    }
}
