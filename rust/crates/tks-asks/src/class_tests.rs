//! Class-level regression tests of the derived ask states (DECISIONS AC-1..AC-8; the chat and meeting promises of AC-6..AC-8 are in
//! `class_chat.rs`). Each test builds small synthetic workspaces (invented
//! people, products and documents, years 2029-2031), one per variant, and reads `commitments.asks` from the store as the product does.
//! Every class has variants that differ in wording, names, dates, document kind, thread position and table vs prose, near-misses that
//! must not trigger the rule, and a corpus-growth variant where the class touches retrieval (the answer holds as unrelated documents
//! are added).

#![allow(clippy::too_many_lines, clippy::items_after_statements)] // tables of synthetic variants

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use tks_store::{CommitmentRow, Store};

const READER: &str = "btull";

/// One document of a synthetic world.
#[derive(Clone)]
struct D {
    key: &'static str,
    date: &'static str,
    body: String,
}

/// One stored record.
#[derive(Clone, Default)]
struct R {
    id: &'static str,
    kind: &'static str,
    status: &'static str,
    text: String,
    quote: String,
    doc: &'static str,
    owner: Option<&'static str>,
    owner_surface: Option<&'static str>,
    due: Option<&'static str>,
    /// the phrase the due came from (`due` when unset)
    due_raw: Option<&'static str>,
    stated_by: Option<&'static str>,
    stated_at: Option<&'static str>,
    /// the record's subject (A6-3)
    subject: Option<&'static str>,
}

fn r(id: &'static str, doc: &'static str, text: &str, quote: &str) -> R {
    R {
        id,
        kind: "action",
        status: "open",
        text: text.to_string(),
        quote: quote.to_string(),
        doc,
        owner: Some(READER),
        owner_surface: Some("Brannoc"),
        ..R::default()
    }
}

fn doc(key: &'static str, source: &'static str, date: &'static str, title: &str, body: &str) -> D {
    D {
        key,
        date,
        body: format!("Source: {source}\nSubject: {title}\nDate: {date}\n\n{body}\n"),
    }
}

/// `--- <author> @ <ts>` message blocks, newest first as a pull writes them.
fn thread(msgs: &[(&str, &str, &str)]) -> String {
    let mut m: Vec<&(&str, &str, &str)> = msgs.iter().collect();
    m.sort_by(|a, b| b.1.cmp(a.1));
    m.iter()
        .map(|(a, ts, t)| format!("--- {a} @ {ts}\n{t}\n"))
        .collect::<Vec<_>>()
        .join("\n")
}

struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

const PEOPLE: [(&str, &str, &[&str]); 6] = [
    (READER, "Brannoc Tull", &["Brannoc", "Tull, Brannoc"]),
    ("ymarr", "Ysolde Marr", &["Ysolde", "Marr, Ysolde"]),
    ("crook", "Caspian Rook", &["Caspian", "Rook, Caspian"]),
    ("efyfe", "Elowen Fyfe", &["Elowen", "Fyfe, Elowen"]),
    ("tgale", "Tamsin Gale", &["Tamsin", "Gale, Tamsin"]),
    ("ovance", "Oriel Vance", &["Oriel", "Vance, Oriel"]),
];

fn world(docs: &[D], recs: &[R]) -> World {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let mut pol = tks_workspace::WorkspacePolicies::default();
    pol.auto_promotion.enabled = false;
    pol.owner = Some(READER.to_string());
    let ws = tks_workspace::Workspace::create(&root, Some("t"), Some(pol), None, false, None).unwrap();
    let docs_dir = ws.corpus_dir.join("docs");
    std::fs::create_dir_all(&docs_dir).unwrap();
    let mut manifest = Map::new();
    for d in docs {
        std::fs::write(docs_dir.join(format!("{}.md", d.key)), &d.body).unwrap();
        manifest.insert(
            d.key.to_string(),
            json!({"file": format!("{}.md", d.key), "type": "NOTE", "date": d.date, "source": d.key}),
        );
    }
    std::fs::write(
        ws.corpus_dir.join("manifest.json"),
        Value::Object(manifest).to_string(),
    )
    .unwrap();
    let store = ws.open_store_raw(false).unwrap();
    for (id, name, aliases) in PEOPLE {
        let a: Vec<String> = aliases.iter().map(|x| (*x).to_string()).collect();
        store.add_entity(id, "Person", name, &a).unwrap();
    }
    for x in recs {
        let date = docs
            .iter()
            .find(|d| d.key == x.doc)
            .map_or("2030-01-01", |d| d.date);
        store
            .insert_commitment(&CommitmentRow {
                rec_id: x.id.to_string(),
                kind: x.kind.to_string(),
                text: x.text.clone(),
                owner_surface: x.owner_surface.map(str::to_string),
                owner_entity_id: x.owner.map(str::to_string),
                subject_surface: x.subject.map(str::to_string),
                subject_entity_id: None,
                due: x.due.map(str::to_string),
                due_raw: x.due_raw.or(x.due).map(str::to_string),
                status: x.status.to_string(),
                source_doc: x.doc.to_string(),
                observed_at: json!(date),
                quote: x.quote.clone(),
                extractor_ver: "test".to_string(),
                due_basis: None,
                due_confidence: None,
                due_end: None,
            })
            .unwrap();
        store
            .execute(
                "UPDATE commitments SET stated_by = ?, stated_at = ? WHERE rec_id = ?",
                &[json!(x.stated_by), json!(x.stated_at), json!(x.id)],
            )
            .unwrap();
    }
    snapshot::note_world(&root, docs, recs);
    World { _dir: dir, root }
}

fn provenance_fn(store: &dyn Store) -> tks_store::Result<tks_engine::read::Provenance> {
    let m = tks_autopromote::review::provenance_maps(store)?;
    Ok(tks_engine::read::Provenance {
        facts: m.facts,
        records: m.records,
        entities: m.entities,
    })
}

fn asks_at(root: &Path, as_of: &str, args: &Value) -> Value {
    snapshot::note_read(root, as_of);
    let _ = tks_commitment_fix::register_hooks();
    let _ = tks_engine::read::set_provenance_fn(provenance_fn);
    let ws = tks_workspace::Workspace::open(root, true, None).unwrap();
    let store = ws.open_store_raw(true).unwrap();
    let prov = tks_engine::read::provenance_of(&store).unwrap();
    let rt = tks_engine::read::Retriever::new(&store, Some(&ws.corpus_dir), &prov).unwrap();
    let mut a = args.as_object().cloned().unwrap_or_default();
    a.insert("as_of".into(), json!(as_of));
    crate::commitments_asks(&rt, as_of, &a).unwrap()
}

/// Every ask of the answer (all bands listed), by rec id.
fn all_asks(w: &World, as_of: &str) -> Map<String, Value> {
    let v = asks_at(
        &w.root,
        as_of,
        &json!({"include_done": true, "include_stale": true, "include_involved": true, "limit": 200, "max_bytes": 28000}),
    );
    let mut out = Map::new();
    for x in v["asks"].as_array().unwrap() {
        out.insert(x["rec_id"].as_str().unwrap().to_string(), x.clone());
    }
    out
}

/// A month after the newest document of a variant: every record is recent and stated before it.
fn as_of_for(docs: &[D]) -> String {
    let max = docs.iter().map(|d| d.date).max().unwrap_or("2030-01-01");
    let (y, m): (i32, u32) = (max[..4].parse().unwrap(), max[5..7].parse().unwrap());
    let (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    format!("{y:04}-{m:02}-28")
}

fn band(w: &World, as_of: &str, id: &str) -> String {
    all_asks(w, as_of).get(id).map_or_else(
        || "missing".to_string(),
        |x| x["band"].as_str().unwrap().to_string(),
    )
}

/// Unrelated documents and finished records, to grow the corpus around a variant.
fn growth(n: usize) -> (Vec<D>, Vec<R>) {
    const KEYS: [&str; 40] = [
        "g00", "g01", "g02", "g03", "g04", "g05", "g06", "g07", "g08", "g09", "g10", "g11", "g12", "g13",
        "g14", "g15", "g16", "g17", "g18", "g19", "g20", "g21", "g22", "g23", "g24", "g25", "g26", "g27",
        "g28", "g29", "g30", "g31", "g32", "g33", "g34", "g35", "g36", "g37", "g38", "g39",
    ];
    const IDS: [&str; 40] = [
        "e00", "e01", "e02", "e03", "e04", "e05", "e06", "e07", "e08", "e09", "e10", "e11", "e12", "e13",
        "e14", "e15", "e16", "e17", "e18", "e19", "e20", "e21", "e22", "e23", "e24", "e25", "e26", "e27",
        "e28", "e29", "e30", "e31", "e32", "e33", "e34", "e35", "e36", "e37", "e38", "e39",
    ];
    const THINGS: [&str; 8] = [
        "Quillfeather cache warmup",
        "Marrowgate billing export",
        "Tidewell alarm thresholds",
        "Saltreed onboarding checklist",
        "Brisklane capacity forecast",
        "Ossory backup rotation",
        "Pennant schema migration",
        "Wrenfield access audit",
    ];
    let mut d = Vec::new();
    let mut r0 = Vec::new();
    for i in 0..n.min(40) {
        let thing = THINGS[i % THINGS.len()];
        d.push(doc(
            KEYS[i],
            "meeting-summary",
            "2030-06-20",
            &format!("Sync {i}"),
            &format!("Brannoc Tull joined. {thing} was finished."),
        ));
        r0.push(R {
            id: IDS[i],
            kind: "event",
            status: "done",
            text: format!("The {thing} was completed by the team."),
            quote: format!("{thing} was finished."),
            doc: KEYS[i],
            owner: Some(READER),
            ..R::default()
        });
    }
    (d, r0)
}

#[test]
fn class_done_evidence_closes_ask() {
    let ask_mail = |key: &'static str, date: &'static str, line: &str| {
        doc(
            key,
            "email",
            date,
            "Request",
            &format!("From: Marr, Ysolde <ymarr@example.com>\n\n{line}"),
        )
    };
    // (variant, documents, records, the ask, expected band, expected basis)
    type Case = (
        &'static str,
        Vec<D>,
        Vec<R>,
        &'static str,
        &'static str,
        Option<&'static str>,
    );
    let mut cases: Vec<Case> = Vec::new();
    // 1 prose, mail ask closed by a later meeting summary's finished record of the same item
    cases.push((
        "later meeting record",
        vec![
            ask_mail(
                "m1",
                "2030-03-02",
                "Brannoc, can you approve the Kestrelworks vendor contract renewal by 3/9?",
            ),
            doc(
                "s1",
                "meeting-summary",
                "2030-03-10",
                "Vendor sync",
                "Brannoc Tull approved the Kestrelworks vendor contract renewal.",
            ),
        ],
        vec![
            R {
                due: Some("2030-03-09"),
                ..r(
                    "a1",
                    "m1",
                    "Approve the Kestrelworks vendor contract renewal.",
                    "can you approve the Kestrelworks vendor contract renewal by 3/9?",
                )
            },
            R {
                kind: "event",
                status: "done",
                ..r(
                    "d1",
                    "s1",
                    "Brannoc approved the Kestrelworks vendor contract renewal.",
                    "Brannoc Tull approved the Kestrelworks vendor contract renewal.",
                )
            },
        ],
        "a1",
        "done",
        Some("same_item"),
    ));
    // 2 a shared change identifier, the change merged later (ticket comment, another wording)
    cases.push((
        "shared change id",
        vec![
            ask_mail(
                "m2",
                "2031-01-12",
                "Please review XR-4417203 for the ingest retry change.",
            ),
            doc(
                "t2",
                "ticket",
                "2031-01-20",
                "Ingest retries",
                "XR-4417203 was merged on 2031-01-19.",
            ),
        ],
        vec![
            R {
                due: Some("2031-01-15"),
                ..r(
                    "a2",
                    "m2",
                    "Review XR-4417203 for the ingest retry change.",
                    "Please review XR-4417203 for the ingest retry change.",
                )
            },
            R {
                kind: "event",
                status: "done",
                owner: None,
                owner_surface: None,
                ..r(
                    "d2",
                    "t2",
                    "Change XR-4417203 was merged on 2031-01-19.",
                    "XR-4417203 was merged on 2031-01-19.",
                )
            },
        ],
        "a2",
        "done",
        Some("shared_id"),
    ));
    // 3 a ticket's own closing in a later message of the ticket
    let t3 = thread(&[
        (
            "Gale, Tamsin <tgale@example.com>",
            "2029-05-03T09:00:00Z",
            "Brannoc, please rotate the signing keys on the Larkspur gateway hosts.",
        ),
        (
            "Rook, Caspian <crook@example.com>",
            "2029-05-08T16:00:00Z",
            "The ticket was resolved after the keys were rotated.",
        ),
    ]);
    cases.push((
        "ticket resolved",
        vec![doc("t3", "ticket", "2029-05-08", "Key rotation", &t3)],
        vec![
            R {
                stated_at: Some("2029-05-03"),
                ..r(
                    "a3",
                    "t3",
                    "Rotate the signing keys on the Larkspur gateway hosts.",
                    "Brannoc, please rotate the signing keys on the Larkspur gateway hosts.",
                )
            },
            R {
                kind: "event",
                status: "done",
                owner: None,
                owner_surface: None,
                stated_at: Some("2029-05-08"),
                ..r(
                    "d3",
                    "t3",
                    "The ticket was resolved after the keys were rotated.",
                    "The ticket was resolved after the keys were rotated.",
                )
            },
        ],
        "a3",
        "done",
        Some("ticket_closed"),
    ));
    // 4 a table row of a later status page
    cases.push((
        "table row",
        vec![
            doc(
                "s4",
                "meeting-summary",
                "2030-09-01",
                "Planning",
                "Brannoc Tull to write the runbook for the Halyard failover drill.",
            ),
            doc(
                "b4",
                "design",
                "2030-09-15",
                "Status",
                "| Item | State |\n|---|---|\n| Runbook for Halyard failover drill | done |",
            ),
        ],
        vec![
            r(
                "a4",
                "s4",
                "Brannoc to write the runbook for the Halyard failover drill.",
                "Brannoc Tull to write the runbook for the Halyard failover drill.",
            ),
            R {
                status: "done",
                ..r(
                    "d4",
                    "b4",
                    "Runbook for Halyard failover drill: done.",
                    "| Runbook for Halyard failover drill | done |",
                )
            },
        ],
        "a4",
        "done",
        Some("same_item"),
    ));
    // 5 the reader's own answer in the thread reports it finished
    let t5 = thread(&[
        (
            "Vance, Oriel <ovance@example.com>",
            "2031-02-02T10:00:00Z",
            "Hi Brannoc,\nCould you close out the Thornbury offboarding request today?",
        ),
        (
            "Tull, Brannoc <btull@example.com>",
            "2031-02-03T08:00:00Z",
            "This has been completed.",
        ),
    ]);
    cases.push((
        "answer says done",
        vec![doc(
            "m5",
            "email",
            "2031-02-03",
            "Offboarding",
            &format!("From: Vance, Oriel <ovance@example.com>\n\n{t5}"),
        )],
        vec![R {
            stated_by: Some("Vance, Oriel"),
            stated_at: Some("2031-02-02"),
            ..r(
                "a5",
                "m5",
                "Close out the Thornbury offboarding request today.",
                "Could you close out the Thornbury offboarding request today?",
            )
        }],
        "a5",
        "done",
        Some("answer_says_done"),
    ));
    // 6 the reader's own finished record in a later document, other wording
    cases.push((
        "own later record",
        vec![
            doc("s6", "meeting-summary", "2029-11-04", "Finance sync", "Brannoc Tull to send the Lumicore budget summary to finance."),
            doc("m6", "email", "2029-11-07", "Budget", "From: Tull, Brannoc <btull@example.com>\n\nI sent the Lumicore budget summary to finance this morning."),
        ],
        vec![
            r("a6", "s6", "Brannoc to send the Lumicore budget summary to finance.", "Brannoc Tull to send the Lumicore budget summary to finance."),
            R { status: "done", ..r("d6", "m6", "Brannoc sent the Lumicore budget summary to finance.", "I sent the Lumicore budget summary to finance this morning.") },
        ],
        "a6",
        "done",
        Some("same_item"),
    ));
    // near-misses: none of these closes the ask
    cases.push((
        "sibling of a template",
        vec![
            ask_mail(
                "m7",
                "2030-03-02",
                "Brannoc, can you approve the Kestrelworks vendor contract renewal by 3/9?",
            ),
            doc(
                "s7",
                "meeting-summary",
                "2030-03-10",
                "Vendor sync",
                "Brannoc Tull approved the Ferrowind vendor contract renewal.",
            ),
        ],
        vec![
            R {
                due: Some("2030-03-09"),
                ..r(
                    "a7",
                    "m7",
                    "Approve the Kestrelworks vendor contract renewal.",
                    "can you approve the Kestrelworks vendor contract renewal by 3/9?",
                )
            },
            R {
                kind: "event",
                status: "done",
                ..r(
                    "d7",
                    "s7",
                    "Brannoc approved the Ferrowind vendor contract renewal.",
                    "Brannoc Tull approved the Ferrowind vendor contract renewal.",
                )
            },
        ],
        "a7",
        "overdue",
        None,
    ));
    cases.push((
        "finished before the ask",
        vec![
            doc(
                "s8",
                "meeting-summary",
                "2030-02-01",
                "Old sync",
                "Brannoc Tull approved the Kestrelworks vendor contract renewal.",
            ),
            ask_mail(
                "m8",
                "2030-03-02",
                "Brannoc, can you approve the Kestrelworks vendor contract renewal by 3/9?",
            ),
        ],
        vec![
            R {
                kind: "event",
                status: "done",
                ..r(
                    "d8",
                    "s8",
                    "Brannoc approved the Kestrelworks vendor contract renewal.",
                    "Brannoc Tull approved the Kestrelworks vendor contract renewal.",
                )
            },
            R {
                due: Some("2030-03-09"),
                ..r(
                    "a8",
                    "m8",
                    "Approve the Kestrelworks vendor contract renewal.",
                    "can you approve the Kestrelworks vendor contract renewal by 3/9?",
                )
            },
        ],
        "a8",
        "overdue",
        None,
    ));
    cases.push((
        "future, not finished",
        vec![
            ask_mail(
                "m9",
                "2030-03-02",
                "Brannoc, can you approve the Kestrelworks vendor contract renewal by 3/9?",
            ),
            doc(
                "s9",
                "meeting-summary",
                "2030-03-10",
                "Vendor sync",
                "The Kestrelworks vendor contract renewal will be approved once legal signs.",
            ),
        ],
        vec![
            R {
                due: Some("2030-03-09"),
                ..r(
                    "a9",
                    "m9",
                    "Approve the Kestrelworks vendor contract renewal.",
                    "can you approve the Kestrelworks vendor contract renewal by 3/9?",
                )
            },
            R {
                kind: "event",
                status: "done",
                ..r(
                    "d9",
                    "s9",
                    "The Kestrelworks vendor contract renewal will be approved once legal signs.",
                    "The Kestrelworks vendor contract renewal will be approved once legal signs.",
                )
            },
        ],
        "a9",
        "overdue",
        None,
    ));
    cases.push((
        "someone else's record elsewhere",
        vec![
            ask_mail(
                "m10",
                "2030-03-02",
                "Brannoc, can you approve the Kestrelworks vendor contract renewal by 3/9?",
            ),
            doc(
                "s10",
                "meeting-summary",
                "2030-03-10",
                "Other team",
                "Caspian Rook approved the Kestrelworks vendor contract renewal for his team.",
            ),
        ],
        vec![
            R {
                due: Some("2030-03-09"),
                ..r(
                    "a10",
                    "m10",
                    "Approve the Kestrelworks vendor contract renewal.",
                    "can you approve the Kestrelworks vendor contract renewal by 3/9?",
                )
            },
            R {
                kind: "event",
                status: "done",
                owner: Some("crook"),
                owner_surface: Some("Caspian"),
                ..r(
                    "d10",
                    "s10",
                    "Caspian approved the Kestrelworks vendor contract renewal.",
                    "Caspian Rook approved the Kestrelworks vendor contract renewal for his team.",
                )
            },
        ],
        "a10",
        "overdue",
        None,
    ));
    cases.push((
        "same meeting, no later message",
        vec![doc("s11", "meeting-summary", "2030-04-01", "Sync", "Brannoc Tull to write the runbook for the Halyard failover drill. The runbook for the Halyard failover drill was finished.")],
        vec![
            r("a11", "s11", "Brannoc to write the runbook for the Halyard failover drill.", "Brannoc Tull to write the runbook for the Halyard failover drill."),
            R { kind: "event", status: "done", ..r("d11", "s11", "The runbook for the Halyard failover drill was finished.", "The runbook for the Halyard failover drill was finished.") },
        ],
        "a11",
        "undated",
        None,
    ));
    cases.push((
        "shared id, still waiting",
        vec![
            ask_mail(
                "m12",
                "2031-01-12",
                "Please review XR-4417203 for the ingest retry change.",
            ),
            doc(
                "t12",
                "ticket",
                "2031-01-20",
                "Ingest retries",
                "XR-4417203 is not yet merged; pending review.",
            ),
        ],
        vec![
            R {
                due: Some("2031-01-15"),
                ..r(
                    "a12",
                    "m12",
                    "Review XR-4417203 for the ingest retry change.",
                    "Please review XR-4417203 for the ingest retry change.",
                )
            },
            R {
                kind: "event",
                status: "done",
                owner: None,
                owner_surface: None,
                ..r(
                    "d12",
                    "t12",
                    "XR-4417203 is not yet merged, pending review.",
                    "XR-4417203 is not yet merged; pending review.",
                )
            },
        ],
        "a12",
        "overdue",
        None,
    ));
    let mut fired = 0;
    for (name, docs, recs, ask, want, basis) in &cases {
        for grow in [0usize, 30] {
            let (gd, gr) = growth(grow);
            let mut d = docs.clone();
            d.extend(gd);
            let mut rs = recs.clone();
            rs.extend(gr);
            let w = world(&d, &rs);
            let all = all_asks(&w, &as_of_for(docs));
            let x = all
                .get(*ask)
                .unwrap_or_else(|| panic!("{name}: {ask} not listed: {:?}", all.keys().collect::<Vec<_>>()));
            let got = x["band"].as_str().unwrap();
            let open_band = ["overdue", "undated", "stale"].contains(want);
            assert!(
                if open_band {
                    ["overdue", "undated", "stale"].contains(&got)
                } else {
                    got == *want
                },
                "{name} (+{grow} docs): band {got}, want {want}: {x}"
            );
            if let Some(b) = basis {
                assert_eq!(x["closure"]["basis"], json!(b), "{name}: {x}");
                assert_eq!(x["closure"]["derived"], json!(true), "{name}");
                assert!(
                    x["closure"]["doc_id"].is_string() && x["closure"]["date"].is_string(),
                    "{name}: provenance {x}"
                );
                assert_eq!(x["status"], json!("open"), "{name}: the stored status is kept");
                fired += 1;
            }
        }
    }
    assert_eq!(fired, 12);
}

#[test]
fn class_not_mine_routes_to_involves() {
    let ms = |key: &'static str, date: &'static str, body: &str| {
        doc(
            key,
            "meeting-summary",
            date,
            "Team sync",
            &format!("Brannoc Tull, Ysolde Marr and Caspian Rook attended.\n\n{body}"),
        )
    };
    let other = |id: &'static str, key: &'static str, who: &'static str, eid: &'static str, text: &str| R {
        owner: Some(eid),
        owner_surface: Some(who),
        ..r(id, key, text, text)
    };
    // (variant, document, record, expected reason or None = stays the reader's)
    let cases: Vec<(&str, D, R, Option<&str>)> = vec![
        (
            "counterpart, with the reader",
            ms(
                "n1",
                "2030-05-04",
                "Ysolde to discuss the Pellucid rollout with Brannoc.",
            ),
            other(
                "i1",
                "n1",
                "Ysolde",
                "ymarr",
                "Ysolde to discuss the Pellucid rollout with Brannoc.",
            ),
            Some("counterpart"),
        ),
        (
            "counterpart, the reader as a role in brackets",
            ms(
                "n2",
                "2029-08-11",
                "Caspian will check with his manager (Brannoc) on approval to pause the Ivyreach backfill.",
            ),
            other(
                "i2",
                "n2",
                "Caspian",
                "crook",
                "Caspian will check with his manager (Brannoc) on approval to pause the Ivyreach backfill.",
            ),
            Some("counterpart"),
        ),
        (
            "group: all contributors",
            ms(
                "n3",
                "2031-03-02",
                "All contributors were asked to finalize their sections of the Saffron review by Friday.",
            ),
            R {
                owner: None,
                owner_surface: None,
                ..r(
                    "i3",
                    "n3",
                    "All contributors were asked to finalize their sections of the Saffron review by Friday.",
                    "All contributors were asked to finalize their sections of the Saffron review by Friday.",
                )
            },
            Some("group"),
        ),
        (
            "group: everyone",
            ms(
                "n4",
                "2030-10-06",
                "Everyone should submit the Gorse survey before the offsite.",
            ),
            R {
                owner: None,
                owner_surface: None,
                ..r(
                    "i4",
                    "n4",
                    "Everyone should submit the Gorse survey before the offsite.",
                    "Everyone should submit the Gorse survey before the offsite.",
                )
            },
            Some("group"),
        ),
        (
            "group: each attendee, table",
            ms(
                "n5",
                "2029-12-01",
                "| Action | Owner |\n|---|---|\n| Each attendee will review the Wexcombe charter | all |",
            ),
            R {
                owner: None,
                owner_surface: None,
                ..r(
                    "i5",
                    "n5",
                    "Each attendee will review the Wexcombe charter.",
                    "Each attendee will review the Wexcombe charter",
                )
            },
            Some("group"),
        ),
        (
            "no owner yet",
            ms(
                "n6",
                "2030-01-15",
                "Pick up the Ardent monitoring design (owner TBD).",
            ),
            r(
                "i6",
                "n6",
                "Pick up the Ardent monitoring design (owner TBD).",
                "Pick up the Ardent monitoring design (owner TBD).",
            ),
            Some("no_owner"),
        ),
        // near-misses: the reader is the one acting, or a role the reader holds is asked
        (
            "reader is the subject",
            ms(
                "n7",
                "2030-05-04",
                "Brannoc to discuss the Pellucid rollout with Ysolde.",
            ),
            r(
                "i7",
                "n7",
                "Brannoc to discuss the Pellucid rollout with Ysolde.",
                "Brannoc to discuss the Pellucid rollout with Ysolde.",
            ),
            None,
        ),
        (
            "asked of the reader",
            ms(
                "n8",
                "2030-05-04",
                "Ysolde asked Brannoc to review the Pellucid rollout plan.",
            ),
            r(
                "i8",
                "n8",
                "Ysolde asked Brannoc to review the Pellucid rollout plan.",
                "Ysolde asked Brannoc to review the Pellucid rollout plan.",
            ),
            None,
        ),
        (
            "both of two",
            ms(
                "n9",
                "2030-05-04",
                "Both agreed to draft the Pellucid rollout memo.",
            ),
            R {
                owner: None,
                owner_surface: None,
                ..r(
                    "i9",
                    "n9",
                    "Both agreed to draft the Pellucid rollout memo.",
                    "Both agreed to draft the Pellucid rollout memo.",
                )
            },
            None,
        ),
        (
            "fallback owner stays the reader's",
            ms(
                "n10",
                "2031-04-04",
                "Brannoc will take the Quarry batch design if no other engineer is available.",
            ),
            r(
                "i10",
                "n10",
                "Brannoc will take the Quarry batch design if no other engineer is available.",
                "Brannoc will take the Quarry batch design if no other engineer is available.",
            ),
            None,
        ),
    ];
    for (name, d, rec, want) in &cases {
        let w = world(std::slice::from_ref(d), std::slice::from_ref(rec));
        let as_of = as_of_for(std::slice::from_ref(d));
        let all = all_asks(&w, &as_of);
        let x = all.get(rec.id);
        match want {
            Some(reason) => {
                let x = x.unwrap_or_else(|| panic!("{name}: not listed with include_involved"));
                assert_eq!(x["band"], json!("involves"), "{name}: {x}");
                assert_eq!(x["involves"]["reason"], json!(reason), "{name}: {x}");
                // the default view leaves it out and says so
                let def = asks_at(&w.root, &as_of, &json!({}));
                assert!(
                    def["asks"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .all(|a| a["rec_id"] != json!(rec.id)),
                    "{name}"
                );
                assert_eq!(def["counts"]["involves"], json!(1), "{name}");
            }
            None => {
                if let Some(x) = x {
                    assert_ne!(x["band"], json!("involves"), "{name}: {x}");
                }
            }
        }
    }
    // the fallback owner is marked conditional
    let w = world(
        std::slice::from_ref(&cases[9].1),
        std::slice::from_ref(&cases[9].2),
    );
    assert_eq!(
        all_asks(&w, &as_of_for(std::slice::from_ref(&cases[9].1)))["i10"]["conditional"],
        json!(true)
    );
}

#[test]
fn class_moved_deadline_supersedes_due() {
    let ms = |key: &'static str, date: &'static str, body: &str| {
        doc(
            key,
            "meeting-summary",
            date,
            "Sync",
            &format!("Brannoc Tull attended.\n\n{body}"),
        )
    };
    let ask = |id: &'static str, key: &'static str, text: &str, due: &'static str| R {
        due: Some(due),
        ..r(id, key, text, text)
    };
    let later = |id: &'static str, key: &'static str, text: &str, due: &'static str| R {
        kind: "milestone",
        status: "planned",
        due: Some(due),
        ..r(id, key, text, text)
    };
    // (variant, docs, records, ask id, expected due)
    type Case = (&'static str, Vec<D>, Vec<R>, &'static str, &'static str);
    let cases: Vec<Case> = vec![
        (
            "moved to",
            vec![
                ms(
                    "p1",
                    "2030-02-01",
                    "Brannoc to ship the Corvid export report by 2/20.",
                ),
                ms(
                    "q1",
                    "2030-02-15",
                    "The Corvid export report deadline moved to 3/6.",
                ),
            ],
            vec![
                ask(
                    "a1",
                    "p1",
                    "Brannoc to ship the Corvid export report by 2/20.",
                    "2030-02-20",
                ),
                later(
                    "l1",
                    "q1",
                    "The Corvid export report deadline moved to 3/6.",
                    "2030-03-06",
                ),
            ],
            "a1",
            "2030-03-06",
        ),
        (
            "extended until",
            vec![
                ms(
                    "p2",
                    "2029-06-01",
                    "Brannoc to finish the Heronsgate access audit by 6/14.",
                ),
                ms(
                    "q2",
                    "2029-06-10",
                    "The Heronsgate access audit was extended until July 2.",
                ),
            ],
            vec![
                ask(
                    "a2",
                    "p2",
                    "Brannoc to finish the Heronsgate access audit by 6/14.",
                    "2029-06-14",
                ),
                later(
                    "l2",
                    "q2",
                    "The Heronsgate access audit was extended until July 2.",
                    "2029-07-02",
                ),
            ],
            "a2",
            "2029-07-02",
        ),
        (
            "pushed out, table row",
            vec![
                ms(
                    "p3",
                    "2031-01-05",
                    "Brannoc to publish the Millrace pricing memo by 1/20.",
                ),
                doc(
                    "q3",
                    "design",
                    "2031-01-18",
                    "Plan",
                    "| Item | Date |\n|---|---|\n| Millrace pricing memo pushed out to 2/3 | 2031-02-03 |",
                ),
            ],
            vec![
                ask(
                    "a3",
                    "p3",
                    "Brannoc to publish the Millrace pricing memo by 1/20.",
                    "2031-01-20",
                ),
                later(
                    "l3",
                    "q3",
                    "Millrace pricing memo pushed out to 2/3.",
                    "2031-02-03",
                ),
            ],
            "a3",
            "2031-02-03",
        ),
        (
            "new due date",
            vec![
                ms(
                    "p4",
                    "2030-08-01",
                    "Brannoc to deliver the Tallis migration runbook by 8/15.",
                ),
                ms(
                    "q4",
                    "2030-08-12",
                    "New due date to deliver the Tallis migration runbook: 8/29.",
                ),
            ],
            vec![
                ask(
                    "a4",
                    "p4",
                    "Brannoc to deliver the Tallis migration runbook by 8/15.",
                    "2030-08-15",
                ),
                later(
                    "l4",
                    "q4",
                    "New due date to deliver the Tallis migration runbook: 8/29.",
                    "2030-08-29",
                ),
            ],
            "a4",
            "2030-08-29",
        ),
        (
            "twice, newest wins",
            vec![
                ms(
                    "p5",
                    "2029-03-01",
                    "Brannoc to sign off the Bramble launch checklist by 3/10.",
                ),
                ms(
                    "q5",
                    "2029-03-08",
                    "Bramble launch checklist sign off moved to 3/17.",
                ),
                ms(
                    "r5",
                    "2029-03-15",
                    "Bramble launch checklist sign off moved to 3/24.",
                ),
            ],
            vec![
                ask(
                    "a5",
                    "p5",
                    "Brannoc to sign off the Bramble launch checklist by 3/10.",
                    "2029-03-10",
                ),
                later(
                    "l5",
                    "q5",
                    "Bramble launch checklist sign off moved to 3/17.",
                    "2029-03-17",
                ),
                later(
                    "m5",
                    "r5",
                    "Bramble launch checklist sign off moved to 3/24.",
                    "2029-03-24",
                ),
            ],
            "a5",
            "2029-03-24",
        ),
        (
            "a later reply in the thread",
            {
                let t = thread(&[
                    (
                        "Marr, Ysolde <ymarr@example.com>",
                        "2030-11-02T09:00:00Z",
                        "Brannoc, can you send the Sorrel vendor shortlist by 11/9?",
                    ),
                    (
                        "Marr, Ysolde <ymarr@example.com>",
                        "2030-11-06T09:00:00Z",
                        "Update: the Sorrel vendor shortlist can wait, please send it by 11/16 instead.",
                    ),
                ]);
                vec![doc("p6", "email", "2030-11-06", "Shortlist", &t)]
            },
            vec![
                R {
                    stated_at: Some("2030-11-02"),
                    quote: "Brannoc, can you send the Sorrel vendor shortlist by 11/9?".into(),
                    ..ask(
                        "a6",
                        "p6",
                        "Send the Sorrel vendor shortlist by 11/9.",
                        "2030-11-09",
                    )
                },
                R {
                    stated_at: Some("2030-11-06"),
                    kind: "action",
                    status: "open",
                    quote: "Update: the Sorrel vendor shortlist can wait, please send it by 11/16 instead."
                        .into(),
                    ..later(
                        "l6",
                        "p6",
                        "Send the Sorrel vendor shortlist by 11/16.",
                        "2030-11-16",
                    )
                },
            ],
            "a6",
            "2030-11-16",
        ),
        // near-misses
        (
            "not moved",
            vec![
                ms(
                    "p7",
                    "2030-02-01",
                    "Brannoc to ship the Corvid export report by 2/20.",
                ),
                ms(
                    "q7",
                    "2030-02-15",
                    "The Corvid export report deadline was not moved to 3/6.",
                ),
            ],
            vec![
                ask(
                    "a7",
                    "p7",
                    "Brannoc to ship the Corvid export report by 2/20.",
                    "2030-02-20",
                ),
                later(
                    "l7",
                    "q7",
                    "The Corvid export report deadline was not moved to 3/6.",
                    "2030-03-06",
                ),
            ],
            "a7",
            "2030-02-20",
        ),
        (
            "a sibling item moved",
            vec![
                ms(
                    "p8",
                    "2030-02-01",
                    "Brannoc to ship the Corvid export report by 2/20.",
                ),
                ms(
                    "q8",
                    "2030-02-15",
                    "The Wrenmoor export report deadline moved to 3/6.",
                ),
            ],
            vec![
                ask(
                    "a8",
                    "p8",
                    "Brannoc to ship the Corvid export report by 2/20.",
                    "2030-02-20",
                ),
                later(
                    "l8",
                    "q8",
                    "The Wrenmoor export report deadline moved to 3/6.",
                    "2030-03-06",
                ),
            ],
            "a8",
            "2030-02-20",
        ),
        (
            "moved before the ask",
            vec![
                ms(
                    "q9",
                    "2030-01-15",
                    "The Corvid export report deadline moved to 1/30.",
                ),
                ms(
                    "p9",
                    "2030-02-01",
                    "Brannoc to ship the Corvid export report by 2/20.",
                ),
            ],
            vec![
                later(
                    "l9",
                    "q9",
                    "The Corvid export report deadline moved to 1/30.",
                    "2030-01-30",
                ),
                ask(
                    "a9",
                    "p9",
                    "Brannoc to ship the Corvid export report by 2/20.",
                    "2030-02-20",
                ),
            ],
            "a9",
            "2030-02-20",
        ),
        (
            "an event with a date",
            vec![
                ms(
                    "p10",
                    "2030-02-01",
                    "Brannoc to ship the Corvid export report by 2/20.",
                ),
                ms(
                    "q10",
                    "2030-02-15",
                    "The Corvid export report review moved to the 3/6 offsite.",
                ),
            ],
            vec![
                ask(
                    "a10",
                    "p10",
                    "Brannoc to ship the Corvid export report by 2/20.",
                    "2030-02-20",
                ),
                R {
                    kind: "event",
                    ..later(
                        "l10",
                        "q10",
                        "The Corvid export report review moved to the 3/6 offsite.",
                        "2030-03-06",
                    )
                },
            ],
            "a10",
            "2030-02-20",
        ),
    ];
    for (k, (name, docs, recs, id, want)) in cases.iter().enumerate() {
        for grow in [0usize, 30] {
            let (gd, gr) = growth(grow);
            let mut d = docs.clone();
            d.extend(gd);
            let mut rs = recs.clone();
            rs.extend(gr);
            let w = world(&d, &rs);
            let all = all_asks(&w, &as_of_for(docs));
            let x = all.get(*id).unwrap_or_else(|| panic!("{name}: {id} not listed"));
            assert_eq!(x["due"], json!(want), "{name} (+{grow}): {x}");
            let moved = x.get("due_history").and_then(Value::as_array);
            if k < 6 {
                let h = moved.unwrap_or_else(|| panic!("{name}: no due history"));
                assert!(h.len() >= 2, "{name}: history {h:?}");
                assert_eq!(
                    h.last().unwrap()["due"],
                    json!(want),
                    "{name}: the newest is last"
                );
                assert!(
                    h.iter().all(|e| e["doc_id"].is_string() && e["date"].is_string()),
                    "{name}: provenance"
                );
            } else {
                assert!(moved.is_none(), "{name}: a near-miss moves nothing: {x}");
            }
        }
    }
}

#[test]
fn class_asks_total_matches_listed_rows() {
    // the store-backed answer: the listed bands sum to the total, and the header's breakdown names only them
    let docs = vec![doc(
        "w1",
        "meeting-summary",
        "2029-12-01",
        "Planning",
        "Brannoc Tull attended.",
    )];
    const IDS: [&str; 9] = ["k0", "k1", "k2", "k3", "k4", "k5", "k6", "k7", "k8"];
    const DUES: [Option<&str>; 5] = [
        Some("2029-12-10"),
        None,
        Some("2030-03-01"),
        Some("2029-12-20"),
        None,
    ];
    let recs: Vec<R> = IDS
        .iter()
        .enumerate()
        .map(|(i, id)| R {
            due: DUES[i % DUES.len()],
            status: if i % 4 == 3 { "done" } else { "open" },
            ..r(
                id,
                "w1",
                &format!("Brannoc to finish part {i} of the Glimmerdale plan."),
                &format!("part {i} of the Glimmerdale plan"),
            )
        })
        .collect();
    let w = world(&docs, &recs);
    for flags in [
        json!({}),
        json!({"include_done": true}),
        json!({"include_done": true, "include_stale": true, "include_involved": true}),
    ] {
        let first = asks_at(&w.root, "2030-01-05", &flags);
        let total = first["total"].as_u64().unwrap();
        let listed: Vec<String> = first["listed"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b.as_str().unwrap().to_string())
            .collect();
        let by_band: u64 = listed.iter().map(|b| first["counts"][b].as_u64().unwrap()).sum();
        assert_eq!(by_band, total, "{flags}: the listed bands sum to the total");
        let text = crate::format_asks(&first);
        let head = text.lines().next().unwrap();
        let nums: u64 = head
            .split(": ")
            .nth(1)
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .split(", ")
            .filter_map(|p| p.split(' ').next()?.parse::<u64>().ok())
            .sum();
        assert_eq!(nums, total, "{head}");
        assert!(head.starts_with(&format!("{total} ask(s)")), "{head}");
    }
    assert_eq!(band(&w, "2030-01-05", "k3"), "done");
}

/// The pure view over synthetic rows: whatever the page size, byte budget and flags, walking the cursor lists every ask of `total`
/// once, and the listed bands' counts sum to `total`.
#[test]
fn class_asks_cursor_walk_lists_total() {
    use std::collections::{BTreeMap, BTreeSet};
    let filler =
        "with the full context of the request, the people who need it and the systems it touches ".repeat(2);
    let rows: Vec<Value> = (0..41)
        .map(|i| {
            let due = match i % 5 {
                0 => json!("2030-01-10"),
                1 | 4 => Value::Null,
                2 => json!("2031-12-01"),
                _ => json!("2028-06-02"),
            };
            json!({"rec_id": format!("v{i:02}"), "kind": "action", "status": if i % 7 == 3 { "done" } else { "open" },
                   "text": format!("Do work item {i} of the Pimlott rollout {filler}"), "quote": format!("work item {i} of the Pimlott rollout"),
                   "due": due, "owner_entity_id": READER, "addressee": READER, "role": "addressee",
                   "source_doc": format!("doc{}", i % 3), "observed_at": format!("2030-01-{:02}", 1 + i % 28)})
        })
        .collect();
    let me: BTreeSet<String> = std::iter::once(READER.to_string()).collect();
    let as_of = crate::my_asks::day_number("2030-02-01").unwrap();
    for (done, stale, inv) in [(false, false, false), (true, false, false), (true, true, true)] {
        let mk = |limit: usize, offset: usize, budget: usize| crate::my_asks::Opts {
            include_done: done,
            include_stale: stale,
            include_own: true,
            include_involved: inv,
            include_lapsed: inv,
            include_waiting: inv,
            limit,
            offset,
            budget,
        };
        let total = crate::my_asks::view(&rows, &me, &|s| s == READER, &|_| None, as_of, &mk(30, 0, 12_000))
            ["total"]
            .as_u64()
            .unwrap();
        for limit in [1usize, 2, 3, 5, 8, 13, 30, 200] {
            for budget in [600usize, 2_000, 12_000, 28_000] {
                let mut seen: Vec<String> = Vec::new();
                let mut off = 0usize;
                let mut counts: BTreeMap<String, Value>;
                loop {
                    let p = crate::my_asks::view_with(
                        &rows,
                        &me,
                        &|s| s == READER,
                        &|_| None,
                        as_of,
                        &mk(limit, off, budget),
                        &BTreeMap::new(),
                        &crate::my_asks::NoDerive,
                    );
                    assert_eq!(p["total"].as_u64().unwrap(), total);
                    let page = p["asks"].as_array().unwrap();
                    assert!(
                        !page.is_empty() || total == 0 || off as u64 >= total,
                        "an empty page before the end"
                    );
                    assert!(page.len() <= limit);
                    seen.extend(page.iter().map(|x| x["rec_id"].as_str().unwrap().to_string()));
                    counts = p["counts"].as_object().unwrap().clone().into_iter().collect();
                    let listed: u64 = p["listed"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|b| counts[b.as_str().unwrap()].as_u64().unwrap())
                        .sum();
                    assert_eq!(listed, total);
                    match p["next_cursor"].as_str() {
                        Some(c) => off = c[1..].parse().unwrap(),
                        None => break,
                    }
                }
                let u: BTreeSet<&String> = seen.iter().collect();
                assert_eq!(u.len(), seen.len(), "limit {limit} budget {budget}: no ask twice");
                assert_eq!(
                    seen.len() as u64,
                    total,
                    "limit {limit} budget {budget}: every ask of total ({counts:?})"
                );
            }
        }
    }
}

#[test]
fn class_meeting_marks_partial() {
    let ask_doc = |key: &'static str, date: &'static str, line: &str| {
        doc(
            key,
            "meeting-summary",
            date,
            "Staff sync",
            &format!("Brannoc Tull attended.\n\n{line}"),
        )
    };
    let mtg = |key: &'static str, date: &'static str, title: &str, body: &str| {
        doc(key, "meeting-summary", date, title, body)
    };
    // (variant, ask text, later meeting, partial expected)
    let cases: Vec<(&str, &str, D, bool)> = vec![
        (
            "1:1 by login in the title",
            "Brannoc to get in touch with everyone on the Quorra team before Friday.",
            mtg(
                "x1",
                "2030-04-09",
                "Meeting summary: 1:1 ymarr/btull",
                "Introductory 1:1 about the Quorra team roadmap.",
            ),
            true,
        ),
        (
            "talk to a person",
            "Brannoc to talk to Ysolde about the Larch budget.",
            mtg(
                "x2",
                "2030-04-12",
                "Budget review",
                "Brannoc Tull and Ysolde Marr went through the Larch budget.",
            ),
            true,
        ),
        (
            "sync with a team",
            "Brannoc will sync with the Fernhollow team on the outage review.",
            mtg(
                "x3",
                "2030-04-15",
                "Fernhollow weekly",
                "Attendees: Brannoc Tull, Caspian Rook. The Fernhollow team reviewed the outage.",
            ),
            true,
        ),
        (
            "meet with, table summary",
            "Meet with Caspian to agree the Dunmore cutover plan.",
            mtg(
                "x4",
                "2030-04-20",
                "Cutover",
                "| Attendee | Role |\n|---|---|\n| Brannoc Tull | lead |\n| Caspian Rook | engineer |",
            ),
            true,
        ),
        (
            "check in with",
            "Brannoc to check in with Elowen regarding the Saltash hiring plan.",
            mtg(
                "x5",
                "2030-05-02",
                "Check-in",
                "Brannoc Tull checked in with Elowen Fyfe on hiring.",
            ),
            true,
        ),
        (
            "catch up, later date",
            "Brannoc to catch up with the Ivel team after the launch.",
            mtg(
                "x6",
                "2030-06-30",
                "Ivel retro",
                "Brannoc Tull joined the Ivel team retro.",
            ),
            true,
        ),
        // near-misses
        (
            "meeting before the ask",
            "Brannoc to talk to Ysolde about the Larch budget.",
            mtg(
                "x7",
                "2030-03-01",
                "Budget review",
                "Brannoc Tull and Ysolde Marr went through the Larch budget.",
            ),
            false,
        ),
        (
            "reader not there",
            "Brannoc to talk to Ysolde about the Larch budget.",
            mtg(
                "x8",
                "2030-04-12",
                "Budget review",
                "Ysolde Marr and Caspian Rook went through the Larch budget.",
            ),
            false,
        ),
        (
            "another counterpart",
            "Brannoc to talk to Ysolde about the Larch budget.",
            mtg(
                "x9",
                "2030-04-12",
                "Budget review",
                "Brannoc Tull and Tamsin Gale went through the Larch budget.",
            ),
            false,
        ),
        (
            "no conversation asked",
            "Brannoc to write the Larch budget memo for Ysolde.",
            mtg(
                "x10",
                "2030-04-12",
                "Budget review",
                "Brannoc Tull and Ysolde Marr went through the Larch budget.",
            ),
            false,
        ),
    ];
    for (name, text, later, want) in &cases {
        let docs = vec![ask_doc("q", "2030-04-01", text), later.clone()];
        let w = world(&docs, &[r("p", "q", text, text)]);
        let all = all_asks(&w, "2030-07-15");
        let x = &all["p"];
        let partial = x["closure"]["state"] == json!("partial") || x["progress"]["state"] == json!("partial");
        assert_eq!(partial, *want, "{name}: {x}");
        if *want {
            let c = if x["closure"]["state"] == json!("partial") {
                &x["closure"]
            } else {
                &x["progress"]
            };
            assert_eq!(c["meetings"][0]["doc_id"], json!(later.key), "{name}: provenance");
            assert_ne!(
                x["band"],
                json!("done"),
                "{name}: a meeting is progress, not completion"
            );
        }
    }
}

#[test]
fn class_rules_table() {
    use crate::closure::{
        counterpart_phrase, ids_in, moves_due, says_completed, template_siblings, universal_ask,
    };
    for (t, want) in [
        ("XR-4417203 was merged on 3/4.", true),
        ("The ticket was resolved after the keys were rotated.", true),
        ("Approved and shipped the Wexcombe charter.", true),
        ("This will be closed once the vendor answers.", false),
        ("Not yet merged; pending approval.", false),
        ("Waiting until the review is approved.", false),
    ] {
        assert_eq!(says_completed(t), want, "{t}");
    }
    assert_eq!(
        ids_in("See XR-4417203 and Q12345678; not Q4-2030 or FY-2031."),
        ["Q12345678", "XR-4417203"]
            .iter()
            .map(|s| (*s).to_string())
            .collect()
    );
    for (t, want) in [
        ("The deadline moved to 3/6.", true),
        ("Extended until July 2.", true),
        ("Pushed out to 2/3.", true),
        ("New due date: 8/29.", true),
        ("The deadline was not moved to 3/6.", false),
        ("The review moved quickly.", false),
    ] {
        assert_eq!(moves_due(t), want, "{t}");
    }
    for (t, want) in [
        ("All contributors were asked to finalize their sections.", true),
        ("Everyone should submit the survey.", true),
        ("Each attendee will review the charter.", true),
        ("Both agreed to draft the memo.", false),
        ("Service teams must review their CR.", false),
        ("The team will publish the notes.", false),
    ] {
        assert_eq!(universal_ask(t), want, "{t}");
    }
    for (a, b, want) in [
        (
            "get access to the glowfield accounts",
            "get access to the brindle accounts",
            true,
        ),
        (
            "approve the budget request for Ossory",
            "approve the budget request for Tarn by 3/4",
            true,
        ),
        (
            "review the draft Kiln announcement",
            "review the Kiln postmortem draft",
            true,
        ),
        (
            "review the glowfield threat model by 6/30",
            "reviewed the glowfield threat model on 6/28",
            false,
        ),
        (
            "send the Lumicore budget summary",
            "sent the Lumicore budget summary to finance",
            false,
        ),
        (
            "approve the Kestrel contract",
            "the Kestrel contract was approved",
            false,
        ),
    ] {
        assert_eq!(template_siblings(a, b), want, "{a} / {b}");
    }
    assert_eq!(
        counterpart_phrase("get in touch with everyone on the Quorra team before Friday"),
        "everyone on the Quorra team"
    );
    assert_eq!(counterpart_phrase("talk to Ysolde about the budget"), "Ysolde");
}

#[test]
fn class_false_asks_from_chat_are_not_actions() {
    use crate::closure::not_an_action;
    // (text, quote, reason) variants per class: wording, names, tense, position in a message
    let yes: [(&str, &str, &str); 30] = [
        (
            "Brannoc may build a catalog of the Pellow runbooks.",
            "Maybe I can take this on after the holidays",
            "hedged",
        ),
        (
            "Brannoc might migrate the Oriel cache.",
            "I might take a stab at the cache migration",
            "hedged",
        ),
        (
            "Brannoc could look at the Saltash alarms.",
            "perhaps I'll look at the alarms next sprint",
            "hedged",
        ),
        (
            "Brannoc may draft the Halyard memo.",
            "ok, possibly I could draft the memo",
            "hedged",
        ),
        (
            "Brannoc would clean up the Tarn dashboards.",
            "if I have time I'd clean up the dashboards",
            "hedged",
        ),
        (
            "Brannoc hopes to share the Quorra notes.",
            "hopefully can share the notes soon",
            "hedged",
        ),
        (
            "Brannoc raised RV-4410221 to make the approval step optional.",
            "CR to make the approval step optional",
            "past_event",
        ),
        (
            "Ysolde Marr sent the Pellucid rollout notes to the group.",
            "sent the notes over",
            "past_event",
        ),
        (
            "Brannoc Tull merged the Wexcombe schema fix.",
            "merged the schema fix",
            "past_event",
        ),
        (
            "Caspian shared the Gorse survey results.",
            "here are the survey results",
            "past_event",
        ),
        (
            "Brannoc approved CHG-2210 for the Ardent move.",
            "approved",
            "past_event",
        ),
        (
            "Elowen published the Larch release notes.",
            "release notes are up",
            "past_event",
        ),
        (
            "Brannoc is working to get rid of the Corvid shim so he can iterate faster.",
            "trying to get rid of the shim so I can iterate faster",
            "narration",
        ),
        (
            "Brannoc is trying to reproduce the Tidewell crash.",
            "still trying to reproduce the crash",
            "narration",
        ),
        (
            "Ysolde is working to unblock the Fernhollow build.",
            "working to unblock the build",
            "narration",
        ),
        (
            "Brannoc is hoping to finish the Ivel profile.",
            "I'm hoping to finish the profile",
            "narration",
        ),
        (
            "Caspian is attempting to rerun the Bramble suite.",
            "attempting to rerun the suite",
            "narration",
        ),
        (
            "Brannoc is struggling to get the Sorrel tests green.",
            "struggling to get the tests green",
            "narration",
        ),
        (
            "Brannoc is to open a job req with the new headcount.",
            "basically allows me to open a job req",
            "capability",
        ),
        (
            "Brannoc can now deploy the Millrace stack.",
            "this lets me deploy the stack on my own",
            "capability",
        ),
        (
            "Brannoc can merge without a second review.",
            "the new rule enables us to merge without a second review",
            "capability",
        ),
        (
            "Brannoc can run the backfill.",
            "I can now run the backfill myself",
            "capability",
        ),
        (
            "Brannoc can test against Quarry gamma.",
            "the grant permits us to test against gamma",
            "capability",
        ),
        (
            "Brannoc can file the Thornbury tickets.",
            "makes it possible to file tickets directly",
            "capability",
        ),
        (
            "Brannoc and Ysolde will chat after the meeting.",
            "lets chat after this meeting.",
            "social",
        ),
        (
            "Brannoc and Caspian will catch up later.",
            "catch up later today?",
            "social",
        ),
        (
            "Brannoc will grab coffee with Elowen.",
            "grab coffee tomorrow?",
            "social",
        ),
        (
            "Brannoc will sync with Tamsin.",
            "ok let's sync after the standup",
            "social",
        ),
        (
            "Brannoc and Oriel will talk tomorrow.",
            "can we talk tomorrow",
            "social",
        ),
        ("Brannoc will ping Ysolde.", "I'll ping you after lunch", "social"),
    ];
    for (t, q, want) in yes {
        assert_eq!(not_an_action(t, q), Some(want), "{t} / {q}");
    }
    // near-misses: real commitments and asks in the same wordings
    let no: [(&str, &str); 14] = [
        (
            "Brannoc will build a catalog of the Pellow runbooks.",
            "I will build the catalog this week",
        ),
        (
            "Brannoc will migrate the Oriel cache, maybe Friday.",
            "I'll migrate the cache, maybe Friday",
        ),
        (
            "Brannoc to raise a CR to make the approval step optional.",
            "I will raise a CR to make the approval step optional",
        ),
        (
            "Brannoc to send the Pellucid rollout notes by Friday.",
            "can you send the notes by Friday?",
        ),
        (
            "Brannoc will merge the Wexcombe fix tomorrow.",
            "will merge the fix tomorrow",
        ),
        (
            "Brannoc needs to reproduce the Tidewell crash.",
            "please reproduce the crash before the review",
        ),
        (
            "Brannoc will finish the Ivel profile.",
            "I'll finish the profile by Thursday",
        ),
        (
            "Brannoc to open a job req for the new headcount.",
            "I will open a job req tomorrow",
        ),
        (
            "Brannoc to deploy the Millrace stack.",
            "please deploy the stack today",
        ),
        (
            "Brannoc will chat with Ysolde about the Larch budget.",
            "lets chat about the Larch budget",
        ),
        (
            "Brannoc to sync with Caspian on the outage review.",
            "sync with Caspian on the outage review",
        ),
        (
            "Brannoc to talk to Elowen regarding the hiring plan.",
            "talk to Elowen regarding the hiring plan",
        ),
        (
            "Brannoc to approve CHG-2210 for the Ardent move.",
            "can you approve CHG-2210?",
        ),
        ("Brannoc will look at the Saltash alarms.", "will take a look"),
    ];
    for (t, q) in no {
        assert_eq!(not_an_action(t, q), None, "{t} / {q}");
    }
}

#[test]
fn class_false_asks_leave_the_reader_list() {
    // store-backed: chat documents, the reader's own lines; the false ones are not listed, the real ones are
    let chat = |key: &'static str, date: &'static str, lines: &[(&str, &str, &str)]| {
        let t = thread(lines);
        doc(
            key,
            "slack",
            date,
            "DM",
            &format!("Channel: DM with Ysolde Marr\n\n{t}"),
        )
    };
    let me = "Tull, Brannoc <btull@example.com>";
    let docs = vec![chat(
        "c1",
        "2030-05-06",
        &[
            (
                "Marr, Ysolde <ymarr@example.com>",
                "2030-05-06T09:00:00Z",
                "how is the Corvid shim going?",
            ),
            (
                me,
                "2030-05-06T09:01:00Z",
                "trying to get rid of the shim so I can iterate faster",
            ),
            (
                me,
                "2030-05-06T09:02:00Z",
                "Maybe I can pick up the Pellow catalog in the new year",
            ),
            (me, "2030-05-06T09:03:00Z", "lets chat after this meeting."),
            (
                me,
                "2030-05-06T09:04:00Z",
                "basically allows me to open a job req",
            ),
            (
                me,
                "2030-05-06T09:05:00Z",
                "I will send the Halyard memo by Friday",
            ),
        ],
    )];
    let own = |id: &'static str, text: &str, quote: &str| R {
        stated_by: Some("Tull, Brannoc"),
        stated_at: Some("2030-05-06"),
        ..r(id, "c1", text, quote)
    };
    let recs = vec![
        own(
            "f1",
            "Brannoc is working to get rid of the Corvid shim so he can iterate faster.",
            "trying to get rid of the shim so I can iterate faster",
        ),
        own(
            "f2",
            "Brannoc may build the Pellow catalog.",
            "Maybe I can pick up the Pellow catalog in the new year",
        ),
        own(
            "f3",
            "Brannoc and Ysolde will chat after the meeting.",
            "lets chat after this meeting.",
        ),
        own(
            "f4",
            "Brannoc is to open a job req.",
            "basically allows me to open a job req",
        ),
        own(
            "t1",
            "Brannoc will send the Halyard memo by Friday.",
            "I will send the Halyard memo by Friday",
        ),
    ];
    for grow in [0usize, 30] {
        let (gd, gr) = growth(grow);
        let mut d = docs.clone();
        d.extend(gd);
        let mut rs = recs.clone();
        rs.extend(gr);
        let w = world(&d, &rs);
        let all = all_asks(&w, "2030-06-30");
        for f in ["f1", "f2", "f4"] {
            assert!(!all.contains_key(f), "+{grow}: {f} listed: {}", all[f]);
        }
        // AC-9: social talk is kept, out of the default view (here: no due, so `involves` / `social`)
        assert_eq!(all["f3"]["band"], json!("involves"), "+{grow}: {}", all["f3"]);
        assert_eq!(all["f3"]["involves"]["reason"], json!("social"), "+{grow}");
        assert!(all.contains_key("t1"), "+{grow}: the real commitment is listed");
    }
}

/// AC-9 `class_social_talk_is_kept_out_of_the_default_view`: a topic-less chat or sync the reader proposed (`lets chat after this
/// meeting`) is still a promise to meet. It is never dropped: past its short-horizon window it is `lapsed`, otherwise `involves` with
/// reason `social`; it is counted, it is not in the default view, and `include_lapsed` / `include_involved` list it. Variants: DM,
/// channel and meeting record; dated by a same-day event, a part of tomorrow, a duration, or no due; first, middle and last message.
/// Near-misses: a chat with a topic stays an ordinary ask; a hedge, a finished act, narration and a capability stay out of every view.
#[test]
fn class_social_talk_is_kept_out_of_the_default_view() {
    let me = "Tull, Brannoc <btull@example.com>";
    let other = "Marr, Ysolde <ymarr@example.com>";
    // (doc key, source, title/channel, quote, record text, due, due_raw, expected band at as_of 2030-06-30)
    type Case = (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        Option<&'static str>,
        Option<&'static str>,
        &'static str,
    );
    let cases: [Case; 8] = [
        (
            "s1",
            "slack",
            "DM with Ysolde Marr",
            "lets chat after this meeting.",
            "Brannoc and Ysolde will chat after the meeting.",
            Some("2030-05-06"),
            Some("after this meeting"),
            "lapsed",
        ),
        (
            "s2",
            "slack",
            "#corvid-ops",
            "catch up later today?",
            "Brannoc and Caspian will catch up later today.",
            Some("2030-05-07"),
            Some("later today"),
            "lapsed",
        ),
        (
            "s3",
            "slack",
            "DM with Elowen Pike",
            "grab coffee tomorrow?",
            "Brannoc will grab coffee with Elowen.",
            Some("2030-05-09"),
            Some("tomorrow"),
            "lapsed",
        ),
        (
            "s4",
            "slack",
            "DM with Tamsin Rook",
            "ok let's sync in 10 min",
            "Brannoc will sync with Tamsin.",
            Some("2030-05-10"),
            Some("in 10 min"),
            "lapsed",
        ),
        (
            "s5",
            "slack",
            "DM with Oriel Fane",
            "can we talk tomorrow",
            "Brannoc and Oriel will talk tomorrow.",
            None,
            None,
            "involves",
        ),
        (
            "s6",
            "meeting",
            "Weekly sync",
            "I'll ping you after lunch",
            "Brannoc will ping Ysolde.",
            None,
            None,
            "involves",
        ),
        // still inside the window and the grace days on as_of: not lapsed yet, so `involves`
        (
            "s7",
            "slack",
            "DM with Ysolde Marr",
            "lets chat after standup",
            "Brannoc and Ysolde will chat after standup.",
            Some("2030-06-29"),
            Some("after standup"),
            "involves",
        ),
        // a social line in the middle of a longer DM
        (
            "s8",
            "slack",
            "DM with Caspian Hale",
            "sure, lets chat then",
            "Brannoc and Caspian will chat.",
            None,
            None,
            "involves",
        ),
    ];
    let mut docs = Vec::new();
    let mut recs = Vec::new();
    for (key, src, title, quote, text, due, due_raw, _) in cases {
        let day = due.unwrap_or("2030-05-12");
        let t = thread(&[
            (other, &format!("{day}T09:00:00Z"), "are you around later?"),
            (me, &format!("{day}T09:01:00Z"), quote),
            (other, &format!("{day}T09:02:00Z"), "sounds good"),
        ]);
        let body = if src == "slack" {
            format!("Channel: {title}\n\n{t}")
        } else {
            t
        };
        docs.push(doc(key, src, day, title, &body));
        recs.push(R {
            due,
            due_raw,
            stated_by: Some("Tull, Brannoc"),
            stated_at: Some(day),
            ..r(key, key, text, quote)
        });
    }
    // near-misses: a chat with a topic is an ordinary ask; the other AC-5 classes stay out of every view
    docs.push(doc("n0", "slack", "2030-06-20", "DM with Ysolde Marr", "Channel: DM with Ysolde Marr\n\n--- Tull, Brannoc <btull@example.com> @ 2030-06-20T09:00:00Z\nlets chat about the Larch budget\n"));
    recs.push(R {
        stated_by: Some("Tull, Brannoc"),
        stated_at: Some("2030-06-20"),
        ..r(
            "n1",
            "n0",
            "Brannoc will chat with Ysolde about the Larch budget.",
            "lets chat about the Larch budget",
        )
    });
    recs.push(R {
        stated_by: Some("Tull, Brannoc"),
        stated_at: Some("2030-06-20"),
        ..r(
            "n2",
            "n0",
            "Brannoc may build the Pellow catalog.",
            "Maybe I can pick up the Pellow catalog in the new year",
        )
    });
    recs.push(R {
        stated_by: Some("Tull, Brannoc"),
        stated_at: Some("2030-06-20"),
        ..r(
            "n3",
            "n0",
            "Brannoc raised RV-41 to fix the Wexcombe probe.",
            "raised RV-41 for the probe",
        )
    });
    for grow in [0usize, 30] {
        let (gd, gr) = growth(grow);
        let mut d = docs.clone();
        d.extend(gd);
        let mut rs = recs.clone();
        rs.extend(gr);
        let w = world(&d, &rs);
        let wide = asks_at(
            &w.root,
            "2030-06-30",
            &json!({"include_done": true, "include_stale": true, "include_involved": true, "include_lapsed": true, "limit": 200, "max_bytes": 60000}),
        );
        let by: Map<String, Value> = wide["asks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| (x["rec_id"].as_str().unwrap().to_string(), x.clone()))
            .collect();
        let dflt = asks_at(&w.root, "2030-06-30", &json!({"limit": 200, "max_bytes": 60000}));
        let shown: std::collections::BTreeSet<String> = dflt["asks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["rec_id"].as_str().unwrap().to_string())
            .collect();
        for (key, _, _, _, _, _, _, band) in cases {
            assert_eq!(by[key]["band"], json!(band), "+{grow} {key}: {}", by[key]);
            if band == "involves" {
                assert_eq!(by[key]["involves"]["reason"], json!("social"), "+{grow} {key}");
            }
            assert!(
                !shown.contains(key),
                "+{grow} {key}: social talk in the default view"
            );
        }
        assert!(
            shown.contains("n1"),
            "+{grow}: a chat with a topic is an ordinary ask"
        );
        for k in ["n2", "n3"] {
            assert!(
                !by.contains_key(k),
                "+{grow}: {k} is no action of the reader: {}",
                by[k]
            );
        }
        // counted: the default view's counts hold the social rows it does not list
        let c = &dflt["counts"];
        let n = c["lapsed"].as_u64().unwrap_or(0) + c["involves"].as_u64().unwrap_or(0);
        assert!(n >= 8, "+{grow}: social rows counted: {c}");
    }
}

#[test]
fn class_chat_continuation_closes_ask() {
    // a commitment in one day's chat document, finished in a later day's document of the same channel
    let me = "Tull, Brannoc <btull@example.com>";
    let ch = |key: &'static str, date: &'static str, chan: &str, line: &str| {
        let t = thread(&[(me, &format!("{date}T15:00:00Z"), line)]);
        D {
            key,
            date,
            body: format!("Source: slack\nSubject: DM\nDate: {date}\nChannel: {chan}\n\n{t}\n"),
        }
    };
    // (variant, ask text, finished text, same channel, expected done)
    let cases: Vec<(&str, &str, &str, bool, bool)> = vec![
        (
            "report",
            "Brannoc will prepare a report on how often outages cite the Pellow alarms.",
            "Brannoc analysed the outages and reported that the Pellow alarms are cited twice.",
            true,
            true,
        ),
        (
            "summary",
            "Brannoc will send a summary of the Corvid incidents.",
            "Brannoc wrote up the Corvid incidents summary and posted it.",
            true,
            true,
        ),
        (
            "numbers",
            "Brannoc to confirm the Larch headcount numbers.",
            "Brannoc confirmed the Larch headcount numbers with finance.",
            true,
            true,
        ),
        (
            "list",
            "Brannoc will compile the list of Ivel owners.",
            "Brannoc compiled the Ivel owners list and shared it.",
            true,
            true,
        ),
        (
            "draft",
            "Brannoc will draft the Saltash charter.",
            "Brannoc drafted the Saltash charter and circulated it.",
            true,
            true,
        ),
        (
            "doc",
            "Brannoc to review the Tallis design doc.",
            "Brannoc reviewed the Tallis design doc and left comments.",
            true,
            true,
        ),
        // near-misses
        (
            "two words, same channel",
            "Brannoc will prepare the Pellow numbers.",
            "Brannoc posted the latest Pellow numbers.",
            true,
            true,
        ),
        (
            "two words, another channel",
            "Brannoc will prepare the Pellow numbers.",
            "Brannoc posted the latest Pellow numbers.",
            false,
            false,
        ),
        (
            "another item, same channel",
            "Brannoc will draft the Saltash charter.",
            "Brannoc drafted the Wexcombe charter and circulated it.",
            true,
            false,
        ),
        (
            "one shared word",
            "Brannoc will compile the list of Ivel owners.",
            "Brannoc compiled the Quorra budget.",
            true,
            false,
        ),
    ];
    for (name, ask, done, same, want) in &cases {
        let docs = vec![
            ch("d1", "2030-07-01", "DM with Ysolde Marr", "I will get on it"),
            ch(
                "d2",
                "2030-07-02",
                if *same {
                    "DM with Ysolde Marr"
                } else {
                    "DM with Caspian Rook"
                },
                "done",
            ),
        ];
        let recs = vec![
            R {
                stated_by: Some("Tull, Brannoc"),
                stated_at: Some("2030-07-01"),
                ..r("a", "d1", ask, "I will get on it")
            },
            R {
                status: "done",
                stated_by: Some("Tull, Brannoc"),
                stated_at: Some("2030-07-02"),
                owner: None,
                owner_surface: None,
                ..r("b", "d2", done, "done")
            },
        ];
        for grow in [0usize, 30] {
            let (gd, gr) = growth(grow);
            let mut d = docs.clone();
            d.extend(gd);
            let mut rs = recs.clone();
            rs.extend(gr);
            let w = world(&d, &rs);
            let got = band(&w, "2030-07-30", "a");
            assert_eq!(got == "done", *want, "{name} (+{grow}): {got}");
        }
    }
}

#[path = "class_chat.rs"]
mod chat;

#[path = "class_precision.rs"]
mod precision_cases;

#[path = "class_recall.rs"]
mod recall_cases;

#[path = "class_a6.rs"]
mod a6_cases;

#[path = "class_a6b_view.rs"]
mod a6b_cases;

#[path = "class_aw.rs"]
mod aw_cases;

#[path = "class_ar.rs"]
mod ar_cases;

#[path = "class_co.rs"]
mod co_cases;

#[path = "class_ph.rs"]
mod ph_cases;

/// WP2-1 (class `a future reply does not finish an ask`): a completion verb after a future (`I'll`, `we’ll`, `gonna`, `ill get`) or a
/// contracted negation (`won't`, `hasn't`) is still ahead. It neither makes the reader's answering reply report the work finished
/// (AC-1c, band `answered`, not `done`) nor makes a stored `done` event evidence that closes the ask. Near-misses keep closing it:
/// a finished clause (`was merged`), `already` after the future (`I'll double-check, it's already merged`), the finished word before
/// the future (`Done, I'll ...`).
#[test]
fn class_a_future_reply_does_not_finish_an_ask() {
    use crate::closure::says_completed;
    // the rule itself, both apostrophes, every future and negation form
    for (t, want) in [
        ("I'll get the PR merged tomorrow", false),
        ("We’ll have it deployed by Friday", false),
        ("They'll get it released next week", false),
        ("It’ll be shipped on Monday", false),
        ("Gonna get it shipped", false),
        ("I'm gonna get it merged", false),
        ("ill get it approved after lunch", false),
        ("We're about to get it merged", false),
        ("I will get the PR merged tomorrow", false),
        ("It won't be merged before the freeze", false),
        ("Hasn’t been released yet", false),
        ("We dont have it deployed", false),
        ("I don't think it was merged", false),
        ("So neither project is actually done yet", false),
        ("Is the Brindle change merged yet?", false),
        ("Neither blocker remains; the migration was completed", true),
        ("The PR was merged yesterday", true),
        ("Quorbel change complete: all affected account pairs fixed", true),
        ("The Tessaly agent launched in production at 20%", true),
        ("The incident was resolved with a rollback", true),
        ("A participant resolved 5 missing Wrenmoor alarms", true),
        ("The Ostrander dependency issue has been resolved", true),
        ("The PR was merged", true),
        ("I'll double-check, it's already merged", true),
        ("Done, I'll send the notes too", true),
        ("Merged. I'll watch the canary", true),
        ("Approved and shipped the Wexcombe charter", true),
        ("The illness review was completed", true),
    ] {
        assert_eq!(says_completed(t), want, "{t}");
    }
    // (variant, documents, records, ask, expected band, expected basis)
    type Case = (
        &'static str,
        Vec<D>,
        Vec<R>,
        &'static str,
        &'static str,
        Option<&'static str>,
    );
    let ask = |key: &'static str,
               asker: (&str, &str),
               date: &'static str,
               ts_ask: &str,
               ts_reply: &str,
               req: &str,
               reply: &str| {
        let t = thread(&[
            (asker.0, ts_ask, &format!("Hi Brannoc,\n{req}")),
            ("Tull, Brannoc <btull@example.com>", ts_reply, reply),
        ]);
        doc(
            key,
            "email",
            date,
            "Request",
            &format!("From: {}\n\n{t}", asker.0),
        )
    };
    let rec =
        |id: &'static str, key: &'static str, by: &'static str, at: &'static str, text: &str, quote: &str| {
            R {
                stated_by: Some(by),
                stated_at: Some(at),
                ..r(id, key, text, quote)
            }
        };
    let mut cases: Vec<Case> = Vec::new();
    type Reply<'a> = (
        &'a str,
        &'a str,
        &'a str,
        &'a str,
        &'a str,
        &'a str,
        &'a str,
        &'a str,
        &'a str,
        &'a str,
    );
    let replies: [Reply; 10] = [
        // (id, doc, date, asker, asker name, request, record text, reply, band, basis)
        (
            "a1",
            "m1",
            "2030-02-03",
            "Vance, Oriel <ovance@example.com>",
            "Vance, Oriel",
            "Could you merge the Thornbury retry PR?",
            "Merge the Thornbury retry PR.",
            "I'll get the PR merged tomorrow.",
            "answered",
            "",
        ),
        (
            "a2",
            "m2",
            "2031-05-12",
            "Marr, Ysolde <ymarr@example.com>",
            "Marr, Ysolde",
            "Can you deploy the Quenby rate limiter?",
            "Deploy the Quenby rate limiter.",
            "We’ll have it deployed by Friday.",
            "answered",
            "",
        ),
        (
            "a3",
            "m3",
            "2029-09-21",
            "Rook, Caspian <crook@example.com>",
            "Rook, Caspian",
            "Please ship the Larkspur export fix.",
            "Ship the Larkspur export fix.",
            "gonna get it shipped this week",
            "answered",
            "",
        ),
        (
            "a4",
            "m4",
            "2030-11-08",
            "Fyfe, Elowen <efyfe@example.com>",
            "Fyfe, Elowen",
            "Could you approve the Ambrel access request?",
            "Approve the Ambrel access request.",
            "ill get it approved after lunch",
            "answered",
            "",
        ),
        (
            "a5",
            "m5",
            "2031-03-17",
            "Gale, Tamsin <tgale@example.com>",
            "Gale, Tamsin",
            "Can you release the Corvane hotfix?",
            "Release the Corvane hotfix.",
            "It won't be released before the freeze lifts.",
            "answered",
            "",
        ),
        (
            "a10",
            "m10",
            "2031-09-30",
            "Fyfe, Elowen <efyfe@example.com>",
            "Fyfe, Elowen",
            "Are the Saltmarsh and Orrin migrations finished?",
            "Finish the Saltmarsh and Orrin migrations.",
            "So neither migration is actually finished yet.",
            "answered",
            "",
        ),
        // near-misses: the reply reports the work finished
        (
            "a6",
            "m6",
            "2030-04-14",
            "Vance, Oriel <ovance@example.com>",
            "Vance, Oriel",
            "Could you merge the Pellow config PR?",
            "Merge the Pellow config PR.",
            "The PR was merged this morning.",
            "done",
            "answer_says_done",
        ),
        (
            "a7",
            "m7",
            "2029-12-02",
            "Marr, Ysolde <ymarr@example.com>",
            "Marr, Ysolde",
            "Can you deploy the Hensley cache change?",
            "Deploy the Hensley cache change.",
            "I'll double-check, it's already deployed.",
            "done",
            "answer_says_done",
        ),
        (
            "a8",
            "m8",
            "2031-07-09",
            "Rook, Caspian <crook@example.com>",
            "Rook, Caspian",
            "Please send the Dunmore notes to the team.",
            "Send the Dunmore notes to the team.",
            "Done, I'll also post them in the channel.",
            "done",
            "answer_says_done",
        ),
        (
            "a9",
            "m9",
            "2030-08-25",
            "Gale, Tamsin <tgale@example.com>",
            "Gale, Tamsin",
            "Could you close the Ravel audit item?",
            "Close the Ravel audit item.",
            "Closed. I'll keep an eye on the follow-ups.",
            "done",
            "answer_says_done",
        ),
    ];
    for (id, key, date, asker, name, req, text, reply, want, basis) in replies {
        let (ta, tr) = (format!("{date}T09:00:00Z"), format!("{date}T15:30:00Z"));
        let d = ask(key, (asker, name), date, &ta, &tr, req, reply);
        let at: &'static str = Box::leak(date.to_string().into_boxed_str());
        cases.push((
            id,
            vec![d],
            vec![rec(
                id,
                key,
                Box::leak(name.to_string().into_boxed_str()),
                at,
                text,
                req,
            )],
            id,
            want,
            (!basis.is_empty()).then_some(basis),
        ));
    }
    // stored `done` events about the same id: a future one is no evidence, a finished one closes the ask (ticket and meeting kinds)
    let events: [(&str, &str, &str, &str, &str, &str); 4] = [
        (
            "b1",
            "ticket",
            "2030-06-02",
            "XR-5512018",
            "We'll have XR-5512018 merged by Friday.",
            "overdue",
        ),
        (
            "b2",
            "meeting-summary",
            "2031-02-11",
            "QT-7730914",
            "Gonna get QT-7730914 deployed after the freeze.",
            "overdue",
        ),
        (
            "b3",
            "ticket",
            "2029-10-06",
            "XR-6120447",
            "XR-6120447 was merged after review.",
            "done",
        ),
        (
            "b4",
            "meeting-summary",
            "2030-12-15",
            "QT-8841209",
            "Ysolde said QT-8841209 is already deployed, she'll watch it.",
            "done",
        ),
    ];
    for (i, (id, kind, date, tid, line, want)) in events.into_iter().enumerate() {
        let k: [(&'static str, &'static str, &'static str); 4] = [
            ("n1", "t1", "c1"),
            ("n2", "t2", "c2"),
            ("n3", "t3", "c3"),
            ("n4", "t4", "c4"),
        ];
        let (mk, tk, ev) = k[i];
        let ask_day = format!("{}-{}-01", &date[..4], &date[5..7]);
        let ask_day: &'static str = Box::leak(ask_day.into_boxed_str());
        let due: &'static str = Box::leak(format!("{}-{}-03", &date[..4], &date[5..7]).into_boxed_str());
        cases.push((
            id,
            vec![
                doc(
                    mk,
                    "email",
                    ask_day,
                    "Review",
                    &format!(
                        "From: Marr, Ysolde <ymarr@example.com>\n\nPlease review {tid} for the ingest change."
                    ),
                ),
                doc(tk, kind, date, "Status", line),
            ],
            vec![
                R {
                    due: Some(due),
                    ..r(
                        id,
                        mk,
                        &format!("Review {tid} for the ingest change."),
                        &format!("Please review {tid} for the ingest change."),
                    )
                },
                R {
                    kind: "event",
                    status: "done",
                    owner: None,
                    owner_surface: None,
                    ..r(ev, tk, line, line)
                },
            ],
            id,
            want,
            None,
        ));
    }
    let mut checked = 0;
    for (name, docs, recs, ask, want, basis) in &cases {
        for grow in [0usize, 30] {
            let (gd, gr) = growth(grow);
            let mut d = docs.clone();
            d.extend(gd);
            let mut rs = recs.clone();
            rs.extend(gr);
            let w = world(&d, &rs);
            let all = all_asks(&w, &as_of_for(docs));
            let x = all
                .get(*ask)
                .unwrap_or_else(|| panic!("{name}: {ask} not listed: {:?}", all.keys().collect::<Vec<_>>()));
            let got = x["band"].as_str().unwrap();
            let ok = if *want == "overdue" {
                ["overdue", "undated", "stale", "answered"].contains(&got)
            } else {
                got == *want
            };
            assert!(ok, "{name} (+{grow} docs): band {got}, want {want}: {x}");
            if let Some(b) = basis {
                assert_eq!(x["closure"]["basis"], json!(b), "{name}: {x}");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 28);
}

#[path = "class_xd.rs"]
mod xd_cases;

#[path = "class_cp.rs"]
mod cp_cases;

#[path = "class_sid.rs"]
mod sid_cases;

#[path = "class_af3.rs"]
mod af3_cases;

#[path = "class_pl.rs"]
mod pl_cases;

#[path = "class_ch.rs"]
mod ch_cases;

#[path = "class_a9f.rs"]
mod a9f_cases;

#[path = "class_st.rs"]
mod st_cases;

#[path = "class_ord.rs"]
mod ord_cases;

#[path = "class_d3f.rs"]
mod d3f_cases;

#[path = "class_ak.rs"]
mod ak_cases;

#[path = "class_dp.rs"]
mod dp_cases;

#[path = "class_rx.rs"]
mod rx_cases;

#[path = "class_ax2.rs"]
mod ax2_cases;

#[path = "class_ax3.rs"]
mod ax3_cases;

#[path = "class_fd.rs"]
mod fd_cases;

#[path = "class_sr.rs"]
mod sr_cases;

#[path = "class_snapshot.rs"]
mod snapshot;

#[path = "class_d47.rs"]
mod d47_cases;

#[path = "class_d51.rs"]
mod d51_cases;
