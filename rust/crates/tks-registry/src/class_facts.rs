//! SF-3 class test: a split, an alias removal and their undos rebind CONFIRMED facts whose quote names a moved surface, in the
//! same unit, with the ids the stored answers give them on a rebuild, and the undo restores the state byte for byte.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::too_many_arguments)]

use crate::alias_guard::{self, Target};
use crate::split::{self, SplitRequest};
use serde_json::{Value, json};
use tks_store::statedump::dump_text;
use tks_store::{OpenMode, SqliteStore, Store, row_str};

const NOW: &str = "2030-03-01T00:00:00Z";

fn mem() -> SqliteStore {
    SqliteStore::open(":memory:", OpenMode::ReadWrite, NOW).expect("open")
}

fn entity(s: &dyn Store, id: &str, ty: &str, name: &str, aliases: &[&str]) {
    s.execute(
        "INSERT INTO entities(entity_id, type_id, name) VALUES (?,?,?)",
        &[json!(id), json!(ty), json!(name)],
    )
    .unwrap();
    for a in aliases.iter().copied().chain([id]) {
        s.execute(
            "INSERT OR IGNORE INTO entity_aliases(entity_id, alias) VALUES (?,?)",
            &[json!(id), json!(a)],
        )
        .unwrap();
    }
}

/// One fact candidate as the validator hands it to `ingest_fact`.
fn fact(
    subject: &str,
    pred: &str,
    object: &str,
    obj_entity: bool,
    doc: &str,
    day: &str,
    quote: &str,
    quals: &Value,
) -> Value {
    json!({"subject": subject, "predicate": pred, "qualifiers": quals, "object": object,
           "object_entity_id": if obj_entity { json!(object) } else { Value::Null },
           "valid_from": day, "valid_to": null, "observed_at": day, "ingested_at": format!("{day}T00:00:00Z"),
           "assertion_mode": "OBSERVATION", "time_resolution": "DEFAULTED_TO_OBSERVED", "source_fidelity": "STT_SUMMARY",
           "source_doc": doc, "source_spans": [quote], "extractor_ver": "poc-2", "supersedes": null,
           "date_basis": null, "date_confidence": null})
}

fn fid_of(s: &dyn Store, f: &Value) -> String {
    let (id, _) = tks_validate_free_ids(f);
    assert!(s.ingest_fact(f).unwrap());
    id
}

/// `fact_ids` of a candidate (what `ingest_fact` stores), without the validator crate.
fn tks_validate_free_ids(f: &Value) -> (String, String) {
    let quals: Vec<(String, String)> = f["qualifiers"]
        .as_object()
        .map(|o| {
            o.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string()))
                .collect()
        })
        .unwrap_or_default();
    let pairs: Vec<(&str, &str)> = quals.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let g = |k: &str| f[k].as_str().unwrap_or("");
    tks_core::ids::fact_ids(&tks_core::ids::FactKey {
        subject: g("subject"),
        predicate: g("predicate"),
        qualifiers: &pairs,
        object: g("object"),
        observed_at: g("observed_at"),
        source_doc: g("source_doc"),
        assertion_mode: g("assertion_mode"),
        valid_from: f["valid_from"].as_str(),
    })
}

fn row(s: &dyn Store, fid: &str) -> Option<Value> {
    s.query("SELECT * FROM facts WHERE fact_id=?", &[json!(fid)])
        .unwrap()
        .into_iter()
        .next()
        .map(Value::Object)
}

/// A fact row as a rebuild would store it: the same candidate with `side` naming `to`, ingested into an empty store.
fn rebuilt(f: &Value, side: &str, to: &str) -> Value {
    let mut g = f.clone();
    if side == "subject" {
        g["subject"] = json!(to);
    } else {
        g["object"] = json!(to);
        g["object_entity_id"] = json!(to);
    }
    let s = mem();
    let id = fid_of(&s, &g);
    row(&s, &id).unwrap()
}

/// Every variant: (doc, quote, side, expected to move). The source is "Halvorsen Ledger" (alias HLG) conflated with the team
/// "Brightwell Crew" (aliases Brightwell, Brightwell Crew); the split moves the team surfaces.
struct V {
    doc: &'static str,
    day: &'static str,
    quote: &'static str,
    side: &'static str,
    pred: &'static str,
    other: &'static str,
    quals: Value,
    moves: bool,
}

fn variants() -> Vec<V> {
    vec![
        V {
            doc: "ms-20290114-01.md",
            day: "2029-01-14",
            quote: "Brightwell Crew was sending a large volume of traffic to Quorra.",
            side: "subject",
            pred: "uses",
            other: "quorra",
            quals: json!({}),
            moves: true,
        },
        V {
            doc: "em-20300302-02.md",
            day: "2030-03-02",
            quote: "the brightwell crew now owns the rollout plan",
            side: "subject",
            pred: "uses",
            other: "quorra",
            quals: json!({}),
            moves: true,
        },
        V {
            doc: "tk-20310611-07.md",
            day: "2031-06-11",
            quote: "Ticket: Quorra depends on (Brightwell) for the cutover",
            side: "object",
            pred: "depends_on",
            other: "quorra",
            quals: json!({}),
            moves: true,
        },
        V {
            doc: "dd-20301120-03.md",
            day: "2030-11-20",
            quote: "| Brightwell Crew | Quorra | read path |",
            side: "subject",
            pred: "uses",
            other: "quorra",
            quals: json!({"via": "read path"}),
            moves: true,
        },
        // negatives: the quote names the source too, only the source, no surface of either, a near-miss word
        V {
            doc: "ms-20290203-04.md",
            day: "2029-02-03",
            quote: "HLG and Brightwell Crew both poll Quorra",
            side: "subject",
            pred: "uses",
            other: "quorra",
            quals: json!({}),
            moves: false,
        },
        V {
            doc: "sl-20300415-05.md",
            day: "2030-04-15",
            quote: "Halvorsen Ledger hosts poll the queues",
            side: "subject",
            pred: "uses",
            other: "quorra",
            quals: json!({}),
            moves: false,
        },
        V {
            doc: "sl-20311001-06.md",
            day: "2031-10-01",
            quote: "writes results straight to the table",
            side: "subject",
            pred: "uses",
            other: "quorra",
            quals: json!({}),
            moves: false,
        },
        V {
            doc: "em-20290909-08.md",
            day: "2029-09-09",
            quote: "Brightwellson reviewed Quorra",
            side: "subject",
            pred: "uses",
            other: "quorra",
            quals: json!({}),
            moves: false,
        },
    ]
}

fn seed(s: &dyn Store, grow: usize) -> Vec<(Value, String)> {
    entity(
        s,
        "hlg-1",
        "Service",
        "Halvorsen Ledger",
        &["HLG", "Brightwell", "Brightwell Crew"],
    );
    entity(s, "quorra", "Service", "Quorra", &[]);
    let mut out = Vec::new();
    for v in variants() {
        let (subj, obj) = if v.side == "subject" {
            ("hlg-1", v.other)
        } else {
            (v.other, "hlg-1")
        };
        let f = fact(subj, v.pred, obj, true, v.doc, v.day, v.quote, &v.quals);
        let id = fid_of(s, &f);
        out.push((f, id));
    }
    // corpus growth: unrelated facts and entities that the rebind must not touch
    for i in 0..grow {
        let e = format!("unrelated-{i}");
        entity(s, &e, "Service", &format!("Unrelated {i}"), &[]);
        let f = fact(
            &e,
            "uses",
            "quorra",
            true,
            &format!("ms-2030{:04}-01.md", i + 100),
            "2030-05-05",
            "Brightwell Crew mentioned in passing",
            &json!({}),
        );
        fid_of(s, &f);
    }
    out
}

/// References to the first moving fact: a promoted staged row, a soft link, a revision row, an audit effect, an auto decision.
fn add_refs(s: &dyn Store, fid: &str) {
    s.execute(
        "INSERT INTO staged_facts(fact_id, claim_key, subject, predicate, qualifiers_json, slot_key, object, observed_at, ingested_at, \
         assertion_mode, time_resolution, source_fidelity, source_doc, extractor_ver, status, promoted_fact_id) \
         VALUES ('st-1','ck','Brightwell Crew','uses','[]','x','Quorra','2029-01-14','2029-01-14T00:00:00Z','OBSERVATION', \
         'DEFAULTED_TO_OBSERVED','STT_SUMMARY','ms-20290114-01.md','poc-2','promoted',?)",
        &[json!(fid)],
    )
    .unwrap();
    s.execute(
        "INSERT INTO soft_links(fact_id, surface, entity_id, confidence, created_at) VALUES (?,?,?,?,?)",
        &[
            json!(fid),
            json!("Brightwel"),
            json!("hlg-1"),
            json!(0.9),
            json!(NOW),
        ],
    )
    .unwrap();
    s.execute(
        "INSERT INTO row_revisions(row_kind, row_id, doc_id, revision, withdrawn_in_revision) VALUES ('fact', ?, 'ms-20290114-01', 2, NULL)",
        &[json!(fid)],
    )
    .unwrap();
    s.execute(
        "INSERT INTO review_audit(audit_id, seq, created_at, actor, source, action, surfaces_json, answer, before_json, effects_json) \
         VALUES ('a-1', 1, ?, 'ada-brook', 'review', 'alias', '[]', 'alias:hlg-1', ?, ?)",
        &[json!(NOW), json!(format!("{{\"log_lines\": [\"{{\\\"fact\\\": \\\"{fid}\\\"}}\"]}}")),
          json!(format!("{{\"promoted\": [{{\"staged\": \"st-1\", \"fact\": \"{fid}\"}}]}}"))],
    )
    .unwrap();
    s.execute(
        "INSERT INTO auto_decisions(decision_id, surface_key, surface, evidence_json, rule_json, created_at, state, touched_json) \
         VALUES ('d-1','brightwell','Brightwell','[]','{}',?,'auto',?)",
        &[json!(NOW), json!(format!("{{\"facts\": [\"{fid}\"], \"records\": []}}"))],
    )
    .unwrap();
}

fn req(aliases: &[String]) -> SplitRequest<'_> {
    SplitRequest {
        source: "hlg-1",
        new_id: "brightwell",
        name: "Brightwell Crew",
        kind: "Team",
        aliases,
        reason: "a team merged into the ledger service",
        evidence: vec![],
        basis: "agent_suggestion",
        dry_run: false,
        allow_unspecific: true,
    }
}

fn check_split(grow: usize) {
    let s = mem();
    let seeded = seed(&s, grow);
    add_refs(&s, &seeded[0].1);
    let before = dump_text(&s).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("registry_log.jsonl");
    let t = Target {
        log_path: &log,
        root: None,
        corpus_dir: None,
    };
    let aliases = vec!["Brightwell".to_string(), "Brightwell Crew".to_string()];
    // dry run: the same answer, nothing written
    let mut dry = req(&aliases);
    dry.dry_run = true;
    let d = split::apply(&s, t, &dry).unwrap();
    assert_eq!(dump_text(&s).unwrap(), before, "a dry run wrote");
    let moving = variants().iter().filter(|v| v.moves).count();
    assert_eq!(d["rebound"]["facts"], json!(moving));
    let out = split::apply(&s, t, &req(&aliases)).unwrap();
    assert_eq!(out["rebound"]["facts"], json!(moving), "{out}");
    let recs = out["event"]["rebound_facts"].as_array().unwrap().clone();
    assert_eq!(recs.len(), moving);
    for ((f, id), v) in seeded.iter().zip(variants()) {
        if v.moves {
            let rec = recs.iter().find(|r| r["old"] == json!(id)).unwrap();
            let want = rebuilt(f, v.side, "brightwell");
            assert_eq!(
                row(&s, rec["new"].as_str().unwrap()).unwrap(),
                want,
                "{}: not the rebuild's row",
                v.doc
            );
            assert!(row(&s, id).is_none());
        } else {
            assert!(row(&s, id).is_some(), "{}: a fact that must stay moved", v.doc);
        }
    }
    // the references followed, the log-line copy did not
    let new0 = recs.iter().find(|r| r["old"] == json!(seeded[0].1)).unwrap()["new"]
        .as_str()
        .unwrap()
        .to_string();
    let one = |q: &str| s.query(q, &[]).unwrap()[0].clone();
    assert_eq!(
        row_str(&one("SELECT promoted_fact_id AS v FROM staged_facts"), "v"),
        Some(new0.as_str())
    );
    assert_eq!(
        row_str(&one("SELECT fact_id AS v FROM soft_links"), "v"),
        Some(new0.as_str())
    );
    assert_eq!(
        row_str(&one("SELECT row_id AS v FROM row_revisions"), "v"),
        Some(new0.as_str())
    );
    assert!(
        row_str(&one("SELECT effects_json AS v FROM review_audit"), "v")
            .unwrap()
            .contains(&new0)
    );
    assert!(
        row_str(&one("SELECT before_json AS v FROM review_audit"), "v")
            .unwrap()
            .contains(&seeded[0].1)
    );
    assert!(
        row_str(&one("SELECT touched_json AS v FROM auto_decisions"), "v")
            .unwrap()
            .contains(&new0)
    );
    // undo: not blocked by the facts it rebound, and the state is the one before, byte for byte (entity_audit aside: undo deletes it)
    let u = split::undo(&s, &log, out["split_id"].as_str().unwrap(), false).unwrap();
    assert_eq!(u["rebind_needed"], json!(false));
    assert_eq!(
        dump_text(&s).unwrap(),
        before,
        "split undo did not restore the state"
    );
}

#[test]
fn class_split_rebinds_confirmed_facts_by_their_quote() {
    check_split(0);
}

#[test]
fn class_split_rebinds_confirmed_facts_by_their_quote_as_the_corpus_grows() {
    for grow in [3, 25] {
        check_split(grow);
    }
}

#[test]
fn class_alias_removal_rebinds_confirmed_facts_to_the_entity_that_takes_the_surface() {
    let s = mem();
    let seeded = seed(&s, 4);
    // "Brightwell Crew" is also an alias of the team; removing it from the ledger leaves the team as its only entity
    entity(
        &s,
        "brightwell",
        "Team",
        "Brightwell Team",
        &["Brightwell Crew", "Brightwell"],
    );
    add_refs(&s, &seeded[0].1);
    let before = dump_text(&s).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("registry_log.jsonl");
    let t = Target {
        log_path: &log,
        root: None,
        corpus_dir: None,
    };
    let aliases = vec!["Brightwell".to_string(), "Brightwell Crew".to_string()];
    let out = alias_guard::remove(
        &s,
        t,
        "hlg-1",
        &aliases,
        "a team surface",
        "agent_suggestion",
        false,
    )
    .unwrap();
    let recs = out["unbound"]["facts"].as_array().unwrap().clone();
    assert_eq!(recs.len(), variants().iter().filter(|v| v.moves).count(), "{out}");
    for ((f, id), v) in seeded.iter().zip(variants()) {
        if v.moves {
            let rec = recs.iter().find(|r| r["old"] == json!(id)).unwrap();
            assert_eq!(rec["to"], json!("brightwell"));
            assert_eq!(
                row(&s, rec["new"].as_str().unwrap()).unwrap(),
                rebuilt(f, v.side, "brightwell")
            );
        } else {
            assert!(row(&s, id).is_some(), "{}", v.doc);
        }
    }
    alias_guard::undo(&s, &log, out["removal_id"].as_str().unwrap()).unwrap();
    assert_eq!(
        dump_text(&s).unwrap(),
        before,
        "alias removal undo did not restore the state"
    );
}

#[test]
fn class_alias_removal_with_no_other_entity_leaves_confirmed_facts() {
    let s = mem();
    seed(&s, 0);
    let before_facts = s
        .query("SELECT fact_id FROM facts ORDER BY fact_id", &[])
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("registry_log.jsonl");
    let t = Target {
        log_path: &log,
        root: None,
        corpus_dir: None,
    };
    let out = alias_guard::remove(
        &s,
        t,
        "hlg-1",
        &["Brightwell".to_string()],
        "x",
        "agent_suggestion",
        false,
    )
    .unwrap();
    assert!(out["unbound"].get("facts").is_none(), "{out}");
    assert_eq!(
        s.query("SELECT fact_id FROM facts ORDER BY fact_id", &[])
            .unwrap(),
        before_facts
    );
}

/// D3F-8 (class `an undo waits for the catch-up it would strand`, debt-pass3 Q3-2/Q3-3): a catch-up `rebind-facts` writes no
/// registry line, so the facts it moved are in no event. The undo of the alias removal refuses (`UNDO_BLOCKED`, naming
/// `rebind-facts undo FILE`) while such a fact names a removed alias on the entity that took it, and runs once the catch-up is
/// undone, leaving the state byte for byte as before the catch-up; the split's refusal names the same step. Variants: every fact of
/// `variants()` (subject and object sides, several predicates, qualifiers, document days 2029-2030) with 0, 3 and 25 unrelated
/// entities and facts. Near-misses: a removal whose own rebind recorded its facts, and a removal with no catch-up, undo at once; a
/// fact on the other entity whose quote does not name a removed alias blocks nothing.
#[test]
#[allow(clippy::too_many_lines)] // one table of variants
fn class_undo_waits_for_the_catch_up_it_would_strand() {
    let aliases = vec!["Brightwell".to_string(), "Brightwell Crew".to_string()];
    for grow in [0, 3, 25] {
        // a removal made before SF-1: no entity took the surfaces then, so nothing moved and nothing was recorded
        let s = mem();
        seed(&s, grow);
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("registry_log.jsonl");
        let t = Target {
            log_path: &log,
            root: None,
            corpus_dir: None,
        };
        let out = alias_guard::remove(
            &s,
            t,
            "hlg-1",
            &aliases,
            "a team surface",
            "agent_suggestion",
            false,
        )
        .unwrap();
        assert!(out["unbound"].get("facts").is_none(), "+{grow} {out}");
        let rid = out["removal_id"].as_str().unwrap().to_string();
        // the team that takes the surfaces, with a fact of its own that names neither of them (a near-miss: it blocks nothing)
        entity(
            &s,
            "brightwell",
            "Team",
            "Brightwell Team",
            &["Brightwell Crew", "Brightwell"],
        );
        let own = fact(
            "brightwell",
            "uses",
            "quorra",
            true,
            "ms-20300601-01.md",
            "2030-06-01",
            "The team uses Quorra.",
            &json!({}),
        );
        fid_of(&s, &own);
        let before = dump_text(&s).unwrap();
        // the catch-up (what `tks rebind-facts --removal` runs)
        let recs = crate::facts::rebind(&s, "hlg-1", &aliases).unwrap();
        let moving = variants().iter().filter(|v| v.moves).count();
        assert_eq!(recs.len(), moving, "+{grow}");
        let e = alias_guard::undo(&s, &log, &rid).unwrap_err();
        assert_eq!(e.code, tks_core::ErrorCode::UndoBlocked, "+{grow} {}", e.message);
        assert!(
            e.message.contains("rebind-facts undo FILE"),
            "+{grow} {}",
            e.message
        );
        let n = e
            .details
            .as_ref()
            .and_then(|d| d["facts"].as_array())
            .map_or(0, Vec::len);
        assert_eq!(n, moving, "+{grow} {:?}", e.details);
        // the catch-up's undo first, then the removal's
        assert_eq!(crate::facts::restore(&s, &recs).unwrap(), moving);
        assert_eq!(
            dump_text(&s).unwrap(),
            before,
            "+{grow}: the catch-up undo is not exact"
        );
        alias_guard::undo(&s, &log, &rid).unwrap();
    }
    // near-miss: a removal that recorded its own rebinds undoes at once (class_alias_removal_rebinds_... covers the state)
    let s = mem();
    seed(&s, 0);
    entity(
        &s,
        "brightwell",
        "Team",
        "Brightwell Team",
        &["Brightwell Crew", "Brightwell"],
    );
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("registry_log.jsonl");
    let t = Target {
        log_path: &log,
        root: None,
        corpus_dir: None,
    };
    let out = alias_guard::remove(&s, t, "hlg-1", &aliases, "x", "agent_suggestion", false).unwrap();
    assert!(
        out["unbound"]["facts"].as_array().is_some_and(|a| !a.is_empty()),
        "{out}"
    );
    alias_guard::undo(&s, &log, out["removal_id"].as_str().unwrap()).unwrap();
    // the split: a confirmed fact on the new entity that its event did not record blocks, and the message names the catch-up undo
    let s = mem();
    seed(&s, 3);
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("registry_log.jsonl");
    let t = Target {
        log_path: &log,
        root: None,
        corpus_dir: None,
    };
    let out = split::apply(&s, t, &req(&aliases)).unwrap();
    let stray = fact(
        "brightwell",
        "uses",
        "quorra",
        true,
        "ms-20300602-01.md",
        "2030-06-02",
        "Brightwell Crew uses Quorra.",
        &json!({}),
    );
    fid_of(&s, &stray);
    let sid = out["split_id"]
        .as_str()
        .or_else(|| out["event"]["split_id"].as_str())
        .unwrap()
        .to_string();
    let e = split::undo(&s, &log, &sid, false).unwrap_err();
    assert_eq!(e.code, tks_core::ErrorCode::UndoBlocked, "{}", e.message);
    assert!(e.message.contains("rebind-facts undo FILE"), "{}", e.message);
    assert!(e.message.contains("pass force"), "{}", e.message);
}
