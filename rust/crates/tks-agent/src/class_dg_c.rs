//! debt5-fix DG-C (DECISIONS D6F-2): class `the digest's still-open counts are the counts of the tks_my_asks view they cite`. The
//! digest reads `commitments.asks` through the in-process client of a config file exactly as `finish` does ([`crate::digest::gather`]):
//! the rows are a real `my_asks` answer of a synthetic store (invented people and products, years 2029-2031), not hand-written JSON.
//! "Still open: R overdue in the last 30 days, O older; M undated; W waiting" (SG-6) must equal `counts` and `overdue_older` of the default view (`tks_my_asks` without flags; `waiting` with
//! `include_waiting`, the only view that counts it), and "Act on" (the stricter [`tks_asks::my_asks::needs_action`]) must leave out the
//! listed rows that were followed up (DG-2, kept). Variants: wording, names, doc kinds, dated and undated asks, the follow-up early or
//! late in the thread; near-misses: a thread whose later message shares no word with the ask (no follow-up: counted and in "Act on"),
//! the reader's own later reply (band `answered`: listed, not counted under overdue / undated, not in "Act on"); corpus-growth variants
//! x 0 / 12 unrelated documents.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // class tests: a test fails by panicking; generated text

use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::path::Path;
use tks_store::{CommitmentRow, Store};

const READER: &str = "btull";

const PEOPLE: [(&str, &str, &[&str]); 5] = [
    (READER, "Brannoc Tull", &["Brannoc", "Tull, Brannoc"]),
    ("ymarr", "Ysolde Marr", &["Ysolde", "Marr, Ysolde"]),
    ("crook", "Caspian Rook", &["Caspian", "Rook, Caspian"]),
    ("efyfe", "Elowen Fyfe", &["Elowen", "Fyfe, Elowen"]),
    ("ovance", "Oriel Vance", &["Oriel", "Vance, Oriel"]),
];

/// One record: id, kind, status, text, quote, owner, due.
struct Rec {
    id: String,
    status: &'static str,
    text: String,
    quote: String,
    owner: Option<&'static str>,
    due: Option<String>,
    doc: String,
}

/// One thread document: key, source kind, day, messages `(author, ts, text)` and its records.
struct Doc {
    key: String,
    source: &'static str,
    day: String,
    msgs: Vec<(&'static str, String, String)>,
}

fn body(d: &Doc) -> String {
    let mut m: Vec<&(&str, String, String)> = d.msgs.iter().collect();
    m.sort_by(|a, b| b.1.cmp(&a.1));
    let thread = m
        .iter()
        .map(|(a, ts, t)| format!("--- {a} @ {ts}\n{t}\n"))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "Source: {}\nSubject: {} thread\nDate: {}\n\n{thread}",
        d.source, d.key, d.day
    )
}

/// The workspace with its config file (in-process client, workspace = the directory).
fn world(dir: &Path, docs: &[Doc], recs: &[Rec]) {
    let mut pol = tks_workspace::WorkspacePolicies::default();
    pol.auto_promotion.enabled = false;
    pol.owner = Some(READER.to_string());
    let ws = tks_workspace::Workspace::create(dir, Some("t"), Some(pol), None, false, None).unwrap();
    let docs_dir = ws.corpus_dir.join("docs");
    std::fs::create_dir_all(&docs_dir).unwrap();
    let mut manifest = Map::new();
    for d in docs {
        std::fs::write(docs_dir.join(format!("{}.md", d.key)), body(d)).unwrap();
        manifest.insert(
            d.key.clone(),
            json!({"file": format!("{}.md", d.key), "type": "NOTE", "date": d.day, "source": d.key}),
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
        let day = docs
            .iter()
            .find(|d| d.key == x.doc)
            .map_or("2030-01-01", |d| d.day.as_str());
        store
            .insert_commitment(&CommitmentRow {
                rec_id: x.id.clone(),
                kind: "action".to_string(),
                text: x.text.clone(),
                owner_surface: x
                    .owner
                    .and_then(|o| PEOPLE.iter().find(|p| p.0 == o))
                    .map(|p| p.2[0].to_string()),
                owner_entity_id: x.owner.map(str::to_string),
                subject_surface: None,
                subject_entity_id: None,
                due: x.due.clone(),
                due_raw: x.due.clone(),
                status: x.status.to_string(),
                source_doc: x.doc.clone(),
                observed_at: json!(day),
                quote: x.quote.clone(),
                extractor_ver: "test".to_string(),
                due_basis: None,
                due_confidence: None,
                due_end: None,
            })
            .unwrap();
    }
    std::fs::write(dir.join("tks-agent.toml"), "workspace = \".\"\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join("tks-agent.toml"), std::fs::Permissions::from_mode(0o600)).unwrap();
    }
}

fn client(dir: &Path) -> crate::client::L1 {
    crate::config::load_config(
        Some(&dir.join("tks-agent.toml").to_string_lossy()),
        crate::config::process_env(),
        None,
        &[],
    )
    .and_then(|c| c.make_client())
    .unwrap()
}

/// One variant: the asked thing, the products, the people, the source kind, whether the ask is dated, where the follow-up sits.
struct V {
    thing: &'static str,
    word: &'static str,
    asker: (&'static str, &'static str),
    other: (&'static str, &'static str),
    source: &'static str,
    dated: bool,
    year: u32,
}

const VARIANTS: [V; 6] = [
    V {
        thing: "send the Lindqvale budget draft",
        word: "Lindqvale",
        asker: ("Marr, Ysolde", "Ysolde"),
        other: ("Rook, Caspian", "Caspian"),
        source: "email",
        dated: true,
        year: 2029,
    },
    V {
        thing: "review the Harrowfen capacity plan",
        word: "Harrowfen",
        asker: ("Fyfe, Elowen", "Elowen"),
        other: ("Vance, Oriel", "Oriel"),
        source: "ticket",
        dated: false,
        year: 2030,
    },
    V {
        thing: "rotate the Kestrelmoor signing keys",
        word: "Kestrelmoor",
        asker: ("Rook, Caspian", "Caspian"),
        other: ("Marr, Ysolde", "Ysolde"),
        source: "email",
        dated: false,
        year: 2031,
    },
    V {
        thing: "fix the Orrin dashboard filters",
        word: "Orrin",
        asker: ("Vance, Oriel", "Oriel"),
        other: ("Fyfe, Elowen", "Elowen"),
        source: "slack",
        dated: true,
        year: 2030,
    },
    V {
        thing: "approve the Saltmere vendor form",
        word: "Saltmere",
        asker: ("Marr, Ysolde", "Ysolde"),
        other: ("Vance, Oriel", "Oriel"),
        source: "ticket",
        dated: true,
        year: 2031,
    },
    V {
        thing: "update the Pellbrook runbook",
        word: "Pellbrook",
        asker: ("Fyfe, Elowen", "Elowen"),
        other: ("Rook, Caspian", "Caspian"),
        source: "email",
        dated: false,
        year: 2029,
    },
];

/// The variant's documents: `fu` an ask followed up by someone else's later blocked record on the same thing; `plain` an ask whose
/// later message shares no word with it (near-miss); `ans` an ask the reader answered later (near-miss); plus `growth` unrelated
/// finished documents.
fn build(i: usize, v: &V, growth: usize) -> (Vec<Doc>, Vec<Rec>, String) {
    let y = v.year;
    let due = |m: u32| v.dated.then(|| format!("{y}-{m:02}-12"));
    let mut docs = Vec::new();
    let mut recs = Vec::new();
    for (k, (tag, m)) in [("fu", 2u32), ("plain", 3), ("ans", 4)].into_iter().enumerate() {
        let key = format!("{tag}{i}-{y}{m:02}");
        // three different asks (the same text would be one ask with copies)
        let thing = if k == 0 {
            v.thing
        } else {
            VARIANTS[(i + k) % VARIANTS.len()].thing
        };
        let ask = format!("Brannoc, could you {thing} by {y}-{m:02}-12?");
        let later = match tag {
            "fu" => format!(
                "The {} work is blocked on the {} sign-off for now.",
                v.word, v.word
            ),
            "plain" => "Unrelated: the lunch order is in the kitchen.".to_string(),
            _ => format!("Sure, I will {thing} this week."),
        };
        let later_by = if tag == "ans" { "Tull, Brannoc" } else { v.other.0 };
        let (t1, t2) = if i.is_multiple_of(2) {
            (
                format!("{y}-{m:02}-01T09:00:00Z"),
                format!("{y}-{m:02}-02T15:30:00Z"),
            )
        } else {
            (
                format!("{y}-{m:02}-03T08:15:00Z"),
                format!("{y}-{m:02}-09T11:45:00Z"),
            )
        };
        docs.push(Doc {
            key: key.clone(),
            source: v.source,
            day: t2[..10].to_string(),
            msgs: vec![(v.asker.0, t1, ask.clone()), (later_by, t2, later.clone())],
        });
        recs.push(Rec {
            id: format!("a-{key}"),
            status: "open",
            text: format!("Brannoc to {thing}."),
            quote: ask,
            owner: Some(READER),
            due: due(m),
            doc: key.clone(),
        });
        if tag == "fu" {
            recs.push(Rec {
                id: format!("b-{key}"),
                status: "blocked",
                text: format!("{} work blocked on the {} sign-off.", v.word, v.word),
                quote: later,
                owner: Some(
                    PEOPLE
                        .iter()
                        .find(|p| p.2[1] == v.other.0)
                        .map_or("crook", |p| p.0),
                ),
                due: None,
                doc: key,
            });
        }
    }
    for g in 0..growth {
        let key = format!("g{i}-{g:02}");
        docs.push(Doc {
            key: key.clone(),
            source: "email",
            day: format!("{y}-01-{:02}", 1 + g),
            msgs: vec![(
                v.other.0,
                format!("{y}-01-{:02}T10:00:00Z", 1 + g),
                format!("The Quoyle note {g} is filed."),
            )],
        });
        recs.push(Rec {
            id: format!("e-{key}"),
            status: "done",
            text: format!("{} filed the Quoyle note {g}.", v.other.1),
            quote: format!("The Quoyle note {g} is filed."),
            owner: None,
            due: None,
            doc: key,
        });
    }
    (docs, recs, format!("{y}-06-28"))
}

fn count(counts: &Value, b: &str) -> usize {
    usize::try_from(counts.get(b).and_then(Value::as_u64).unwrap_or(0)).unwrap_or(0)
}

/// DG-C (class `the digest's still-open counts are the counts of the tks_my_asks view they cite`).
#[test]
fn class_digest_still_open_counts_are_the_default_views() {
    let mut followed = 0;
    for (i, v) in VARIANTS.iter().enumerate() {
        for growth in [0, 12] {
            let dir = tempfile::tempdir().unwrap();
            let (docs, recs, as_of) = build(i, v, growth);
            world(dir.path(), &docs, &recs);
            let c = client(dir.path());
            let ids: Vec<String> = docs.iter().map(|d| d.key.clone()).collect();
            let (asks, records, person) =
                crate::digest::gather(&mut |op, a| c.call(op, a).ok(), &ids, Some(&as_of));
            assert!(!asks.is_empty(), "variant {i}: no asks");
            let inp = crate::digest::Inputs {
                asks: asks.clone(),
                records,
                person,
                docs: BTreeSet::new(),
                revised: BTreeSet::new(),
                priors: Vec::new(),
                today: as_of.clone(),
                upto: Some(as_of.clone()),
                newest: std::collections::BTreeMap::default(),
                escalation_lead: 3,
            };
            let s = crate::digest::sections(&inp, &[], 5, 5);
            let view = c.call("commitments.asks", &json!({"as_of": as_of})).unwrap();
            let view_w = c
                .call(
                    "commitments.asks",
                    &json!({"as_of": as_of, "include_waiting": true}),
                )
                .unwrap();
            // SG-6: the overdue count split as the view splits it (`overdue_older`, ORD-1); no prior digest, so no "since" clause
            let older =
                usize::try_from(view.get("overdue_older").and_then(Value::as_u64).unwrap_or(0)).unwrap_or(0);
            let want = format!(
                "Still open: {} overdue in the last 30 days, {older} older; {} undated; {} waiting on others (tks_my_asks).",
                count(&view["counts"], "overdue") - older,
                count(&view["counts"], "undated"),
                count(&view_w["counts"], "waiting")
            );
            assert_eq!(s.still_open, want, "variant {i} growth {growth}");
            // the three asks of the variant: the followed-up one is listed (its date band) but not in Act on; the plain one is in both;
            // the answered one is band `answered`
            let row = |tag: &str| {
                asks.iter()
                    .find(|x| {
                        x["source"]["doc_id"]
                            .as_str()
                            .is_some_and(|d| d.starts_with(&format!("{tag}{i}-")))
                            && x["rec_id"].as_str().is_some_and(|r| r.starts_with("a-"))
                    })
                    .cloned()
                    .unwrap_or_else(|| panic!("variant {i}: no {tag} ask in {asks:?}"))
            };
            let band_want = if v.dated { "overdue" } else { "undated" };
            let fu = row("fu");
            let state = fu["closure"]["state"].as_str().unwrap_or("");
            assert_eq!(fu["band"], json!(band_want), "variant {i}: {fu}");
            assert!(
                tks_asks::my_asks::listed_by_default(fu["band"].as_str().unwrap_or("")),
                "variant {i}"
            );
            if state == "followed_up" {
                followed += 1;
                assert!(
                    !tks_asks::my_asks::needs_action(&fu, Some(&as_of)),
                    "variant {i}: {fu}"
                );
            }
            let plain = row("plain");
            assert_eq!(plain["band"], json!(band_want), "variant {i}: {plain}");
            assert!(
                tks_asks::my_asks::needs_action(&plain, Some(&as_of)),
                "variant {i}: {plain}"
            );
            let ans = row("ans");
            assert!(
                tks_asks::my_asks::listed_by_default(ans["band"].as_str().unwrap_or("")),
                "variant {i}: {ans}"
            );
            assert!(
                !tks_asks::my_asks::needs_action(&ans, Some(&as_of)),
                "variant {i}: {ans}"
            );
        }
    }
    // the class needs the follow-ups to happen: every variant's ask was followed up, with and without growth
    assert_eq!(followed, VARIANTS.len() * 2);
}
