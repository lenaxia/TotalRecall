//! Unit tests of the stateful part: hand-built evidence and stores (the conformance cases and the Python differential cover
//! `run` end to end).

use crate::evaluate::{GroupFacts, brief, entity_target, evaluate_group, fmt2, usage_conflicts};
use crate::evidence::{load_scan, persist_scan, term_evidence_rows};
use crate::model::{Cfg, DocEntry, Ev, Report, Res, RunOpts, SrcInfo};
use crate::replay::replay_event;
use crate::review::{auto_log, auto_review, basis, fmt_decision, provenance_maps};
use crate::run::{NewDecision, drop_held, insert_decision, print_run, record_held, run};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::Cursor;
use tks_matcher::Index;
use tks_store::{OpenMode, SqliteStore, Store, row_str};
use tks_workspace::Workspace;

struct Env {
    dir: tempfile::TempDir,
    ws: Workspace,
    store: SqliteStore,
}

fn env(entities: &[(&str, &str, &str, &[&str])]) -> Env {
    let dir = tempfile::tempdir().expect("tempdir");
    let corpus = dir.path().join("corpus");
    std::fs::create_dir_all(corpus.join("docs")).expect("corpus");
    std::fs::write(corpus.join("seed.json"), "{}").expect("seed");
    std::fs::write(corpus.join("manifest.json"), "{}").expect("manifest");
    let db = dir.path().join("t.db");
    let ws = Workspace::at(&db, &corpus, Some(dir.path().to_path_buf()), Some("t"));
    let store = SqliteStore::open(&db, OpenMode::ReadWrite, "2026-12-09T00:00:00Z").expect("open");
    for (id, ty, name, aliases) in entities {
        let mut als: Vec<String> = aliases.iter().map(|a| (*a).to_string()).collect();
        if !als.iter().any(|a| a == name) {
            als.insert(0, (*name).to_string());
        }
        store.add_entity(id, ty, name, &als).expect("entity");
    }
    Env { dir, ws, store }
}

fn index(store: &dyn Store) -> Index {
    Index::new(&tks_engine::registry::matcher_registry(store).expect("registry"))
}

fn ev(term: &str, exp: Option<&str>, pattern: &str, strength: f64, doc: &str) -> Ev {
    Ev {
        term: term.into(),
        term_norm: crate::deps::nkey(term),
        expansion: exp.map(str::to_string),
        pattern: pattern.into(),
        strength,
        quote: format!("{term} quote"),
        doc: doc.into(),
        fidelity: Some("DESIGN_DOC".into()),
        consistent: exp.map(|_| true),
        ..Ev::default()
    }
}

fn src_ev(trust: &str, source: &str, exp: Option<&str>, strength: f64) -> Ev {
    Ev {
        term: "Thing".into(),
        term_norm: "thing".into(),
        expansion: exp.map(str::to_string),
        pattern: "source_resolve".into(),
        strength,
        quote: "q".into(),
        doc: format!("source:{source}"),
        fidelity: Some(format!("SOURCE_{}", trust.to_uppercase())),
        src: Some(SrcInfo {
            source: source.into(),
            trust: trust.into(),
            cited: true,
            ..SrcInfo::default()
        }),
        ..Ev::default()
    }
}

const CFG: Cfg = Cfg {
    alias_threshold: 0.85,
    new_threshold: 0.90,
    min_docs_new: 2,
};

fn eval(e: &Env, keys: &[&str], tg: &str, head: &str, evs: &[Ev]) -> Res {
    let keys: Vec<String> = keys.iter().map(|k| (*k).to_string()).collect();
    let members = vec![head.to_string()];
    let g = GroupFacts {
        keys: &keys,
        type_guess: tg,
        head,
        members: &members,
    };
    evaluate_group(&e.store, &index(&e.store), &g, evs, &|_| None, &CFG).expect("evaluate")
}

fn stage(store: &dyn Store, id: &str, subject: &str, object_id: &str, doc: &str) {
    let f = json!({"subject": subject, "predicate": "owns", "qualifiers": {}, "object": object_id,
                   "object_entity_id": object_id, "valid_from": "2026-03-01", "valid_to": null,
                   "observed_at": "2026-03-01", "ingested_at": "2026-03-01T00:00:00Z", "assertion_mode": "OBSERVATION",
                   "time_resolution": "DEFAULTED_TO_OBSERVED", "source_fidelity": "STT_SUMMARY", "source_doc": doc,
                   "extractor_ver": "t", "supersedes": null, "subject_surface": subject, "object_surface": null,
                   "subject_entity_id": null, "subject_type_guess": null, "object_type_guess": null,
                   "source_spans": [format!("{subject} owns it")]});
    assert!(
        store
            .ingest_staged(&f, id, &format!("claim-{id}"))
            .expect("stage")
    );
}

fn docs(items: &[(&str, &str)]) -> Vec<(String, DocEntry)> {
    items
        .iter()
        .map(|(d, t)| {
            (
                (*d).to_string(),
                DocEntry {
                    text: (*t).to_string(),
                    meta: json!({"type": "DESIGN_DOC", "date": "2026-03-01", "file": format!("{d}.md")}),
                },
            )
        })
        .collect()
}

fn run_opts(e: &Env, docs: Vec<(String, DocEntry)>) -> RunOpts<'_> {
    RunOpts {
        docs,
        log_dir: Some(e.ws.corpus_dir.as_path()),
        quiet: true,
        ..RunOpts::default()
    }
}

fn run_quiet(e: &Env, o: &RunOpts<'_>) -> Report {
    run(&e.store, &e.ws, o, &mut std::io::sink()).expect("run")
}

fn log_lines(e: &Env) -> Vec<Value> {
    std::fs::read_to_string(e.ws.corpus_dir.join("registry_log.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).expect("log json"))
        .collect()
}

// ------------------------------------------------------------------------------------------------------ evaluate_group

#[test]
fn alias_route_promotes_with_the_product_of_the_factors() {
    let e = env(&[(
        "compost-tracker",
        "Service",
        "Compost Tracker",
        &["Compost Tracker"],
    )]);
    let r = eval(
        &e,
        &["ct"],
        "unknown",
        "CT",
        &[ev("CT", Some("Compost Tracker"), "phrase_initialism", 0.92, "d1")],
    );
    assert_eq!(r.status, "promote");
    assert_eq!(r.action.as_deref(), Some("alias"));
    assert_eq!(r.entity_id.as_deref(), Some("compost-tracker"));
    // 0.92 * 1.0 (DESIGN_DOC) * 1.0 * (0.7 + 0.3 * 1.0) * 1.0 + 0
    assert!((r.confidence - 0.92).abs() < 1e-12);
    assert_eq!(r.reason, "phrase_initialism in 1 doc(s)");
    assert_eq!(r.rule["route"], json!("alias"));
    assert_eq!(r.rule["docs"], json!(1));
    assert_eq!(r.rule["threshold"], json!(0.85));
    assert_eq!(r.definition.as_deref(), Some("short for Compost Tracker"));
}

#[test]
fn new_entity_needs_two_documents_or_a_glossary_row() {
    let e = env(&[]);
    let one = [ev(
        "MCS",
        Some("Mulch Compost Scheduler"),
        "short_for",
        0.95,
        "d1",
    )];
    let r = eval(&e, &["mcs"], "unknown", "MCS", &one);
    assert_eq!(r.status, "below");
    assert_eq!(
        r.reason,
        "new entity needs >= 2 agreeing documents or a glossary table (has 1)"
    );
    assert_eq!(r.action.as_deref(), Some("new"));
    assert_eq!(r.etype.as_deref(), Some("Concept"));
    assert_eq!(r.name.as_deref(), Some("Mulch Compost Scheduler"));

    let two = [
        ev("MCS", Some("Mulch Compost Scheduler"), "short_for", 0.95, "d1"),
        ev("MCS", Some("Mulch Compost Scheduler"), "aka", 0.95, "d2"),
    ];
    let r = eval(&e, &["mcs"], "unknown", "MCS", &two);
    assert_eq!(r.status, "promote");
    assert!(
        (r.confidence - 1.0).abs() < 1e-12,
        "0.95 + bonus 0.05 = {}",
        r.confidence
    );
    assert_eq!(r.rule["bonus"], json!(0.05));

    let mut table = ev(
        "MCS",
        Some("Mulch Compost Scheduler"),
        "glossary_table",
        1.0,
        "d1",
    );
    table.fidelity = Some("STT_SUMMARY".into());
    let r = eval(&e, &["mcs"], "unknown", "MCS", &[table]);
    assert_eq!(r.status, "promote");
    assert!((r.confidence - 0.95).abs() < 1e-12);
}

#[test]
fn threshold_text_uses_two_places() {
    let e = env(&[]);
    let mut weak = ev("Zed", None, "is_a", 0.55, "d1");
    weak.definition = Some("a gardener".into());
    let mut weak2 = weak.clone();
    weak2.doc = "d2".into();
    let r = eval(&e, &["zed"], "unknown", "Zed", &[weak, weak2]);
    assert_eq!(r.status, "below");
    assert_eq!(r.reason, "confidence 0.60 < 0.90");
    assert_eq!(fmt2(0.855), "0.86");
    assert_eq!(fmt2(0.0), "0.00");
}

#[test]
fn conflicting_expansions_are_contradicted_and_never_promoted() {
    let e = env(&[]);
    let r = eval(
        &e,
        &["se"],
        "unknown",
        "SE",
        &[
            ev("SE", Some("Sync Engine"), "short_for", 0.95, "d1"),
            ev("SE", Some("Seed Exchange"), "short_for", 0.95, "d2"),
        ],
    );
    assert_eq!(r.status, "contradicted");
    assert!((r.confidence - 0.5).abs() < 1e-12);
    assert_eq!(
        r.reason,
        "conflicting definitions: 'Sync Engine' [d1] vs 'Seed Exchange' [d2]"
    );
    let mut a = ev("SE", Some("Sync Engine"), "short_for", 0.95, "d1");
    a.kind_guess = Some("Service".into());
    let mut b = ev("SE", Some("Sync Engine"), "short_for", 0.95, "d2");
    b.kind_guess = Some("Team".into());
    let r = eval(&e, &["se"], "unknown", "SE", &[a, b]);
    assert_eq!(r.status, "contradicted");
    assert_eq!(r.reason, "conflicting definitions: kind Service vs kind Team");
}

#[test]
fn identifiers_that_differ_by_a_segment_are_blocked() {
    let e = env(&[("eid-x", "Service", "Project Alpaca 3", &[])]);
    let r = eval(
        &e,
        &["a3"],
        "unknown",
        "A3",
        &[ev("A3", Some("Alpaca-3"), "short_for", 0.95, "d1")],
    );
    assert_eq!(r.status, "blocked");
    assert_eq!(
        r.reason,
        "identifier mismatch with eid-x: identifier-like tokens differ in a segment"
    );
    let t = entity_target("Alpaca-3", &index(&e.store), &e.store)
        .expect("target")
        .expect("some");
    assert_eq!(t.entity_id, "eid-x");
    assert_eq!(t.band, "likely_variant");
    assert!((t.score - 0.97).abs() < 1e-12);
    assert!(t.blocked.is_some());
    // an exact registry hit is never blocked; a surface that matches nothing has no target
    let t = entity_target("Project Alpaca 3", &index(&e.store), &e.store)
        .expect("target")
        .expect("some");
    assert!((t.score - 1.0).abs() < 1e-12 && t.band == "exact" && t.blocked.is_none());
    assert!(
        entity_target("Zebra Crossing", &index(&e.store), &e.store)
            .expect("target")
            .is_none()
    );
    // the term and its expansion differ as identifiers
    let r = eval(
        &e,
        &["t2"],
        "unknown",
        "T2",
        &[ev("Tool-2", Some("Tool-3"), "short_for", 0.95, "d1")],
    );
    assert_eq!(r.status, "blocked");
    assert!(
        r.reason.starts_with("term and expansion differ as identifiers: "),
        "{}",
        r.reason
    );
}

#[test]
fn a_type_conflict_with_staged_facts_blocks() {
    let e = env(&[("compost-tracker", "Service", "Compost Tracker", &[])]);
    stage(&e.store, "f1", "Zed", "compost-tracker", "d1");
    let keys: BTreeSet<String> = std::iter::once(crate::deps::key_of("Zed")).collect();
    // owns: subject Person / Team / Service: a Project (or Concept) cannot own
    assert_eq!(
        usage_conflicts(&e.store, &keys, "Service").expect("usage").len(),
        0
    );
    assert_eq!(
        usage_conflicts(&e.store, &keys, "Concept").expect("usage"),
        vec!["subject of owns expects Person/Team/Service, not Concept".to_string()]
    );
    let mut a = ev("Zed", None, "colon_line", 0.7, "d1");
    a.definition = Some("a concept".into());
    a.kind_guess = Some("Concept".into());
    let mut b = a.clone();
    b.doc = "d2".into();
    let r = eval(&e, &[&crate::deps::key_of("Zed")], "unknown", "Zed", &[a, b]);
    assert_eq!(r.status, "blocked");
    assert_eq!(
        r.reason,
        "type conflict with staged facts: subject of owns expects Person/Team/Service, not Concept"
    );
}

#[test]
fn reverse_evidence_alone_needs_an_existing_entity() {
    let e = env(&[]);
    let mut rev = ev("Compost Tracker", Some("CT"), "phrase_initialism", 0.92, "d1");
    rev.reverse = true;
    let r = eval(&e, &["compost tracker"], "unknown", "Compost Tracker", &[rev]);
    assert_eq!(r.status, "below");
    assert_eq!(
        r.reason,
        "only reverse evidence and the acronym names no existing entity"
    );
}

#[test]
fn advisory_source_evidence_cannot_create_an_entity() {
    let e = env(&[]);
    let r = eval(
        &e,
        &["thing"],
        "unknown",
        "Thing",
        &[src_ev("advisory", "people", Some("Thing One"), 0.95)],
    );
    assert_eq!(r.status, "held");
    assert_eq!(r.held.as_deref(), Some("advisory_source_cannot_create"));
    assert_eq!(r.held_sources, vec!["people".to_string()]);
    assert_eq!(r.held_trust, vec!["advisory".to_string()]);
    assert!(
        r.reason
            .starts_with("advisory_source_cannot_create: advisory source evidence (people) cannot create")
    );
    assert_eq!(r.rule["held"], json!("advisory_source_cannot_create"));
    // a cited authoritative source creates (counts like a glossary row)
    let mut auth = src_ev("authoritative", "people", Some("Thing One"), 1.0);
    auth.form = Some("glossary".into());
    let r = eval(&e, &["thing"], "unknown", "Thing", &[auth]);
    assert_eq!(r.status, "promote", "{}", r.reason);
}

#[test]
fn unverified_source_evidence_is_capped_and_sources_that_disagree_flag() {
    let e = env(&[]);
    let mut u = src_ev("authoritative", "people", Some("Thing One"), 1.0);
    u.src.as_mut().expect("src").unverified = true;
    let r = eval(&e, &["thing"], "unknown", "Thing", &[u]);
    assert_eq!(r.status, "below");
    assert!((r.confidence - 0.5).abs() < 1e-12);
    assert_eq!(
        r.reason,
        "source evidence from ['people'] is unverified (no citation): capped at 0.5, never promoted"
    );
    let mut c = src_ev("authoritative", "people", Some("Thing One"), 1.0);
    c.src.as_mut().expect("src").source_conflict =
        Some("people lists conflicting attributes for Thing".into());
    let r = eval(&e, &["thing"], "unknown", "Thing", &[c]);
    assert_eq!(r.status, "contradicted");
    assert_eq!(
        r.reason,
        "sources disagree: people lists conflicting attributes for Thing"
    );
}

#[test]
fn brief_keeps_six_distinct_rows_strongest_first() {
    let rows: Vec<Ev> = (0..9)
        .map(|i| ev("T", None, "p", 0.5 + f64::from(i) / 100.0, &format!("d{}", i % 8)))
        .collect();
    let refs: Vec<&Ev> = rows.iter().collect();
    let b = brief(&refs);
    assert_eq!(b.len(), 6);
    assert_eq!(b[0]["strength"], json!(0.58));
    let mut long = ev("T", None, "p", 0.5, "d");
    long.quote = "x".repeat(400);
    assert_eq!(brief(&[&long])[0]["quote"].as_str().expect("quote").len(), 300);
}

// ------------------------------------------------------------------------------------------------------ evidence storage

#[test]
fn scan_rows_round_trip_and_replace_per_document() {
    let e = env(&[]);
    let hits = crate::deps::scan_text("Compost Tracker (CT) is a service.\nSE, short for Sync Engine.");
    assert_ne!(hits.len(), 0);
    persist_scan(&e.store, "d1", &hits, Some("DESIGN_DOC")).expect("persist");
    persist_scan(&e.store, "d2", &hits[..1], None).expect("persist");
    let back = load_scan(&e.store).expect("load");
    assert_eq!(back.len(), hits.len() + 1);
    assert!(
        back.iter()
            .filter(|r| r.doc == "d1")
            .all(|r| r.fidelity.as_deref() == Some("DESIGN_DOC"))
    );
    persist_scan(&e.store, "d1", &hits[..1], Some("DESIGN_DOC")).expect("persist");
    assert_eq!(load_scan(&e.store).expect("load").len(), 2);
}

#[test]
fn term_evidence_rows_tolerate_missing_columns() {
    let e = env(&[]);
    assert_eq!(term_evidence_rows(&e.store).expect("rows").len(), 0);
    e.store
        .execute_batch(
            "DROP TABLE term_evidence;\
             CREATE TABLE term_evidence (term_surface TEXT, doc TEXT, definition TEXT, definition_form TEXT, quote TEXT);\
             INSERT INTO term_evidence VALUES ('CT', 'd1', 'Compost Tracker', 'expansion', 'CT is Compost Tracker');\
             INSERT INTO term_evidence VALUES ('Zed', 'd1', 'a gardener', 'glossary', NULL);\
             INSERT INTO term_evidence VALUES ('', 'd1', 'x', '', 'x');\
             INSERT INTO term_evidence VALUES ('Nodoc', '', 'x', '', 'x');",
        )
        .expect("table");
    let rows = term_evidence_rows(&e.store).expect("rows");
    assert_eq!(rows.len(), 2);
    let ct = rows.iter().find(|r| r.term == "CT").expect("CT");
    assert_eq!(ct.expansion.as_deref(), Some("Compost Tracker"));
    assert!((ct.strength - 0.9).abs() < 1e-12);
    assert_eq!(ct.consistent, Some(true));
    let zed = rows.iter().find(|r| r.term == "Zed").expect("Zed");
    assert!((zed.strength - 1.0).abs() < 1e-12);
    assert_eq!(zed.quote, "a gardener");
    assert!(zed.expansion.is_none());
}

#[test]
fn decision_ids_are_content_hashes_and_inserts_are_idempotent() {
    // D90: `d2-<8 digit registry-log line>-<24 hex>`; no clock and no pid in it; the same content gives the same row
    let e = env(&[]);
    let d = NewDecision {
        surface_key: "ct".into(),
        surface: "CT".into(),
        state: "auto".into(),
        action: Some("alias".into()),
        entity_id: Some("compost-tracker".into()),
        confidence: Some(0.92),
        decided_at: Some("2026-03-01T00:00:00Z".into()),
        detail: Some("{\"members\": [\"CT\"]}".into()),
        log_dir: Some(e.ws.corpus_dir.clone()),
        ..NewDecision::default()
    };
    let id1 = insert_decision(&e.store, &d).expect("insert");
    let id2 = insert_decision(&e.store, &d).expect("insert");
    assert_eq!(id1, id2);
    assert!(id1.starts_with("d2-00000001-"), "{id1}");
    assert_eq!(id1.len(), "d2-00000001-".len() + 24);
    let later = NewDecision {
        decided_at: Some("2031-01-01T00:00:00Z".into()),
        ..d.clone()
    };
    assert_eq!(
        insert_decision(&e.store, &later).expect("insert"),
        id1,
        "the clock is not part of the id"
    );
    assert_eq!(
        e.store
            .query("SELECT * FROM auto_decisions", &[])
            .expect("rows")
            .len(),
        1
    );
}

#[test]
fn held_rows_are_derived_one_per_group_and_dropped_when_decided() {
    let e = env(&[]);
    let r = eval(
        &e,
        &["thing"],
        "unknown",
        "Thing",
        &[src_ev("advisory", "people", Some("Thing One"), 0.95)],
    );
    let keys = vec!["thing".to_string()];
    record_held(&e.store, &keys, "Thing", &["Thing".to_string()], &r).expect("held");
    record_held(&e.store, &keys, "Thing", &["Thing".to_string()], &r).expect("held again");
    let rows = e
        .store
        .query("SELECT state, detail, action FROM auto_decisions", &[])
        .expect("rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(row_str(&rows[0], "state"), Some("held"));
    assert_eq!(row_str(&rows[0], "detail"), Some("advisory_source_cannot_create"));
    assert_eq!(row_str(&rows[0], "action"), Some("new_entity"));
    drop_held(&e.store, &keys).expect("drop");
    assert_eq!(
        e.store
            .query("SELECT 1 FROM auto_decisions", &[])
            .expect("rows")
            .len(),
        0
    );
}

// ------------------------------------------------------------------------------------------------------ run

const DOC: &str = "Compost Tracker (CT) is a service that tracks piles.";

fn ct_env() -> Env {
    let e = env(&[(
        "compost-tracker",
        "Service",
        "Compost Tracker",
        &["Compost Tracker"],
    )]);
    stage(&e.store, "f1", "CT", "compost-tracker", "d1");
    e
}

#[test]
fn run_applies_an_alias_decision_logs_it_and_is_idempotent() {
    let e = ct_env();
    let rep = run_quiet(&e, &run_opts(&e, docs(&[("d1", DOC)])));
    assert_eq!(rep.evaluated, vec!["CT".to_string()]);
    assert_eq!(rep.applied.len(), 1, "{rep:?}");
    let a = &rep.applied[0];
    assert_eq!(a.entity_id, "compost-tracker");
    assert_eq!(a.res.action.as_deref(), Some("alias"));
    assert_eq!(a.promoted, 1);
    assert_eq!(rep.candidates.len(), 1);
    assert_eq!(rep.candidates[0].applied, Some(true));
    assert_eq!(rep.scanned_docs, vec!["d1".to_string()]);

    let clar = e
        .store
        .query(
            "SELECT status, entity_id FROM clarifications WHERE surface='CT'",
            &[],
        )
        .expect("clar");
    assert_eq!(row_str(&clar[0], "status"), Some("auto"));
    let dec = e.store.query("SELECT * FROM auto_decisions", &[]).expect("dec");
    assert_eq!(dec.len(), 1);
    assert_eq!(row_str(&dec[0], "state"), Some("auto"));
    assert_eq!(row_str(&dec[0], "action"), Some("alias"));
    assert_eq!(row_str(&dec[0], "decision_id"), Some(a.decision_id.as_str()));
    assert_eq!(row_str(&dec[0], "audit_id"), Some(a.audit_id.as_str()));
    let touched: Value =
        serde_json::from_str(row_str(&dec[0], "touched_json").expect("touched")).expect("json");
    assert_eq!(touched["facts"].as_array().map(Vec::len), Some(1));
    assert!(touched["entity"].is_null());
    let log = log_lines(&e);
    let auto = log
        .iter()
        .find(|l| l["status"] == "auto_decision")
        .expect("auto_decision line");
    assert_eq!(auto["decision_id"], json!(a.decision_id));
    assert_eq!(auto["action"], json!("alias"));
    assert_eq!(auto["members"], json!(["CT"]));
    assert_eq!(auto["type"], Value::Null);
    assert!(auto["log_lines"].as_array().is_some_and(|l| !l.is_empty()));
    assert!(
        log.iter()
            .any(|l| l["status"] == "alias" && l["auto"] == json!(true))
    );
    // the ledger and the scan rows are written
    assert_eq!(
        e.store
            .query("SELECT * FROM auto_ledger", &[])
            .expect("ledger")
            .len(),
        1
    );
    assert_ne!(
        e.store
            .query("SELECT * FROM scan_evidence", &[])
            .expect("scan")
            .len(),
        0
    );
    // a second run decides nothing new: the document did not change
    let again = run_quiet(&e, &run_opts(&e, docs(&[("d1", DOC)])));
    assert!(
        again.applied.is_empty() && again.evaluated.is_empty() && again.candidates.is_empty(),
        "{again:?}"
    );
    assert_eq!(
        e.store
            .query("SELECT * FROM auto_decisions", &[])
            .expect("dec")
            .len(),
        1
    );
    // provenance of the live decision
    let p = provenance_maps(&e.store).expect("prov");
    assert_eq!(p.facts.len(), 1);
    assert!(
        p.facts.values().all(|t| t == "auto (confidence 0.92, 1 doc)"),
        "{p:?}"
    );
}

#[test]
fn dry_run_writes_nothing() {
    let e = ct_env();
    let mut o = run_opts(&e, docs(&[("d1", DOC)]));
    o.dry_run = true;
    let mut out = Vec::new();
    o.quiet = false;
    let rep = run(&e.store, &e.ws, &o, &mut out).expect("run");
    assert_eq!(rep.applied.len(), 0);
    assert_eq!(rep.candidates.len(), 1);
    assert_eq!(rep.candidates[0].applied, Some(false));
    assert_eq!(rep.candidates[0].status, "promote");
    assert_eq!(
        e.store
            .query("SELECT * FROM auto_decisions", &[])
            .expect("dec")
            .len(),
        0
    );
    assert_eq!(
        e.store
            .query("SELECT * FROM auto_ledger", &[])
            .expect("ledger")
            .len(),
        0
    );
    assert_eq!(log_lines(&e).len(), 0);
    let text = String::from_utf8(out).expect("utf8");
    assert!(text.starts_with("DRY-RUN auto: evaluated 1 group(s); 1 candidate(s), 0 applied, 0 contradicted, 0 auto decision(s) re-opened\n"));
    assert!(text.contains("  DRY-RUN would apply 'CT' alias -> compost-tracker confidence 0.92: phrase_initialism in 1 doc(s)\n"), "{text}");
}

#[test]
fn run_flags_a_contradiction_once() {
    let e = env(&[]);
    stage(&e.store, "f1", "SE", "x", "d1");
    let d = docs(&[
        ("d1", "SE, short for Sync Engine, runs nightly."),
        ("d2", "SE, short for Seed Exchange, runs weekly."),
    ]);
    let rep = run_quiet(&e, &run_opts(&e, d.clone()));
    assert_eq!(rep.flagged.len(), 1, "{rep:?}");
    assert!(rep.flagged[0].reason.starts_with("conflicting definitions: "));
    assert_eq!(rep.applied.len(), 0);
    let rows = e
        .store
        .query("SELECT state FROM auto_decisions", &[])
        .expect("rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(row_str(&rows[0], "state"), Some("contradicted"));
    assert_eq!(
        log_lines(&e)
            .iter()
            .filter(|l| l["status"] == "auto_flag")
            .count(),
        1
    );
    // the same flag is not written twice
    let mut o = run_opts(&e, d);
    o.full = true;
    let again = run_quiet(&e, &o);
    assert_eq!(again.flagged.len(), 1);
    assert_eq!(
        e.store
            .query("SELECT 1 FROM auto_decisions", &[])
            .expect("rows")
            .len(),
        1
    );
    assert_eq!(
        log_lines(&e)
            .iter()
            .filter(|l| l["status"] == "auto_flag")
            .count(),
        1
    );
}

#[test]
fn a_new_entity_from_two_documents_then_later_evidence_reopens_it() {
    let e = env(&[]);
    stage(&e.store, "f1", "MCS", "x", "d1");
    let d = docs(&[
        ("d1", "MCS, short for Mulch Compost Service, is a service."),
        ("d2", "The Mulch Compost Service (MCS) is a service."),
    ]);
    let rep = run_quiet(&e, &run_opts(&e, d.clone()));
    assert_eq!(rep.applied.len(), 1, "{rep:?}");
    assert_eq!(rep.applied[0].res.action.as_deref(), Some("new"));
    assert_eq!(
        e.store
            .entity_type("mulch-compost-service")
            .expect("type")
            .as_deref(),
        Some("Service")
    );
    // a later document that expands MCS differently re-opens the decision (never changes it silently)
    let mut later = d;
    later.push((
        "d3".into(),
        DocEntry {
            text: "MCS, short for Money Control System, is a service.".into(),
            meta: json!({"type": "DESIGN_DOC", "date": "2026-03-02", "file": "d3.md"}),
        },
    ));
    let rep = run_quiet(&e, &run_opts(&e, later));
    assert_eq!(rep.reevaluated.len(), 1, "{rep:?}");
    assert!(
        rep.reevaluated[0]
            .1
            .contains("auto created it from ['Mulch Compost Service']"),
        "{:?}",
        rep.reevaluated
    );
    let st = e
        .store
        .query("SELECT state FROM auto_decisions ORDER BY state", &[])
        .expect("rows");
    assert_eq!(row_str(&st[0], "state"), Some("auto_contradicted"));
    assert!(
        log_lines(&e)
            .iter()
            .any(|l| l["status"] == "auto_flag" && l["state"] == "auto_contradicted")
    );
    let p = provenance_maps(&e.store).expect("prov");
    assert!(p.entities.values().all(|t| t.ends_with(" CONTRADICTED")), "{p:?}");
}

#[test]
fn thresholds_only_ever_rise_with_min_confidence() {
    let e = ct_env();
    let mut o = run_opts(&e, docs(&[("d1", DOC)]));
    o.min_confidence = Some(0.95);
    let rep = run_quiet(&e, &o);
    assert_eq!(rep.applied.len(), 0);
    assert_eq!(
        rep.skipped,
        vec![("CT".to_string(), "confidence 0.92 < 0.95".to_string())]
    );
    assert_eq!(rep.candidates[0].status, "below");
}

// ------------------------------------------------------------------------------------------------------ replay parity

fn dump(store: &dyn Store) -> Value {
    let q = |sql: &str| -> Vec<Value> {
        store
            .query(sql, &[])
            .expect("q")
            .into_iter()
            .map(Value::Object)
            .collect()
    };
    json!({"decisions": q("SELECT * FROM auto_decisions ORDER BY decision_id"),
           "audit": q("SELECT audit_id, seq, created_at, actor, source, action, surfaces_json, answer, undone_at FROM review_audit ORDER BY seq"),
           "audit_before": q("SELECT audit_id, before_json FROM review_audit ORDER BY audit_id"),
           "clarifications": q("SELECT id, surface, first_doc, status, entity_id, kind, resolved_at FROM clarifications ORDER BY id")})
}

fn norm_json_cols(v: &mut Value) {
    // JSON text columns are compared parsed (key order of a Python `json.dumps` is insertion order)
    if let Some(a) = v.as_array_mut() {
        for row in a {
            if let Some(o) = row.as_object_mut() {
                for (k, x) in o.iter_mut() {
                    if k.ends_with("_json")
                        && let Some(s) = x.as_str()
                    {
                        *x = serde_json::from_str(s).unwrap_or(Value::Null);
                    }
                }
            }
        }
    }
}

#[test]
fn replay_event_matches_the_engines_replay_line_by_line() {
    let events: Vec<Value> = vec![
        json!({"status": "auto_decision", "surface": "CT", "surface_key": "ct", "members": ["CT", "C.T."], "action": "alias",
               "entity_id": "compost-tracker", "type": null, "confidence": 0.92, "rule": {"route": "alias"},
               "evidence": [{"doc": "d1", "quote": "q"}], "decided_at": "2026-03-01T00:00:00Z", "decision_id": "dec-1",
               "audit_id": "aud-1", "touched": {"facts": ["f"], "records": [], "entity": null}, "log_lines": ["{\"x\": 1}"]}),
        json!({"status": "auto_decision", "surface": "MCS", "surface_key": "mcs", "members": ["MCS"], "action": "new_entity",
               "entity_id": "mcs2", "type": "Service", "confidence": 0.95, "rule": {}, "evidence": [],
               "decided_at": "2026-03-02T00:00:00Z", "decision_id": "dec-2", "audit_id": "aud-2",
               "touched": {"facts": [], "records": ["r1"], "entity": "mcs2"}, "sources": ["people"],
               "external_refs": [{"source": "people", "id": 7, "url": null}]}),
        json!({"status": "auto_decision", "surface": "No Audit", "action": "alias", "entity_id": "compost-tracker",
               "decided_at": "2026-03-03T00:00:00Z", "decision_id": "dec-3"}),
        json!({"status": "auto_confirmed", "surface": "CT", "surface_key": "ct", "decision_id": "dec-1",
               "entity_id": "compost-tracker", "action": "alias", "decided_at": "2026-03-04T00:00:00Z"}),
        json!({"status": "auto_confirmed", "surface": "MCS", "surface_key": "mcs", "decision_id": "dec-2",
               "entity_id": "mcs2", "action": "new_entity", "decided_at": "2026-03-04T00:00:00Z"}),
        json!({"status": "auto_flag", "state": "contradicted", "surface": "SE", "surface_key": "se", "decision_id": "flag-1",
               "confidence": 0.5, "evidence": [], "rule": {}, "detail": "conflicting", "decided_at": "2026-03-05T00:00:00Z"}),
        json!({"status": "auto_flag", "state": "auto_contradicted", "surface": "No Audit", "surface_key": "no audit",
               "decision_id": "flag-2", "target_decision_id": "dec-3", "detail": "later evidence", "decided_at": "2026-03-06T00:00:00Z"}),
        json!({"status": "auto_reverted", "surface": "No Audit", "surface_key": "no audit", "decision_id": "dec-3",
               "decided_at": "2026-03-07T00:00:00Z"}),
        json!({"status": "auto_reverted", "surface": "Unknown", "surface_key": "unknown", "decision_id": "dec-9",
               "decided_at": "2026-03-07T00:00:00Z"}),
    ];
    let a = env(&[("compost-tracker", "Service", "Compost Tracker", &[])]);
    let b = env(&[("compost-tracker", "Service", "Compost Tracker", &[])]);
    for ev in &events {
        let raw = tks_core::pyval::py_json_dumps(ev);
        tks_engine::seed::replay(&a.store, ev, &raw).expect("engine replay");
        replay_event(&b.store, ev, &raw).expect("replay_event");
        // replaying the same line again changes nothing
        replay_event(&b.store, ev, &raw).expect("replay_event again");
    }
    let (mut da, mut db) = (dump(&a.store), dump(&b.store));
    for k in ["decisions", "audit_before"] {
        norm_json_cols(&mut da[k]);
        norm_json_cols(&mut db[k]);
    }
    assert_eq!(da, db);
    let states: Vec<String> = db["decisions"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|r| {
            format!(
                "{}:{}",
                r["decision_id"].as_str().unwrap_or("?"),
                r["state"].as_str().unwrap_or("?")
            )
        })
        .collect();
    assert_eq!(
        states,
        [
            "dec-1:confirmed",
            "dec-2:confirmed",
            "dec-3:reverted",
            "dec-9:reverted",
            "flag-1:contradicted"
        ]
    );
    let _ = (&a.dir, &b.dir);
}

// ------------------------------------------------------------------------------------------------------ review

#[test]
fn decision_texts() {
    let row = |state: &str, detail: Option<&str>| -> tks_store::Row {
        let v = json!({"state": state, "surface": "CT", "entity_id": "compost-tracker", "action": "alias", "confidence": 0.923,
                       "created_at": "2026-03-01T00:00:00Z", "detail": detail,
                       "evidence_json": "[{\"doc\": \"d1\", \"quote\": \"Compost Tracker (CT)\", \"pattern\": \"phrase_initialism\"}, \
                                         {\"doc\": \"source:people\", \"quote\": \"Dee (g1)\", \"pattern\": \"source_scope\", \"origin\": \"source\", \
                                         \"source\": \"people\", \"trust\": \"authoritative\", \"url\": \"https://x/g1\"}]",
                       "rule_json": "{\"pattern\": \"phrase_initialism\", \"strength\": 0.92, \"fidelity\": 1.0, \"consistency\": 1.0, \
                                     \"match_factor\": 1.0, \"type_factor\": 1.0, \"bonus\": 0.0, \"threshold\": 0.85}"});
        v.as_object().cloned().expect("object")
    };
    let d = row("auto", None);
    assert_eq!(basis(&d), "confidence 0.92, 1 doc, source:people");
    assert_eq!(
        fmt_decision(&d, false),
        "[auto] 'CT' -> compost-tracker (alias) confidence 0.92, 1 doc(s), source:people, 2026-03-01T00:00:00Z\n\
         \x20   rule: phrase_initialism strength 0.92 x fidelity 1.0 x consistency 1.0 x match 1.0 x type 1.0 + bonus 0.0 (threshold 0.85)\n\
         \x20   \"Compost Tracker (CT)\"  [d1, phrase_initialism]\n\
         \x20   \"Dee (g1)\"  [source:people, source_scope] authoritative https://x/g1"
    );
    let flagged = row("auto_contradicted", Some("d2 disagrees"));
    assert!(fmt_decision(&flagged, true).contains("\n    FLAG: d2 disagrees"));
    let mut held = row("held", Some("advisory_source_cannot_create"));
    held.insert(
        "rule_json".into(),
        json!("{\"trust\": [\"advisory\"], \"sources\": [\"people\"]}"),
    );
    held.insert("action".into(), Value::Null);
    held.insert("entity_id".into(), Value::Null);
    let t = fmt_decision(&held, false);
    assert!(t.starts_with("[held] 'CT' -> - (flag) confidence 0.92"), "{t}");
    assert!(t.contains("    HELD: advisory_source_cannot_create - advisory source evidence (people) cannot create an entity on its own; answer it in the queue, or add documents / a glossary row"), "{t}");
}

#[test]
fn auto_log_and_the_one_key_review() {
    let e = ct_env();
    let mut out = Vec::new();
    assert_eq!(auto_log(&e.store, &mut out, 100).expect("log").len(), 0);
    assert_eq!(
        String::from_utf8(out).expect("utf8"),
        "no automatic decisions yet\n"
    );
    let rep = run_quiet(&e, &run_opts(&e, docs(&[("d1", DOC)])));
    assert_eq!(rep.applied.len(), 1);
    let mut out = Vec::new();
    assert_eq!(auto_log(&e.store, &mut out, 100).expect("log").len(), 1);
    assert!(
        String::from_utf8(out)
            .expect("utf8")
            .starts_with("[auto] 'CT' -> compost-tracker (alias) confidence 0.92, 1 doc(s), ")
    );

    // `x` is unknown, `?` shows the evidence, `c` confirms: the clarification becomes a human decision
    let mut out = Vec::new();
    let mut input = Cursor::new(b"x\n?\nc\n".to_vec());
    let tally = auto_review(
        &e.store,
        20,
        &mut input,
        &mut out,
        Some(e.ws.corpus_dir.as_path()),
    )
    .expect("review");
    assert_eq!(tally.get("confirmed"), Some(&1));
    let text = String::from_utf8(out).expect("utf8");
    assert!(text.contains("unknown key\n"), "{text}");
    assert!(
        text.contains("  -> confirmed 'CT' -> compost-tracker as a human decision\n"),
        "{text}"
    );
    assert!(text.ends_with("\nsummary: confirmed=1\n"), "{text}");
    let clar = e
        .store
        .query("SELECT status FROM clarifications WHERE surface='CT'", &[])
        .expect("clar");
    assert_eq!(row_str(&clar[0], "status"), Some("alias"));
    assert_eq!(
        row_str(
            &e.store
                .query("SELECT state FROM auto_decisions", &[])
                .expect("dec")[0],
            "state"
        ),
        Some("confirmed")
    );
    assert!(log_lines(&e).iter().any(|l| l["status"] == "auto_confirmed"));
    // a confirmed decision is outside the review; end of input ends it
    let mut out = Vec::new();
    let tally = auto_review(&e.store, 20, &mut Cursor::new(Vec::new()), &mut out, None).expect("review");
    assert_eq!(tally.len(), 0);
    assert!(
        String::from_utf8(out)
            .expect("utf8")
            .ends_with("\nsummary: no decisions\n")
    );
}

#[test]
fn reverting_from_the_review_undoes_the_decision() {
    let e = ct_env();
    run_quiet(&e, &run_opts(&e, docs(&[("d1", DOC)])));
    let mut out = Vec::new();
    let tally = auto_review(
        &e.store,
        20,
        &mut Cursor::new(b"r\n".to_vec()),
        &mut out,
        Some(e.ws.corpus_dir.as_path()),
    )
    .expect("review");
    assert_eq!(
        tally.get("reverted"),
        Some(&1),
        "{}",
        String::from_utf8_lossy(&out)
    );
    let dec = e
        .store
        .query("SELECT state FROM auto_decisions", &[])
        .expect("dec");
    assert_eq!(row_str(&dec[0], "state"), Some("reverted"));
    assert!(log_lines(&e).iter().any(|l| l["status"] == "auto_reverted"));
    // append-only (RE-1): the decision line stays and a revert names it, so the replay leaves it out
    let raw = std::fs::read_to_string(e.ws.corpus_dir.join("registry_log.jsonl")).unwrap_or_default();
    let evs = tks_registry::parse(raw.lines(), true).expect("log");
    assert!(
        !tks_registry::live(&evs)
            .iter()
            .any(|x| x.status() == Some("auto_decision"))
    );
    // a reverted decision is never touched again
    let mut o = run_opts(&e, docs(&[("d1", DOC)]));
    o.full = true;
    let rep = run_quiet(&e, &o);
    assert_eq!(rep.applied.len(), 0);
    assert_eq!(
        rep.skipped,
        vec![(
            "CT".to_string(),
            "previously reverted/confirmed by a human".to_string()
        )]
    );
}

#[test]
fn print_run_lines() {
    let rep = Report {
        dry_run: false,
        evaluated: vec!["CT".into(), "SE".into()],
        reevaluated: vec![("X".into(), "why".into())],
        flagged: vec![Res {
            surface: "SE".into(),
            reason: "conflicting definitions: a vs b".into(),
            ..Res::default()
        }],
        held: vec![Res {
            surface: "Thing".into(),
            held_sources: vec!["people".into(), "wiki".into()],
            held_trust: vec!["advisory".into(), "weak".into()],
            ..Res::default()
        }],
        ..Report::default()
    };
    let mut out = Vec::new();
    print_run(&rep, &mut out).expect("print");
    assert_eq!(
        String::from_utf8(out).expect("utf8"),
        "auto: evaluated 2 group(s); 0 candidate(s), 0 applied, 1 contradicted, 1 auto decision(s) re-opened\n\
         \x20 held 'Thing': advisory_source_cannot_create (people, wiki, advisory/weak)\n\
         \x20 contradicted 'SE': conflicting definitions: a vs b\n\
         \x20 auto_contradicted 'X': why\n"
    );
}

// ------------------------------------------------------------------------------------------------------ term_evidence, hook, sources

#[test]
fn term_evidence_rows_count_as_evidence_and_set_their_own_ledger_digest() {
    // the same scenario run through the Python reference: alias at 0.855, ledger digest 0465b49f00d468d70588
    let e = ct_env();
    e.store
        .execute_batch(
            "DROP TABLE term_evidence;\
             CREATE TABLE term_evidence (term_norm TEXT NOT NULL, term_surface TEXT NOT NULL, kind_guess TEXT, definition TEXT, \
             quote TEXT, doc TEXT NOT NULL, chunk TEXT NOT NULL, definition_form TEXT, expansion TEXT);\
             INSERT INTO term_evidence (term_norm, term_surface, definition, definition_form, quote, doc, chunk) \
             VALUES ('ct', 'CT', 'Compost Tracker', 'expansion', 'CT stands for Compost Tracker', 'd9', '0');",
        )
        .expect("table");
    let rep = run_quiet(&e, &run_opts(&e, Vec::new()));
    assert_eq!(rep.changed_docs, vec!["d9".to_string()]);
    assert_eq!(rep.applied.len(), 1, "{rep:?}");
    assert_eq!(rep.applied[0].res.action.as_deref(), Some("alias"));
    assert!((rep.applied[0].res.confidence - 0.855).abs() < 1e-12);
    assert_eq!(rep.applied[0].res.rule["fidelity"], json!(0.95));
    let ledger = e
        .store
        .query("SELECT doc, source, digest FROM auto_ledger", &[])
        .expect("ledger");
    assert_eq!(ledger.len(), 1);
    assert_eq!(row_str(&ledger[0], "source"), Some("term_evidence"));
    assert_eq!(row_str(&ledger[0], "digest"), Some("0465b49f00d468d70588"));
}

#[test]
fn after_ingest_reads_the_manifest_in_file_order_and_respects_the_policy() {
    let e = ct_env();
    let corpus = &e.ws.corpus_dir;
    // the manifest is read in FILE order (z-doc before a-doc), as Python's json.loads does
    std::fs::write(
        corpus.join("manifest.json"),
        r#"{"z-doc": {"file": "z.md", "type": "DESIGN_DOC", "date": "2026-03-01"},
            "a-doc": {"file": "a.md", "type": "DESIGN_DOC", "date": "2026-03-01"},
            "gone": {"file": "missing.md", "type": "NOTE", "date": "2026-03-01"}}"#,
    )
    .expect("manifest");
    std::fs::write(corpus.join("docs/z.md"), DOC).expect("doc");
    std::fs::write(corpus.join("docs/a.md"), "Nothing to see.").expect("doc");
    let order: Vec<String> = crate::run::docs_from_manifest(&e.ws, None)
        .into_iter()
        .map(|(d, _)| d)
        .collect();
    assert_eq!(order, vec!["z-doc".to_string(), "a-doc".to_string()]);
    let only = vec!["a-doc".to_string()];
    let one: Vec<String> = crate::run::docs_from_manifest(&e.ws, Some(&only))
        .into_iter()
        .map(|(d, _)| d)
        .collect();
    assert_eq!(one, vec!["a-doc".to_string()]);

    // policy off (TKS_AUTO=0): nothing happens
    let mut off = e.ws.clone();
    off.policies.auto_promotion.enabled = false;
    assert!(
        crate::run::after_ingest(&e.store, &off, None, None)
            .expect("hook")
            .is_none()
    );
    assert_eq!(
        e.store
            .query("SELECT 1 FROM auto_decisions", &[])
            .expect("rows")
            .len(),
        0
    );
    // only the documents just applied are evaluated
    let rep = crate::run::after_ingest(&e.store, &e.ws, Some(&only), None)
        .expect("hook")
        .expect("report");
    assert_eq!(rep.evaluated.len(), 0, "{rep:?}");
    let rep = crate::run::after_ingest(&e.store, &e.ws, Some(&["z-doc".to_string()]), None)
        .expect("hook")
        .expect("report");
    assert_eq!(rep.applied.len(), 1, "{rep:?}");
    assert!(log_lines(&e).iter().any(|l| l["status"] == "auto_decision"));
}

/// The transcripts the Python reference prints for the same scripted input (timestamps removed).
#[test]
fn review_transcripts_are_those_of_the_reference() {
    let strip = |s: &str| -> String {
        regex::Regex::new(r", \d{4}-\d\d-\d\dT[\d:]+Z")
            .expect("pattern")
            .replace_all(s, "")
            .into_owned()
    };
    let head = "auto-review: 1 decision(s). keys: c confirm (becomes a human decision) | r revert | l leave | ? evidence | q quit\n";
    let card = "\n[1/1] [auto] 'CT' -> compost-tracker (alias) confidence 0.92, 1 doc(s)\n    rule: phrase_initialism strength 0.92 x fidelity 1.0 x consistency 1.0 x match 1.0 x type 1.0 + bonus 0.0 (threshold 0.85)\n    \"Compost Tracker (CT)\"  [d1, phrase_initialism]\n";
    let evidence = "[auto] 'CT' -> compost-tracker (alias) confidence 0.92, 1 doc(s)\n    rule: phrase_initialism strength 0.92 x fidelity 1.0 x consistency 1.0 x match 1.0 x type 1.0 + bonus 0.0 (threshold 0.85)\n    \"Compost Tracker (CT)\"  [d1, phrase_initialism]\n";
    let cases: [(&str, String); 5] = [
        (
            "x\n?\nc\n",
            format!(
                "{head}{card}c/r/l/?/q: x\nunknown key\n{card}c/r/l/?/q: ?\n{evidence}{card}c/r/l/?/q: c\n  -> confirmed 'CT' -> compost-tracker as a human decision\n\nsummary: confirmed=1\n"
            ),
        ),
        (
            "r\n",
            format!(
                "{head}{card}c/r/l/?/q: r\n  -> undid alias alias:compost-tracker (CT)\n\nsummary: reverted=1\n"
            ),
        ),
        (
            "q\n",
            format!("{head}{card}c/r/l/?/q: q\n\nsummary: no decisions\n"),
        ),
        ("", format!("{head}{card}c/r/l/?/q: \n\nsummary: no decisions\n")),
        ("l\n", format!("{head}{card}c/r/l/?/q: l\n\nsummary: left=1\n")),
    ];
    for (keys, want) in cases {
        let e = ct_env();
        run_quiet(&e, &run_opts(&e, docs(&[("d1", DOC)])));
        let mut out = Vec::new();
        auto_review(
            &e.store,
            20,
            &mut Cursor::new(keys.as_bytes().to_vec()),
            &mut out,
            Some(e.ws.corpus_dir.as_path()),
        )
        .expect("review");
        assert_eq!(
            strip(&String::from_utf8(out).expect("utf8")),
            want,
            "input {keys:?}"
        );
    }
}

/// ED-3 class: an automatic decision never gives a group member to one entity (alias) or to a new entity when the member's folded
/// form already IS a form of another registry entity (an acronym's expansion that folds onto a package name); it is flagged
/// `contradicted` for review instead. Near-misses and the target's own forms still promote; unrelated entities change nothing.
#[test]
#[allow(clippy::too_many_lines)] // one table of variants
fn class_auto_alias_never_takes_another_entitys_folded_name() {
    struct C {
        doc: &'static str,
        other: (&'static str, &'static str, &'static [&'static str]),
        members: &'static [&'static str],
        exp: &'static str,
        want: &'static str,
    }
    let cases = [
        // positives: the member folds onto the other entity's name, alias, id; camel case, hyphens, underscores, case, plural
        C {
            doc: "em-20290114-01",
            other: ("haldenledgerservice", "HaldenLedgerService", &[]),
            members: &["HLS", "Halden Ledger service"],
            exp: "Halden Ledger",
            want: "contradicted",
        },
        C {
            doc: "tk-20290302-04",
            other: ("hls-pipeline", "Halden Ledger Service", &[]),
            members: &["HLS", "halden-ledger-service"],
            exp: "Halden Ledger",
            want: "contradicted",
        },
        C {
            doc: "ms-20300610-02",
            other: ("hls-pkg", "HLS package", &["halden ledger service"]),
            members: &["Halden_Ledger_Service", "HLS"],
            exp: "Halden Ledger",
            want: "contradicted",
        },
        C {
            doc: "sl-20301111-07",
            other: ("haldenledgerservice", "Ledger Thing", &[]),
            members: &["HLS", "HALDEN LEDGER SERVICE"],
            exp: "Halden Ledger",
            want: "contradicted",
        },
        C {
            doc: "bu-20310105-01",
            other: ("haldenledgerservice", "HaldenLedgerService", &[]),
            members: &["HLS", "Halden Ledger Services"],
            exp: "Halden Ledger",
            want: "contradicted",
        },
        C {
            doc: "em-20310420-03",
            other: ("haldenledgerservice", "HaldenLedgerService", &[]),
            members: &["Halden Ledger service", "HLS"],
            exp: "Halden Ledger",
            want: "contradicted",
        },
        // negatives: the member is the target's own form; one word more; no other entity on the name
        C {
            doc: "tk-20290909-01",
            other: ("orvik-desk", "Orvik Desk", &[]),
            members: &["HLS", "Halden Ledger"],
            exp: "Halden Ledger",
            want: "promote",
        },
        C {
            doc: "ms-20300101-05",
            other: ("haldenledgerservice", "HaldenLedgerService", &[]),
            members: &["HLS", "Halden Ledger service desk"],
            exp: "Halden Ledger",
            want: "promote",
        },
        C {
            doc: "sl-20311201-02",
            other: ("pellmar-queue", "Pellmar Queue", &["PMQ"]),
            members: &["HLS"],
            exp: "Halden Ledger",
            want: "promote",
        },
    ];
    for grow in [0usize, 25] {
        for c in &cases {
            let mut ents: Vec<(String, String, String, Vec<String>)> = vec![
                (
                    "halden-ledger".into(),
                    "Service".into(),
                    "Halden Ledger".into(),
                    vec!["Halden Ledger".into()],
                ),
                (
                    c.other.0.into(),
                    "Service".into(),
                    c.other.1.into(),
                    c.other.2.iter().map(|a| (*a).to_string()).collect(),
                ),
            ];
            for i in 0..grow {
                ents.push((
                    format!("unrelated-{i}"),
                    "Concept".into(),
                    format!("Zentrix Widget {i}"),
                    vec![],
                ));
            }
            let refs: Vec<(&str, &str, &str, Vec<&str>)> = ents
                .iter()
                .map(|(a, b, n, al)| {
                    (
                        a.as_str(),
                        b.as_str(),
                        n.as_str(),
                        al.iter().map(String::as_str).collect(),
                    )
                })
                .collect();
            let refs2: Vec<(&str, &str, &str, &[&str])> = refs
                .iter()
                .map(|(a, b, n, al)| (*a, *b, *n, al.as_slice()))
                .collect();
            let e = env(&refs2);
            let members: Vec<String> = c.members.iter().map(|m| (*m).to_string()).collect();
            let keys = vec!["hls".to_string()];
            let g = GroupFacts {
                keys: &keys,
                type_guess: "unknown",
                head: "HLS",
                members: &members,
            };
            let r = evaluate_group(
                &e.store,
                &index(&e.store),
                &g,
                &[ev("HLS", Some(c.exp), "phrase_initialism", 0.92, c.doc)],
                &|_| None,
                &CFG,
            )
            .expect("evaluate");
            assert_eq!(
                r.status, c.want,
                "{} {:?} (+{grow} unrelated): {}",
                c.doc, c.members, r.reason
            );
            if c.want == "contradicted" {
                assert!(r.reason.contains(c.other.0), "{}: {}", c.doc, r.reason);
            } else {
                assert_eq!(r.entity_id.as_deref(), Some("halden-ledger"));
            }
        }
    }
    // the new-entity route: a member that already names another entity never founds a second one
    let e = env(&[("quorvanegateway", "Service", "QuorvaneGateway", &[])]);
    let members = vec!["QGR".to_string(), "Quorvane gateway".to_string()];
    let keys = vec!["qgr".to_string()];
    let g = GroupFacts {
        keys: &keys,
        type_guess: "unknown",
        head: "QGR",
        members: &members,
    };
    let evs = [
        ev(
            "QGR",
            Some("Quorvane Grid Router"),
            "glossary_table",
            0.95,
            "bu-20300303-01",
        ),
        ev(
            "QGR",
            Some("Quorvane Grid Router"),
            "phrase_initialism",
            0.92,
            "em-20300304-02",
        ),
    ];
    let r = evaluate_group(&e.store, &index(&e.store), &g, &evs, &|_| None, &CFG).expect("evaluate");
    assert_eq!(r.status, "contradicted", "{}", r.reason);
    assert!(r.reason.contains("a new entity"), "{}", r.reason);
    // near-misses (conformance l1.session, a person group `Mira Kahn` below the threshold): a group that would NOT promote keeps
    // its own status (below / a new entity short of documents); ED-3 never turns a quiet group into a review item
    for (strength, pattern, docs) in [
        (0.30, "phrase_initialism", &["em-20300701-01"][..]),
        (0.92, "phrase_initialism", &["em-20300702-01"][..]),
    ] {
        let evs: Vec<_> = docs
            .iter()
            .map(|d| ev("QGR", Some("Quorvane Grid Router"), pattern, strength, d))
            .collect();
        let r = evaluate_group(&e.store, &index(&e.store), &g, &evs, &|_| None, &CFG).expect("evaluate");
        assert_eq!(r.status, "below", "{strength} {docs:?}: {}", r.reason);
        assert!(!r.rule.contains_key("names_other"), "{}", r.reason);
    }
}
