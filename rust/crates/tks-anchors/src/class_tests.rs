//! Class-level regression tests of the identity anchors (rust-port-common CLASS-LEVEL REGRESSION TESTS; DECISIONS EA-6, CT rows in
//! `docs/CLASS_TESTS.md`). Invented names, years 2029-2031, mail / ticket / meeting / design / chat texts, near misses that must not
//! create anything, and corpus growth.

use super::*;
use crate::scan::{Config, Doc, Known, Term, scan};
use serde_json::json;
use std::collections::BTreeSet;
use tks_store::{OpenMode, SqliteStore};

fn doc(id: &str, text: &str) -> Doc {
    Doc {
        id: id.into(),
        text: text.into(),
    }
}

fn cfg(names: &[&str]) -> Config {
    Config {
        service_names: names.iter().map(|s| (*s).to_string()).collect(),
        ..Config::default()
    }
}

fn found(docs: &[Doc], terms: &[Term], known: &[Known], c: &Config) -> BTreeSet<(String, String, String)> {
    scan(docs, terms, known, c)
        .anchors
        .into_iter()
        .map(|a| (a.kinds[0].clone(), a.type_id, a.name))
        .collect()
}

fn has(set: &BTreeSet<(String, String, String)>, kind: &str, ty: &str, name: &str) -> bool {
    set.contains(&(kind.to_string(), ty.to_string(), name.to_string()))
}

fn term(s: &str, e: &str, kind: &str, d: &str) -> Term {
    Term {
        surface: s.into(),
        expansion: e.into(),
        kind_guess: kind.into(),
        doc: d.into(),
        quote: format!("{e} ({s})"),
    }
}

/// Every identifier kind, written in a mail, a ticket, a meeting summary, a design note and a chat; type from the kind. Near misses
/// (no mailbox, a tool mailbox, too few digits, no ticket cue, an empty or lower-case path, a login as assignee, a channel in body text,
/// a glued service name) create nothing.
#[test]
fn class_anchor_identifier_kinds() {
    tks_site::with_site(test_site(), class_anchor_identifier_kinds_body);
}

fn class_anchor_identifier_kinds_body() {
    let wrap = |kind: &str, y: i32, body: &str| match kind {
        "mail" => format!(
            "Source: email\nSubject: Re: rollout\nDate: {y}-03-04\n\n--- Quintero, Odalys <odalq@example.org> @ {y}-03-04T10:00:00Z\n{body}\n"
        ),
        "ticket" => format!(
            "Source: ticket\nSubject: Rack {y}\nDate: {y}-05-06\nAssignee: loom-ops-primary\n\n{body}\n"
        ),
        "meeting" => {
            format!("Source: meeting-summary\nSubject: Sync\nDate: {y}-07-08\n\nAction items\n{body}\n")
        }
        "design" => {
            format!("Source: design-doc\nSubject: Loom bridge {y}\nDate: {y}-09-10\n\n## Plan\n{body}\n")
        }
        _ => format!("Source: slack\nChannel: #loom-dev\nDate: {y}-11-12\n\n{body}\n"),
    };
    let mut n = 0;
    for (i, y) in [2029, 2030, 2031].into_iter().enumerate() {
        for kind in ["mail", "ticket", "meeting", "design", "chat"] {
            let body = format!(
                "Velbrook, Tamsin <tamvel@example.org> reviewed it. See https://tickets.example.net/K48291637{i} and ticket K48291638{i}. \
                 Changes QZR-447102{i}, QZR-447103{i}, QZR-447104{i}. Code: https://code.example.net/repos/LoomBridge{i}Service/ \
                 and https://deploy.example.net/builds/LoomBridge{i}Service. Routed to https://t.example.net/team-queues/loom-ops-{i}. \
                 It writes to Zephyr Queue."
            );
            let docs = vec![doc(&format!("d-{kind}-{y}"), &wrap(kind, y, &body))];
            let f = found(&docs, &[], &[], &cfg(&["Zephyr Queue"]));
            assert!(has(&f, "login", "Person", "Tamsin Velbrook"), "{kind} {y}: {f:?}");
            assert!(
                has(&f, "ticket", "Concept", &format!("K48291637{i}")),
                "{kind} {y}"
            );
            assert!(
                has(&f, "ticket", "Concept", &format!("K48291638{i}")),
                "{kind} {y}"
            );
            assert!(
                has(&f, "work_item", "Concept", &format!("QZR-447102{i}")),
                "{kind} {y}"
            );
            assert!(
                has(&f, "repo", "Service", &format!("LoomBridge{i}Service")),
                "{kind} {y}: {f:?}"
            );
            assert!(
                has(&f, "team_queue", "Team", &format!("loom-ops-{i}")),
                "{kind} {y}"
            );
            assert!(has(&f, "service_name", "Service", "Zephyr Queue"), "{kind} {y}");
            // the package and the pipeline of one name are one Service
            assert_eq!(
                f.iter()
                    .filter(|x| x.2 == format!("LoomBridge{i}Service"))
                    .count(),
                1,
                "{kind} {y}"
            );
            match kind {
                "mail" => assert!(has(&f, "login", "Person", "Odalys Quintero")),
                "ticket" => assert!(has(&f, "team_queue", "Team", "loom-ops-primary")),
                "chat" => assert!(has(&f, "channel", "Concept", "#loom-dev")),
                _ => {}
            }
            n += 1;
        }
    }
    assert_eq!(n, 15);
    // near misses: nothing is created from any of them
    let near = [
        "Tamsin Velbrook reviewed it (no mailbox).",
        "Weekly Digest <digest@example.org> sent the report. Meeting Summary <meetings@example.org> too.",
        "From: Access Review <notifier@review.example.org> and Quill Alerts <qalerts@example.org>",
        "Changes QZR-4471 and QZR-4472 and QZR-4473 have four digits only.",
        "Order K482916370 shipped; its number K4829163 is short.",
        "See https://code.example.net/repos/ and https://code.example.net/repos/lowercasename.",
        "Assignee: tamvel",
        "Talk to us in #loom-dev any time.",
        "ZephyrQueue and Zephyr Queues2 are not the configured name.",
        "Review the rollout plan with the team by Friday 2030-04-05.",
    ];
    for (j, t) in near.iter().enumerate() {
        let docs = vec![doc(
            &format!("n-{j}"),
            &format!("Source: email\nSubject: x\n\n{t}\n"),
        )];
        let f = found(&docs, &[], &[], &cfg(&["Zephyr Queue"]));
        assert!(f.is_empty(), "near miss {j} {t:?} created {f:?}");
    }
}

/// A definition that states an action never names a thing, and a mailbox name that is a tool or a meeting is no person; a definition
/// that names a thing is typed by its head noun (GQ-4). Six task-shaped definitions against six name-shaped ones, three years.
#[test]
fn class_anchor_name_shape_vs_task_phrase() {
    let tasks = [
        ("FUP", "Follow Up with Partners"),
        ("RTV", "Review the vendors"),
        ("CTO", "Close the outage"),
        ("STW", "Schedule the walkthrough"),
        ("UDC", "Update the docs calendar"),
        ("MPR", "Migrate production replicas"),
    ];
    let names = [
        ("VWT", "Vendor Warranty Tracker", "Service"),
        ("QBR", "Quill Bridge Router", "Service"),
        ("HMP", "Harbor Migration Program", "Project"),
        ("SLE", "Stellar Ledger Engine", "Service"),
        ("ODR", "Orchard Decommission Rollout", "Project"),
        ("PKV", "Pinewood Key Vault", "Concept"),
    ];
    for y in [2029, 2030, 2031] {
        let mut terms = Vec::new();
        let mut docs = Vec::new();
        for (k, (a, e)) in tasks.iter().enumerate() {
            let d = format!("t-{y}-{k}");
            docs.push(doc(
                &d,
                &format!("Subject: plan {y}\n\n{e} ({a}) before {y}-06-01.\n"),
            ));
            terms.push(term(a, e, "concept", &d));
        }
        for (k, (a, e, _)) in names.iter().enumerate() {
            for j in 0..2 {
                let d = format!("n-{y}-{k}-{j}");
                docs.push(doc(
                    &d,
                    &format!("Subject: design {y}\n\nThe {e} ({a}) runs in {y}.\n"),
                ));
                terms.push(term(a, e, "concept", &d));
            }
        }
        docs.push(doc(
            &format!("m-{y}"),
            "Source: meeting-summary\nFrom: Bridge Review Meeting <meetings@example.org>\nCc: Team Alerts <alerts@example.org>\n",
        ));
        let f = found(&docs, &terms, &[], &Config::default());
        for (a, e) in tasks {
            assert!(
                !f.iter().any(|x| x.2 == e || x.2 == a),
                "{y}: task {e} became {f:?}"
            );
        }
        for (_, e, ty) in names {
            assert!(has(&f, "acronym", ty, e), "{y}: {e} {ty} not in {f:?}");
        }
        assert!(
            !f.iter().any(|x| x.0 == "login"),
            "{y}: a tool mailbox became a person: {f:?}"
        );
    }
}

/// The multi-document gates: a work-item prefix is an identifier only when >= 3 distinct ids use it (the same id three times is one
/// id); an acronym with two expansions only when one is defined in >= 3 documents and >= 2/3 of them. Corpus growth: unrelated
/// documents change nothing.
#[test]
fn class_anchor_multi_doc_gate() {
    tks_site::with_site(test_site(), class_anchor_multi_doc_gate_body);
}

fn class_anchor_multi_doc_gate_body() {
    let ids = |n: usize, same: bool| -> Vec<Doc> {
        (0..n)
            .map(|i| {
                let id = if same { 5_550_000 } else { 5_550_000 + i };
                doc(
                    &format!("w-{i}"),
                    &format!("Subject: change\n\nDeployed WXQ-{id} on 2030-02-0{}.\n", i + 1),
                )
            })
            .collect()
    };
    let wi = |d: &[Doc]| {
        found(d, &[], &[], &Config::default())
            .iter()
            .filter(|x| x.0 == "work_item")
            .count()
    };
    for (n, same, want) in [
        (2, false, 0),
        (3, false, 3),
        (4, false, 4),
        (3, true, 0),
        (5, true, 0),
        (6, false, 6),
    ] {
        assert_eq!(wi(&ids(n, same)), want, "{n} ids, same={same}");
    }
    // acronym dominance: (defining docs of the first expansion, of the second, created?)
    for (a, b, want) in [
        (1, 0, true),
        (2, 1, false),
        (3, 1, true),
        (3, 2, false),
        (4, 2, true),
        (2, 0, true),
    ] {
        let mut docs = Vec::new();
        let mut terms = Vec::new();
        for i in 0..a {
            let d = format!("a-{i}");
            docs.push(doc(&d, "Subject: x\n\nThe Kestrel Batch Router (KBR) in 2031.\n"));
            terms.push(term("KBR", "Kestrel Batch Router", "service", &d));
        }
        for i in 0..b {
            let d = format!("b-{i}");
            docs.push(doc(&d, "Subject: y\n\nKnowledge Base Review (KBR) in 2031.\n"));
            terms.push(term("KBR", "Knowledge Base Review", "concept", &d));
        }
        let f = found(&docs, &terms, &[], &Config::default());
        assert_eq!(
            has(&f, "acronym", "Service", "Kestrel Batch Router"),
            want,
            "{a} vs {b}: {f:?}"
        );
        assert!(
            !has(&f, "acronym", "Concept", "Knowledge Base Review"),
            "{a} vs {b}"
        );
    }
    // corpus growth: the anchors of a corpus do not change when unrelated documents are added
    let mut docs = ids(4, false);
    docs.push(doc(
        "p-1",
        "From: Larkspur, Ines <inesl@example.org>\nSee /builds/OrchardFeedService.\n",
    ));
    let base = found(&docs, &[], &[], &Config::default());
    for extra in [10usize, 100, 400] {
        let mut d2 = docs.clone();
        for j in 0..extra {
            d2.push(doc(
                &format!("u-{j}"),
                &format!("Subject: notes {j}\n\nThe heater {j} cycles twice an hour in 2030.\n"),
            ));
        }
        assert_eq!(
            found(&d2, &[], &[], &Config::default()),
            base,
            "after {extra} unrelated documents"
        );
    }
}

/// A form of a registry entity is never a new anchor (exact, case, spacing, plural, comma-name form); it becomes a provisional alias
/// of that entity, except a login whose person shares no name word with the registry entity (a conflict).
#[test]
fn class_anchor_registry_forms_are_never_new() {
    tks_site::with_site(test_site(), class_anchor_registry_forms_are_never_new_body);
}

fn class_anchor_registry_forms_are_never_new_body() {
    let known = vec![
        Known {
            entity_id: "orchard-feed".into(),
            type_id: "Service".into(),
            name: "Orchard Feed Service".into(),
            forms: vec!["OFS".into()],
        },
        Known {
            entity_id: "inesl".into(),
            type_id: "Person".into(),
            name: "Ines Larkspur".into(),
            forms: vec!["Ines".into()],
        },
        Known {
            entity_id: "tamvel".into(),
            type_id: "Person".into(),
            name: "Hollis Grant".into(),
            forms: vec![],
        },
        Known {
            entity_id: "kbr-1".into(),
            type_id: "Concept".into(),
            name: "Estimated Completion Date".into(),
            forms: vec![],
        },
    ];
    let texts = [
        "See https://deploy.example.net/builds/OrchardFeedService in 2029.",
        "See https://deploy.example.net/builds/orchardfeedservice in 2030.",
        "From: Larkspur, Ines <inesl@example.org> wrote in 2031.",
        "From: Ines Larkspur <inesl@example.org> wrote in 2030.",
        "From: Velbrook, Tamsin <tamvel@example.org> wrote in 2029.",
        "The Estimated Completion Dates (ECDs) moved in 2031.",
    ];
    for (i, t) in texts.iter().enumerate() {
        let d = format!("r-{i}");
        let terms = if i == 5 {
            vec![term("ECDs", "Estimated Completion Dates", "concept", &d)]
        } else {
            vec![]
        };
        let s = scan(&[doc(&d, t)], &terms, &known, &Config::default());
        assert!(s.anchors.is_empty(), "{i} {t:?}: {:?}", s.anchors);
        if i == 4 {
            assert_eq!(s.conflicts.len(), 1, "{t:?}");
            assert_eq!(s.aliases.len(), 0);
        }
        if i == 2 {
            assert!(
                s.aliases
                    .iter()
                    .any(|a| a.entity_id == "inesl" && a.alias == "Larkspur, Ines"),
                "{:?}",
                s.aliases
            );
        }
    }
}

fn temp_ws(policy: Option<&str>) -> (tempfile::TempDir, Workspace) {
    let dir = tempfile::tempdir().unwrap_or_else(|_| unreachable!());
    let c = dir.path().join("corpus");
    std::fs::create_dir_all(c.join("docs")).unwrap_or_else(|_| unreachable!());
    let mut man = serde_json::Map::new();
    for (i, y) in [2029, 2030, 2031].into_iter().enumerate() {
        let id = format!("em-{y}0101-0{i}");
        let text = format!(
            "Source: email\nSubject: rollout {y}\nDate: {y}-01-01\n\n--- Velbrook, Tamsin <tamvel@example.org> @ {y}-01-01T09:00:00Z\n\
             Velbrook owns https://deploy.example.net/builds/OrchardFeedService; see RV-7712{i}01, RV-7712{i}02, RV-7712{i}03.\n"
        );
        std::fs::write(c.join("docs").join(format!("{id}.md")), text).unwrap_or_else(|_| unreachable!());
        man.insert(
            id.clone(),
            json!({"file": format!("{id}.md"), "date": format!("{y}-01-01")}),
        );
    }
    std::fs::write(c.join("manifest.json"), Value::Object(man).to_string())
        .unwrap_or_else(|_| unreachable!());
    if let Some(p) = policy {
        std::fs::write(
            dir.path().join("workspace.json"),
            json!({"policies": {"poc": {"entities": {"anchors": p}}}}).to_string(),
        )
        .unwrap_or_else(|_| unreachable!());
    }
    let mut ws = Workspace::at(
        dir.path().join("t.db"),
        &c,
        Some(dir.path().to_path_buf()),
        Some("corpus"),
    );
    ws.root = Some(dir.path().to_path_buf());
    let st = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, "2030-01-01T00:00:00Z")
        .unwrap_or_else(|_| unreachable!());
    st.execute(
        "INSERT INTO entities(entity_id, type_id, name, definition) VALUES ('orchard', 'Project', 'Orchard Migration', NULL)",
        &[],
    )
    .unwrap_or_else(|_| unreachable!());
    drop(st);
    (dir, ws)
}

fn ro(ws: &Workspace) -> SqliteStore {
    SqliteStore::open(&ws.db_path, OpenMode::ReadOnly, "2030-01-01T00:00:00Z")
        .unwrap_or_else(|_| unreachable!())
}

/// Provisional entities never reach the registry: apply runs on a READ-ONLY store (any write would fail), the logical state is equal
/// before and after, no entity row is added, and `entities.search` keeps its `matches` (recall's subjects) unchanged while the
/// provisional forms are listed apart; a registry entity's surface gets no provisional match. Variants: person, pipeline, work items,
/// first name, a registry name, an unknown word.
#[test]
fn class_provisional_never_a_fact_subject() {
    tks_site::with_site(test_site(), class_provisional_never_a_fact_subject_body);
}

fn class_provisional_never_a_fact_subject_body() {
    let (_d, ws) = temp_ws(None);
    let st = ro(&ws);
    let before = tks_store::statedump::dump_text(&st).unwrap_or_else(|_| unreachable!());
    let r = apply(&ws, &st, None).unwrap_or_else(|e| unreachable!("{}", e.message));
    assert!(r["entities"].as_u64().unwrap_or(0) >= 5, "{r}");
    assert_eq!(tks_store::statedump::dump_text(&st).unwrap_or_default(), before);
    let n = st
        .query("SELECT count(*) AS n FROM entities", &[])
        .unwrap_or_default();
    assert_eq!(n[0]["n"], json!(1));
    let known = load_known(&st).unwrap_or_default();
    let p = load(&ws.corpus_dir);
    for (text, want) in [
        ("Tamsin Velbrook", Some("anchor:login:tamvel")),
        ("Tamsin", Some("anchor:login:tamvel")),
        ("OrchardFeedService", Some("anchor:build:orchardfeedservice")),
        ("RV-7712002", Some("anchor:work_item:rv-7712002")),
        ("Orchard Migration", None),
        ("heater", None),
    ] {
        let mut res = json!({"query": text, "matches": [{"entity": {"entity_id": "x"}, "score": 0.5}]});
        let orig = res["matches"].clone();
        let args: Map<String, Value> = [("text".to_string(), json!(text))].into_iter().collect();
        augment_search(ws.root.as_deref(), &ws.corpus_dir, &args, &known, &mut res);
        assert_eq!(res["matches"], orig, "{text}: matches changed");
        let got = res["provisional"][0]["entity"]["entity_id"]
            .as_str()
            .map(str::to_string);
        assert_eq!(got.as_deref(), want, "{text}");
        assert_eq!(!p.matches(text, &known).is_empty(), want.is_some(), "{text}");
    }
}

/// Undo: one apply is one event; undoing it restores the provisional set (empty, or the other events' union) and the database state;
/// a second undo, an unknown event and a path are refused; with the policy off nothing is applied and the read side ignores the sidecar.
/// Corpus growth: a second apply after new documents adds only the new anchors, as its own event.
#[test]
fn class_anchor_undo() {
    tks_site::with_site(test_site(), class_anchor_undo_body);
}

fn class_anchor_undo_body() {
    let (_d, ws) = temp_ws(None);
    let st = ro(&ws);
    let before = tks_store::statedump::dump_text(&st).unwrap_or_default();
    let e1 = apply(&ws, &st, None).unwrap_or_else(|e| unreachable!("{}", e.message));
    let id1 = e1["event_id"].as_str().unwrap_or("").to_string();
    let n1 = load(&ws.corpus_dir).entities.len();
    assert!(n1 > 0);
    assert!(
        apply(&ws, &st, None).unwrap_or_default()["event_id"].is_null(),
        "nothing new: no event"
    );
    // corpus growth: a new document with a new pipeline
    let c = &ws.corpus_dir;
    std::fs::write(
        c.join("docs").join("tk-2031.md"),
        "Source: ticket\n\nSee /builds/HarborLedgerService in 2031.\n",
    )
    .unwrap_or_default();
    let mut man: Value =
        serde_json::from_str(&std::fs::read_to_string(c.join("manifest.json")).unwrap_or_default())
            .unwrap_or_default();
    man["tk-2031"] = json!({"file": "tk-2031.md"});
    std::fs::write(c.join("manifest.json"), man.to_string()).unwrap_or_default();
    let e2 = apply(&ws, &st, None).unwrap_or_else(|e| unreachable!("{}", e.message));
    assert_eq!(e2["entities"], json!(1), "{e2}");
    let id2 = e2["event_id"].as_str().unwrap_or("").to_string();
    assert_eq!(load(&ws.corpus_dir).entities.len(), n1 + 1);
    // undo the first: the second stays
    undo(&ws, &id1).unwrap_or_else(|e| unreachable!("{}", e.message));
    let p = load(&ws.corpus_dir);
    assert_eq!(p.entities.len(), 1);
    assert!(p.get("anchor:build:harborledgerservice").is_some());
    for bad in [id1.as_str(), "anc-000000000000000000000000", "../events/x"] {
        assert_eq!(
            undo(&ws, bad).map_err(|e| e.code).err(),
            Some(ErrorCode::NotFound),
            "{bad}"
        );
    }
    undo(&ws, &id2).unwrap_or_else(|e| unreachable!("{}", e.message));
    assert!(load(&ws.corpus_dir).is_empty());
    assert!(!dir(&ws.corpus_dir).join("docs.json").exists());
    assert_eq!(tks_store::statedump::dump_text(&st).unwrap_or_default(), before);
    let l = list(&ws).unwrap_or_default();
    assert_eq!(
        l["events"]
            .as_array()
            .map_or(0, |a| a.iter().filter(|e| e["state"] == "undone").count()),
        2
    );
    // policy off: no apply, and a sidecar written earlier is ignored by the read side
    let (_d2, ws2) = temp_ws(Some("provisional"));
    let st2 = ro(&ws2);
    apply(&ws2, &st2, None).unwrap_or_else(|e| unreachable!("{}", e.message));
    std::fs::write(
        ws2.root
            .as_ref()
            .map(|r| r.join("workspace.json"))
            .unwrap_or_default(),
        json!({"policies": {"poc": {"entities": {"anchors": "off"}}}}).to_string(),
    )
    .unwrap_or_default();
    assert_eq!(
        apply(&ws2, &st2, None).map_err(|e| e.code).err(),
        Some(ErrorCode::InvalidPolicy)
    );
    let mut res = json!({"matches": []});
    let args: Map<String, Value> = [("text".to_string(), json!("OrchardFeedService"))]
        .into_iter()
        .collect();
    augment_search(ws2.root.as_deref(), &ws2.corpus_dir, &args, &[], &mut res);
    assert!(res.get("provisional").is_none(), "{res}");
}

/// R5-3 `class_provisional_page_offers_promotion`: the page of every provisional kind (by its id and by one of its forms) offers the
/// promote path with the anchor's own type (`new:<Type>:<id>`), never the surface page's `new:Concept` default; a ticket or work item
/// is typed Concept, also when an older event typed it Project. Near misses: a registry entity's page and a phrase no anchor holds keep
/// their pages (no promote suggestion, no provisional block).
#[test]
fn class_provisional_page_offers_promotion() {
    tks_site::with_site(test_site(), class_provisional_page_offers_promotion_body);
}

fn class_provisional_page_offers_promotion_body() {
    let (_d, ws) = temp_ws(None);
    let c = &ws.corpus_dir;
    // more kinds: a ticket, a team queue, a channel, written in a ticket and a chat
    std::fs::write(
        c.join("docs").join("tk-20300202-01.md"),
        "Source: ticket\nSubject: feed lag\nDate: 2030-02-02\nAssignee: orchard-ops-primary\n\nSee https://tickets.example.net/T583920174 and ticket T583920175.\n",
    )
    .unwrap_or_default();
    std::fs::write(
        c.join("docs").join("sl-20310303-01.md"),
        "Source: slack\nChannel: #orchard-feed\nDate: 2031-03-03\n\nticket T583920174 again.\n",
    )
    .unwrap_or_default();
    let mut man: Value =
        serde_json::from_str(&std::fs::read_to_string(c.join("manifest.json")).unwrap_or_default())
            .unwrap_or_default();
    man["tk-20300202-01"] = json!({"file": "tk-20300202-01.md", "date": "2030-02-02"});
    man["sl-20310303-01"] = json!({"file": "sl-20310303-01.md", "date": "2031-03-03"});
    std::fs::write(c.join("manifest.json"), man.to_string()).unwrap_or_default();
    let st = ro(&ws);
    apply(&ws, &st, None).unwrap_or_else(|e| unreachable!("{}", e.message));
    let prov = tks_engine::read::provenance_of(&st).unwrap_or_else(|_| unreachable!());
    let rt = tks_engine::read::Retriever::new(&st, Some(c), &prov).unwrap_or_else(|_| unreachable!());
    let get = |args: Value| -> Value {
        let a = args.as_object().cloned().unwrap_or_default();
        read::augment(
            "entities.get",
            ws.root.as_deref(),
            c,
            &a,
            &rt,
            tks_history::entities_get(&rt, &a),
        )
        .unwrap_or_else(|e| json!({"error": e.message}))
    };
    // (lookup, type)
    for (args, ty) in [
        (json!({"entity_id": "anchor:ticket:t583920174"}), "Concept"),
        (json!({"surface": "T583920175"}), "Concept"),
        (json!({"surface": "RV-7712101"}), "Concept"),
        (json!({"surface": "Tamsin Velbrook"}), "Person"),
        (json!({"entity_id": "anchor:build:orchardfeedservice"}), "Service"),
        (json!({"surface": "orchard-ops-primary"}), "Team"),
        (json!({"surface": "#orchard-feed"}), "Concept"),
    ] {
        let p = get(args.clone());
        assert_eq!(p["provisional"]["type"], json!(ty), "{args}: {p}");
        let action = p["suggest"]["args"]["action"].as_str().unwrap_or("");
        assert!(action.starts_with(&format!("new:{ty}:")), "{args}: {action}");
        assert!(
            p["suggest"]["cli"]
                .as_str()
                .unwrap_or("")
                .contains(&format!(" new {ty} ")),
            "{args}: {}",
            p["suggest"]
        );
    }
    // near misses
    for args in [json!({"entity_id": "orchard"}), json!({"surface": "heater"})] {
        let p = get(args.clone());
        assert!(p.get("provisional").is_none(), "{args}: {p}");
        assert!(
            !p["suggest"]["why"].as_str().unwrap_or("").contains("provisional"),
            "{args}: {p}"
        );
    }
    // an event written before R5-3 typed tickets and work items Project: they read as Concept, other kinds keep their type
    let ev = dir(c).join("events").join("anc-0000000000000000000000r5.json");
    std::fs::write(
        &ev,
        json!({"event_id": "anc-0000000000000000000000r5", "entities": [
            {"entity_id": "anchor:ticket:w100200300", "type": "Project", "name": "W100200300", "kinds": ["ticket"], "aliases": ["W100200300"]},
            {"entity_id": "anchor:work_item:qrx-410001", "type": "Project", "name": "QRX-410001", "kinds": ["work_item"], "aliases": ["QRX-410001"]},
            {"entity_id": "anchor:acronym:hmp", "type": "Project", "name": "Harbor Migration Program", "kinds": ["acronym"], "aliases": ["HMP"]}],
            "aliases": []})
        .to_string(),
    )
    .unwrap_or_default();
    let p = load(c);
    for (id, ty) in [
        ("anchor:ticket:w100200300", "Concept"),
        ("anchor:work_item:qrx-410001", "Concept"),
        ("anchor:acronym:hmp", "Project"),
    ] {
        assert_eq!(p.get(id).map(|e| e["type"].clone()), Some(json!(ty)), "{id}");
    }
}

/// WP2-2 (HR-0, class `an old possible_hr flag withholds nothing`): a manifest entry flagged `possible_hr` before HR-0 gives anchor
/// evidence like any other document, and no anchor or plan count carries `hr_only`. Variants: mail, ticket, meeting, design and chat
/// documents; every document of the anchor flagged, one of three, the flag beside other flags, the flag on a document that is not the
/// first; near-misses: an unflagged corpus gives the same anchors and quotes (the flag changes nothing), and evidence stays capped at 3
/// as flagged documents are added (corpus growth).
#[test]
#[allow(clippy::too_many_lines)] // a table of synthetic variants
fn class_old_possible_hr_flag_withholds_nothing() {
    let kinds = [
        (
            "em",
            "email",
            "--- Quarrie, Odalys <odquar@example.org> @ {y}-03-02T09:00:00Z\n",
        ),
        ("tk", "ticket", "Ticket V3{i}881 correspondence\n"),
        (
            "ms",
            "meeting-summary",
            "Meeting summary, attendees Odalys Quarrie\n",
        ),
        ("bu", "design", "## Design: rollout\n"),
        ("sl", "slack", "<odquar> {y}-03-02 09:00\n"),
    ];
    // (variant, number of documents, which are flagged, the other flags)
    let variants: [(&str, usize, &[usize], &[&str]); 6] = [
        ("all flagged", 3, &[0, 1, 2], &[]),
        ("one of three", 3, &[1], &[]),
        ("beside other flags", 3, &[0, 2], &["sensitive", "draft"]),
        ("not the first", 4, &[2, 3], &[]),
        ("unflagged near-miss", 3, &[], &[]),
        ("growth", 9, &[0, 1, 2, 3, 4, 5, 6, 7, 8], &[]),
    ];
    for (vi, (name, n, flagged, other)) in variants.iter().enumerate() {
        let dir = tempfile::tempdir().unwrap_or_else(|_| unreachable!());
        let c = dir.path().join("corpus");
        std::fs::create_dir_all(c.join("docs")).unwrap_or_else(|_| unreachable!());
        let mut man = serde_json::Map::new();
        for i in 0..*n {
            let (pre, src, head) = kinds[(i + vi) % kinds.len()];
            let y = 2029 + (i % 3);
            let id = format!("{pre}-{y}0302-{i:02}");
            let head = head.replace("{y}", &y.to_string()).replace("{i}", &i.to_string());
            let text = format!(
                "Source: {src}\nSubject: Pellucid rollout {y}\nDate: {y}-03-02\n\n{head}\
                 The Pellucid Export Gateway (PEG) cutover follows the RV-5530{i:02}1 review.\n"
            );
            std::fs::write(c.join("docs").join(format!("{id}.md")), text).unwrap_or_else(|_| unreachable!());
            let mut flags: Vec<&str> = other.to_vec();
            if flagged.contains(&i) {
                flags.push("possible_hr");
            }
            man.insert(
                id.clone(),
                json!({"file": format!("{id}.md"), "date": format!("{y}-03-02"), "flags": flags}),
            );
        }
        std::fs::write(c.join("manifest.json"), Value::Object(man.clone()).to_string())
            .unwrap_or_else(|_| unreachable!());
        let docs = load_docs(&c).unwrap_or_else(|e| unreachable!("{}", e.message));
        assert_eq!(docs.len(), *n, "{name}");
        let sc = scan(&docs, &[], &[], &cfg(&[]));
        // the same corpus with every flag removed: the anchors, their documents and their quotes are equal
        let mut plain = man.clone();
        for v in plain.values_mut() {
            v["flags"] = json!([]);
        }
        std::fs::write(c.join("manifest.json"), Value::Object(plain).to_string())
            .unwrap_or_else(|_| unreachable!());
        let bare = scan(&load_docs(&c).unwrap_or_default(), &[], &[], &cfg(&[]));
        assert_eq!(sc.anchors, bare.anchors, "{name}: a flag changes nothing");
        // a person named in two or more documents (the multi-document gate): quoted from flagged documents too
        let who = sc.anchors.iter().find(|a| a.entity_id == "anchor:login:odquar");
        if let Some(w) = who {
            assert!(
                !w.evidence.is_empty() && w.evidence.len() <= 3,
                "{name}: {:?}",
                w.evidence
            );
        }
        let items: Vec<&crate::scan::Anchor> =
            sc.anchors.iter().filter(|a| a.kinds[0] == "work_item").collect();
        assert_eq!(items.len(), *n, "{name}");
        for a in &items {
            assert_eq!(
                a.evidence.len(),
                1,
                "{name}: {} has its one document as evidence",
                a.entity_id
            );
            assert!(a.evidence[0].1.contains(&a.name), "{name}: {:?}", a.evidence);
        }
        for a in &sc.anchors {
            let j = anchor_json(a);
            assert!(j.get("hr_only").is_none(), "{name}: {j}");
        }
        if *n > 5 {
            // every document flagged: before WP2-2 this anchor had no quote at all
            assert!(who.is_some_and(|w| w.evidence.len() >= 2), "{name}: {who:?}");
        }
        let quoted_flagged = sc
            .anchors
            .iter()
            .flat_map(|a| &a.evidence)
            .filter(|(d, _)| flagged.iter().any(|f| d.ends_with(&format!("-{f:02}"))))
            .count();
        assert!(
            flagged.is_empty() || quoted_flagged >= flagged.len(),
            "{name}: flagged documents are quoted"
        );
    }
}

/// WP3-6 `class_empty_anchor_evidence_is_filled_and_nothing_else`: live provisional entities stored with no evidence (an event the
/// pre-HR-0 scan wrote) get the current scan's evidence through ONE undoable `anchors.evidence` event, and nothing else changes: no
/// new entity or alias, no type, name, alias or document list rewritten. Every kind the fixture holds (login, pipeline, work items),
/// emptied in the stored event; growth: two unrelated documents added before the refresh. Near misses: an entity whose stored
/// evidence is NOT empty keeps it even though the scan now quotes otherwise; an entity the scan no longer finds stays empty and is
/// counted; a retyped entity keeps its stored type; a second refresh writes nothing; `anchors plan` still finds no new entity; undo
/// restores the emptied set exactly.
#[test]
#[allow(clippy::too_many_lines)] // one scenario
fn class_empty_anchor_evidence_is_filled_and_nothing_else() {
    let (_d, ws) = temp_ws(None);
    let st = ro(&ws);
    let r = apply(&ws, &st, None).unwrap_or_else(|e| unreachable!("{}", e.message));
    let ev_id = r["event_id"].as_str().unwrap_or_default().to_string();
    let ev_path = dir(&ws.corpus_dir).join("events").join(format!("{ev_id}.json"));
    let mut ev: Value =
        serde_json::from_str(&std::fs::read_to_string(&ev_path).unwrap_or_default()).unwrap_or_default();
    // the old event: every entity but the first without evidence, one retyped, one the scan will not find
    let ents = ev["entities"].as_array_mut().unwrap_or_else(|| unreachable!());
    assert!(ents.len() >= 5, "{}", ents.len());
    let kept_id = ents[0]["entity_id"].as_str().unwrap_or_default().to_string();
    ents[0]["evidence"] =
        json!([{"doc": "em-20290101-00", "quote": "an older quote the scan does not give"}]);
    for a in ents.iter_mut().skip(1) {
        a["evidence"] = json!([]);
    }
    let retyped = ents[1]["entity_id"].as_str().unwrap_or_default().to_string();
    ents[1]["type"] = json!("Team");
    ents.push(json!({"entity_id": "anchor:acronym:zqv", "type": "Concept", "name": "Zephyr Quill Vault", "kinds": ["acronym"],
                     "aliases": ["Zephyr Quill Vault", "ZQV"], "docs": [], "evidence": []}));
    std::fs::write(&ev_path, ev.to_string()).unwrap_or_default();
    let emptied: BTreeSet<String> = ev["entities"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| a["evidence"].as_array().is_some_and(Vec::is_empty))
        .filter_map(|a| a["entity_id"].as_str().map(str::to_string))
        .collect();
    // growth: unrelated documents
    let c = &ws.corpus_dir;
    let mut man: Value =
        serde_json::from_str(&std::fs::read_to_string(c.join("manifest.json")).unwrap_or_default())
            .unwrap_or_default();
    for (i, y) in [2030, 2031].into_iter().enumerate() {
        let id = format!("ms-{y}0605-0{i}");
        std::fs::write(
            c.join("docs").join(format!("{id}.md")),
            format!("Gorse sync {y}\n\nThe gorse ledger was reconciled.\n"),
        )
        .unwrap_or_default();
        man[&id] = json!({"file": format!("{id}.md"), "date": format!("{y}-06-05")});
    }
    std::fs::write(c.join("manifest.json"), man.to_string()).unwrap_or_default();
    let docs_json = std::fs::read(dir(c).join("docs.json")).unwrap_or_default();
    let snap = |p: &Provisional| -> Vec<(String, Value, Value, Value, Value)> {
        p.entities
            .iter()
            .map(|a| {
                (
                    a["entity_id"].as_str().unwrap_or_default().to_string(),
                    a["type"].clone(),
                    a["name"].clone(),
                    a["aliases"].clone(),
                    a["docs"].clone(),
                )
            })
            .collect()
    };
    let before = load(c);
    let before_snap = snap(&before);
    let plan_before = plan(&ws, &st).unwrap_or_else(|_| unreachable!());

    let p = evidence_plan(&ws, &st).unwrap_or_else(|e| unreachable!("{}", e.message));
    assert_eq!(p["counts"]["empty_evidence"], json!(emptied.len()), "{p}");
    assert_eq!(p["counts"]["fill"], json!(emptied.len() - 1), "{p}");
    assert_eq!(p["counts"]["scan_finds_no_anchor"], json!(1), "{p}");
    let r = evidence_apply(&ws, &st).unwrap_or_else(|e| unreachable!("{}", e.message));
    let fill_id = r["event_id"].as_str().unwrap_or_default().to_string();
    assert!(fill_id.starts_with("anc-"), "{r}");
    let after = load(c);
    let mut bad = Vec::new();
    if snap(&after) != before_snap {
        bad.push("an entity's type, name, aliases or documents changed".to_string());
    }
    if std::fs::read(dir(c).join("docs.json")).unwrap_or_default() != docs_json {
        bad.push("docs.json was rewritten".to_string());
    }
    if after.aliases.len() != before.aliases.len() || after.entities.len() != before.entities.len() {
        bad.push("an entity or alias was added".to_string());
    }
    for a in &after.entities {
        let id = a["entity_id"].as_str().unwrap_or_default();
        let n = a["evidence"].as_array().map_or(0, Vec::len);
        let want_filled = emptied.contains(id) && id != "anchor:acronym:zqv";
        if want_filled && n == 0 {
            bad.push(format!("{id}: still no evidence"));
        }
        if id == "anchor:acronym:zqv" && n != 0 {
            bad.push(format!("{id}: filled though the scan does not find it"));
        }
        if id == kept_id
            && a["evidence"]
                != json!([{"doc": "em-20290101-00", "quote": "an older quote the scan does not give"}])
        {
            bad.push(format!("{id}: stored evidence replaced"));
        }
        if id == retyped && a["type"] != "Team" {
            bad.push(format!("{id}: retyped"));
        }
    }
    let again = evidence_apply(&ws, &st).unwrap_or_else(|_| unreachable!());
    if !again["event_id"].is_null() {
        bad.push(format!("a second refresh wrote {again}"));
    }
    let plan_after = plan(&ws, &st).unwrap_or_else(|_| unreachable!());
    if plan_after["counts"]["new_entities"] != plan_before["counts"]["new_entities"] {
        bad.push(format!(
            "plan changed: {} -> {}",
            plan_before["counts"]["new_entities"], plan_after["counts"]["new_entities"]
        ));
    }
    let listed = list(&ws).unwrap_or_else(|_| unreachable!());
    if !listed["events"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|e| e["event_id"] == json!(fill_id) && e["counts"]["evidence"] == json!(emptied.len() - 1))
    {
        bad.push(format!("the event is not listed with its count: {listed}"));
    }
    undo(&ws, &fill_id).unwrap_or_else(|e| unreachable!("{}", e.message));
    let undone = load(c);
    let ev_of =
        |p: &Provisional| -> Vec<Value> { p.entities.iter().map(|a| a["evidence"].clone()).collect() };
    if ev_of(&undone) != ev_of(&before) || snap(&undone) != before_snap {
        bad.push("undo did not restore the emptied set".to_string());
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The site profile of these tests: the example profile's invented repository, build-pipeline and team-queue paths.
fn test_site() -> tks_site::Site {
    tks_site::Site::example()
}

/// The generic kinds alone: without a site profile no repository path, pipeline path or team-queue path is an anchor, and a
/// ticket's `Assignee:` queue is kind `queue`.
#[test]
fn class_anchor_site_kinds_come_only_from_the_site_profile() {
    let k = crate::scan::KINDS;
    assert!(!k.contains(&"repo") && !k.contains(&"build") && k.contains(&"queue"));
    tks_site::with_site(test_site(), || {
        let all = crate::scan::kinds();
        let pos = |x: &str| all.iter().position(|k| k == x).unwrap_or(99);
        assert!(
            pos("ticket") < pos("repo") && pos("repo") < pos("build") && pos("build") < pos("team_queue")
        );
        assert!(
            !all.iter().any(|k| k == "queue"),
            "queue renamed by queue_kind: {all:?}"
        );
        assert_eq!(crate::scan::queue_kind(), "team_queue");
    });
}
