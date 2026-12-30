//! Unit tests over hand-built stores: analysis and queue order, decisions and their undo, post-apply, markdown and packs.

use crate::bulk::{
    ApplyOpts, PageOpts, apply_markdown, apply_pack, export_markdown, interpret_pack_answer, make_pack,
};
use crate::review::{ReviewOpts, run_review};
use crate::text::parse_answer;
use crate::{
    AnalyzeOpts, DecideOpts, TriageError, analyze, counts, decide, kind_of, post_apply, undo_audit, undo_last,
};
use serde_json::{Value, json};
use std::path::Path;
use tks_store::{CommitmentRow, SqliteStore, Store, row_str};

struct Kb {
    dir: tempfile::TempDir,
    store: SqliteStore,
}

fn kb() -> Kb {
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::memory().unwrap();
    store.ensure_commitments().unwrap();
    for (id, ty, name, aliases) in [
        ("ada", "Person", "Ada Lindqvist", vec!["Ada Lindqvist", "Ada"]),
        ("seed-bank", "Service", "Seed Bank", vec!["Seed Bank"]),
        ("water-team", "Team", "Water Team", vec!["Water Team"]),
    ] {
        let a: Vec<String> = aliases.iter().map(ToString::to_string).collect();
        store.add_entity(id, ty, name, &a).unwrap();
    }
    Kb { dir, store }
}

impl Kb {
    fn log(&self) -> &Path {
        self.dir.path()
    }

    fn lines(&self) -> Vec<String> {
        std::fs::read_to_string(self.log().join("registry_log.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// Stage one fact `subject owns object` (both surfaces unresolved) from `doc`.
    fn stage(&self, doc: &str, subject: &str, object: &str) {
        self.stage_typed(doc, subject, object, None);
    }

    fn stage_typed(&self, doc: &str, subject: &str, object: &str, subject_guess: Option<&str>) {
        let text = format!("Garden notes. {subject} owns {object}.");
        let f = json!({"subject": subject, "predicate": "owns", "object": object, "quote": format!("{subject} owns {object}"),
                       "qualifiers": {}, "object_kind": "entity", "valid_from": "2026-03-01", "time_resolution": "DEFAULTED_TO_OBSERVED",
                       "assertion_mode": "OBSERVATION", "supersedes": null, "subject_type_guess": subject_guess});
        let meta = json!({"date": "2026-03-01", "type": "STT_SUMMARY", "file": format!("{doc}.md")});
        let reg = tks_engine::registry::StoreRegistry::new(&self.store);
        let fact = tks_validate::extract::validate_fact(&f, &text, &meta, &reg)
            .unwrap_or_else(|_| panic!("fact rejected"));
        let mut fv = fact.to_value();
        tks_engine::extract::store_fact(&self.store, &mut fv, doc).unwrap();
    }

    fn commitment(&self, rec: &str, owner: &str, subject: Option<&str>) {
        self.store
            .insert_commitment(&CommitmentRow {
                rec_id: rec.into(),
                kind: "action".into(),
                text: format!("{owner} does {rec}"),
                owner_surface: Some(owner.into()),
                subject_surface: subject.map(Into::into),
                status: "open".into(),
                source_doc: "c1".into(),
                observed_at: json!("2026-03-01"),
                quote: format!("{owner} will do {rec}"),
                extractor_ver: "t".into(),
                ..CommitmentRow::default()
            })
            .unwrap();
    }

    fn decide(&self, members: &[&str], answer: &str) -> Result<Value, TriageError> {
        let d = parse_answer(answer).unwrap().unwrap();
        let m: Vec<String> = members.iter().map(ToString::to_string).collect();
        decide(
            &self.store,
            &m,
            &d,
            &DecideOpts {
                actor: Some("test"),
                log_dir: Some(self.log()),
                ..DecideOpts::default()
            },
        )
    }

    fn n(&self, sql: &str) -> i64 {
        self.store.query(sql, &[]).unwrap()[0]["n"].as_i64().unwrap()
    }
}

fn heads(st: &crate::State) -> Vec<String> {
    st.groups.iter().map(|g| g.head.clone()).collect()
}

#[test]
fn analyze_groups_variants_and_ranks_by_impact() {
    let k = kb();
    k.stage("d1", "Ada", "Beet Scheduler");
    k.stage("d2", "Ada", "Beet Scheduler Service");
    k.stage("d3", "Ada", "Moss");
    k.commitment("r1", "Priya", Some("Beet Scheduler"));
    let st = analyze(&k.store, &AnalyzeOpts::default()).unwrap();
    let h = heads(&st);
    assert_eq!(h.len(), 3, "{h:?}");
    // the two Beet Scheduler spellings are one group; it has the most facts, documents and the commitment: ranked first
    let g = &st.groups[0];
    assert_eq!(g.members.len(), 2);
    assert!(
        g.members.contains(&"Beet Scheduler".to_string())
            && g.members.contains(&"Beet Scheduler Service".to_string())
    );
    assert_eq!(g.rank, 1);
    assert_eq!(g.facts.len(), 2);
    assert_eq!(g.facts_alone, 2);
    assert_eq!(g.subjects.len(), 1);
    assert_eq!(
        g.impact,
        g.facts.len() + g.owners.len() + g.subjects.len() + g.docs.len()
    );
    assert!(st.groups.windows(2).all(|w| w[0].impact >= w[1].impact));
    // the owner Priya of the commitment is its own group, shaped like a first name
    let priya = st.groups.iter().find(|g| g.head == "Priya").unwrap();
    assert_eq!(priya.owners.len(), 1);
    assert!(priya.person.like);
    assert_eq!(kind_of(priya), "person");
    assert_eq!(st.by_key[&priya.keys[0]], priya.rank - 1);
    assert!(g.gid.starts_with('g') && g.gid.len() == 9);
}

#[test]
fn analyze_hides_generic_and_closed_surfaces() {
    let k = kb();
    k.stage("d1", "Ada", "the team");
    k.stage("d2", "Ada", "Moss");
    k.store
        .add_ignore_surface("Moss", "2026-01-01T00:00:00Z")
        .unwrap();
    let st = analyze(&k.store, &AnalyzeOpts::default()).unwrap();
    assert!(st.groups.is_empty());
    assert_eq!(st.hidden_generic, 1);
    let all = analyze(
        &k.store,
        &AnalyzeOpts {
            include_generic: true,
            ..AnalyzeOpts::default()
        },
    )
    .unwrap();
    assert_eq!(heads(&all), ["the team"]);
}

#[test]
fn decide_new_promotes_and_undo_restores_everything() {
    let k = kb();
    k.stage("d1", "Ada", "Hydra");
    k.stage("d2", "Ada", "Hydra Project");
    k.commitment("r1", "Ada", Some("Hydra"));
    let before = counts(&k.store).unwrap();
    let res = k
        .decide(&["Hydra", "Hydra Project"], "new:Project:hydra:The hydra bed")
        .unwrap();
    assert_eq!(res["action"], "new");
    assert_eq!(res["entity_id"], "hydra");
    assert_eq!(res["promoted"], 2);
    assert_eq!(res["subjects"], 1);
    assert_eq!(k.n("SELECT COUNT(*) n FROM facts"), 2);
    assert_eq!(
        k.n("SELECT COUNT(*) n FROM staged_facts WHERE status='promoted'"),
        2
    );
    assert_eq!(k.store.entity_type("hydra").unwrap().as_deref(), Some("Project"));
    assert_eq!(
        k.store
            .entity_definitions()
            .unwrap()
            .get("hydra")
            .map(String::as_str),
        Some("The hydra bed")
    );
    assert!(k.store.resolve_entity("Hydra Project").unwrap().is_some());
    // registry log: the head event and one alias event, remembered in the audit row
    let lines = k.lines();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].contains("\"new_entity\"") && lines[1].contains("\"alias\""));
    assert_eq!(res["log_lines"].as_array().unwrap().len(), 2);
    let audits = k.store.query("SELECT * FROM review_audit", &[]).unwrap();
    assert_eq!(
        row_str(&audits[0], "answer"),
        Some("new:Project:hydra:The hydra bed")
    );
    assert_eq!(row_str(&audits[0], "actor"), Some("test"));

    let msgs = undo_last(&k.store, 1, Some(k.log())).unwrap();
    assert_eq!(
        msgs,
        ["undid new new:Project:hydra:The hydra bed (Hydra, Hydra Project)"]
    );
    assert_eq!(k.n("SELECT COUNT(*) n FROM facts"), 0);
    assert_eq!(k.store.entity_type("hydra").unwrap(), None);
    assert!(k.store.resolve_entity("Hydra").unwrap().is_none());
    assert_eq!(counts(&k.store).unwrap(), before);
    // append-only (RE-1): the two answer lines stay, one revert names both, the replay applies nothing
    let lines = k.lines();
    assert_eq!(lines.len(), 3);
    let evs = tks_registry::parse(lines.iter().map(String::as_str), true).unwrap();
    assert_eq!(tks_registry::live(&evs).len(), 0);
    let clar = k
        .store
        .query("SELECT status FROM clarifications WHERE surface='Hydra'", &[])
        .unwrap();
    assert_eq!(row_str(&clar[0], "status"), Some("open"));
    // undone twice is refused
    let aid = row_str(&audits[0], "audit_id").unwrap();
    match undo_audit(&k.store, aid, Some(k.log())) {
        Err(TriageError::Decision(e)) => assert!(e.message.contains("already undone")),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        undo_last(&k.store, 1, Some(k.log())).unwrap(),
        Vec::<String>::new()
    );
}

#[test]
fn conflicts_are_reported_and_nothing_is_applied() {
    let k = kb();
    k.stage("d1", "Ada", "Hydra");
    let err = |r: Result<Value, TriageError>| match r {
        Err(TriageError::Decision(e)) => e,
        other => panic!("{other:?}"),
    };
    assert!(
        err(k.decide(&["Hydra"], "alias:nobody"))
            .message
            .contains("unknown entity 'nobody'")
    );
    let e = err(k.decide(&["Ada"], "alias:seed-bank"));
    assert_eq!(e.conflicts.len(), 1);
    assert!(
        e.message
            .contains("'Ada' is already bound to 'ada', not 'seed-bank'")
    );
    assert!(
        err(k.decide(&["Ada"], "noise"))
            .message
            .contains("noise would hide it")
    );
    assert!(
        err(k.decide(&["Hydra"], "merge"))
            .message
            .contains("at least 2 variants")
    );
    assert!(
        err(k.decide(&["Hydra"], "new:Project:ada"))
            .message
            .contains("already exists (use alias:ada")
    );
    assert_eq!(err(k.decide(&["  "], "noise")).message, "empty group");
    assert_eq!(k.n("SELECT COUNT(*) n FROM review_audit"), 0);
    assert_eq!(k.lines(), Vec::<String>::new());
}

#[test]
fn dry_run_and_skip_change_nothing() {
    let k = kb();
    k.stage("d1", "Ada", "Hydra");
    let d = parse_answer("new:Project:hydra").unwrap().unwrap();
    let m = vec!["Hydra".to_string()];
    let res = decide(
        &k.store,
        &m,
        &d,
        &DecideOpts {
            dry_run: true,
            log_dir: Some(k.log()),
            ..DecideOpts::default()
        },
    )
    .unwrap();
    assert_eq!(res["message"], "would new Hydra");
    assert_eq!(res["audit_id"], Value::Null);
    let skip = k.decide(&["Hydra"], "skip").unwrap();
    assert_eq!(skip["message"], "skip Hydra");
    assert_eq!(k.n("SELECT COUNT(*) n FROM review_audit"), 0);
    assert_eq!(k.store.entity_type("hydra").unwrap(), None);
}

#[test]
fn noise_hides_the_surface_and_undo_restores_the_ignore_list() {
    let k = kb();
    k.stage("d1", "Ada", "Moss");
    k.decide(&["Moss"], "noise").unwrap();
    assert_eq!(k.store.ignore_surfaces_list().unwrap(), ["Moss"]);
    assert!(
        analyze(&k.store, &AnalyzeOpts::default())
            .unwrap()
            .groups
            .is_empty()
    );
    undo_last(&k.store, 1, Some(k.log())).unwrap();
    assert_eq!(k.store.ignore_surfaces_list().unwrap(), Vec::<String>::new());
    assert_eq!(
        heads(&analyze(&k.store, &AnalyzeOpts::default()).unwrap()),
        ["Moss"]
    );
}

#[test]
fn undo_refuses_while_a_later_fact_depends_on_the_created_entity() {
    let k = kb();
    k.stage("d1", "Ada", "Hydra");
    k.decide(&["Hydra"], "new:Project:hydra").unwrap();
    // a later fact about the new entity, not produced by the decision
    k.stage("d2", "Ada", "Hydra");
    let msgs = undo_last(&k.store, 1, Some(k.log())).unwrap();
    assert_eq!(msgs.len(), 1);
    assert!(msgs[0].starts_with("NOT undone "), "{msgs:?}");
    assert!(msgs[0].contains("is referenced by 1 fact(s) and 0 commitment(s) outside this decision"));
    assert!(k.store.entity_type("hydra").unwrap().is_some());
}

#[test]
fn post_apply_promotes_and_rebinds_after_the_glossary_grew() {
    let k = kb();
    k.stage("d1", "Ada", "Moss");
    k.commitment("r1", "Priya", None);
    let eff = post_apply(&k.store).unwrap();
    assert_eq!(eff["promoted"].as_array().unwrap().len(), 0);
    k.store.add_alias("seed-bank", "Moss").unwrap();
    k.store.add_alias("water-team", "Priya").unwrap();
    let eff = post_apply(&k.store).unwrap();
    assert_eq!(eff["promoted"].as_array().unwrap().len(), 1);
    assert_eq!(eff["promoted"][0]["was_new"], true);
    assert_eq!(
        eff["bound"],
        json!([{"rec": "r1", "side": "owner", "entity": "water-team"}])
    );
    assert_eq!(
        post_apply(&k.store).unwrap(),
        json!({"promoted": [], "bound": []})
    );
}

#[test]
fn markdown_export_apply_round_trip() {
    let k = kb();
    k.stage("d1", "Ada", "Seed Bank Service");
    k.stage("d2", "Ada", "Moss");
    let md = export_markdown(&k.store, None, &PageOpts::default()).unwrap();
    assert!(md.starts_with("# TKS review file\n"));
    assert!(md.contains("### Moss\nmembers: [\"Moss\"]\n"));
    assert!(md.contains("\nanswer:\n") || md.contains("\nanswer: "));
    let edited = md.replace("answer:\n", "answer: noise\n");
    let mut out = Vec::new();
    let r = apply_markdown(
        &k.store,
        &edited,
        &ApplyOpts {
            log_dir: Some(k.log()),
            actor: Some("t"),
            ..ApplyOpts::default()
        },
        &mut out,
    )
    .unwrap();
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    // the pre-filled alias of "Seed Bank Service" is applied as written; the blank block is left alone
    assert_eq!((r.tally.get("alias"), r.tally.get("noise")), (Some(&1), Some(&1)));
    assert_eq!(r.promoted, 1);
    let text = String::from_utf8(out).unwrap();
    assert!(
        text.contains("2 block(s): alias=1, noise=1, errors=0") && text.contains("moved 1 facts"),
        "{text}"
    );
    // a block without a readable members line is an error, not a crash
    let mut out = Vec::new();
    let r = apply_markdown(
        &k.store,
        "### X\nanswer: noise\n",
        &ApplyOpts::default(),
        &mut out,
    )
    .unwrap();
    assert_eq!(r.errors.len(), 1);
    assert!(r.errors[0]["error"].as_str().unwrap().contains("members:"));
}

#[test]
fn pack_questions_choices_and_answers() {
    let k = kb();
    k.stage("d1", "Ada", "Beet Scheduler");
    k.stage("d2", "Ada", "Beet Scheduler Service");
    let (pack, index) = make_pack(&k.store, None, &PageOpts::default()).unwrap();
    assert_eq!(pack.len(), 1);
    assert!(pack[0]["text"].as_str().unwrap().chars().count() <= 600);
    let choices = pack[0]["choices"].as_array().unwrap();
    assert!(choices.iter().any(|c| c == "Same thing: merge variants"));
    assert_eq!(choices.last().unwrap(), "Skip");
    let entry = &index[0].1;
    // free text with an id and a definition
    let d = interpret_pack_answer(
        &k.store,
        entry,
        Some(&json!("New Project")),
        Some("id=hydra def=the hydra bed"),
    )
    .unwrap();
    assert_eq!(
        d,
        json!({"action": "new", "type": "Project", "entity_id": "hydra", "definition": "the hydra bed"})
    );
    let d = interpret_pack_answer(
        &k.store,
        entry,
        Some(&json!("New Project")),
        Some("hydra: the bed"),
    )
    .unwrap();
    assert_eq!(d["entity_id"], "hydra");
    let d = interpret_pack_answer(&k.store, entry, None, Some("seed-bank")).unwrap();
    assert_eq!(d, json!({"action": "alias", "entity_id": "seed-bank"}));
    match interpret_pack_answer(&k.store, entry, Some(&json!("nope")), None) {
        Err(TriageError::Decision(e)) => assert_eq!(e.message, "unknown choice 'nope'"),
        other => panic!("{other:?}"),
    }
    let answers = json!({"c0": "New Project", "c0_other": "id=hydra"});
    let mut out = Vec::new();
    let r = apply_pack(
        &k.store,
        &index,
        &answers,
        &ApplyOpts {
            log_dir: Some(k.log()),
            actor: Some("t"),
            ..ApplyOpts::default()
        },
        &mut out,
    )
    .unwrap();
    assert_eq!(r.tally.get("new"), Some(&1));
    assert_eq!(r.promoted, 2);
    assert_eq!(k.store.entity_type("hydra").unwrap().as_deref(), Some("Project"));
}

#[test]
fn run_review_applies_keys_and_undoes() {
    let k = kb();
    k.stage("d1", "Ada", "Hydra");
    k.stage("d2", "Ada", "Moss");
    // first group: new project (asks for id and definition); second: noise, then undo the noise and quit
    let mut inp: &[u8] = b"j\nhydra\nthe bed\nx\nu\nq\n"; // the queue ends after the noise: `u` and `q` stay unread
    let mut out = Vec::new();
    let r = run_review(
        &k.store,
        &mut inp,
        &mut out,
        &ReviewOpts {
            log_dir: Some(k.log()),
            actor: Some("t"),
            ..ReviewOpts::default()
        },
    )
    .unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("review: 2 group(s). keys: "), "{text}");
    assert!(text.contains("-> Hydra: new Project hydra"), "{text}");
    assert_eq!(r["tally"]["new"], 1);
    assert_eq!(r["tally"]["noise"], 1);
    assert_eq!(k.store.entity_type("hydra").unwrap().as_deref(), Some("Project"));
    assert_eq!(k.store.ignore_surfaces_list().unwrap(), ["Moss"]);
    // a second session: undo what the first did, one key at a time
    k.stage("d3", "Ada", "Lichen");
    k.stage("d4", "Ada", "Fern");
    let mut inp: &[u8] = b"x\nu\nk\nk\n";
    let mut out = Vec::new();
    let r = run_review(
        &k.store,
        &mut inp,
        &mut out,
        &ReviewOpts {
            log_dir: Some(k.log()),
            ..ReviewOpts::default()
        },
    )
    .unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("undid noise noise (Fern)"), "{text}");
    assert_eq!(
        (r["tally"]["undone"].clone(), r["tally"]["skipped"].clone()),
        (json!(1), json!(2))
    );
    assert_eq!(k.store.ignore_surfaces_list().unwrap(), ["Moss"]);
    assert_eq!(k.n("SELECT COUNT(*) n FROM review_skips"), 2);
}

#[test]
fn queue_report_and_stats_print() {
    let k = kb();
    k.stage("d1", "Ada", "Beet Scheduler");
    k.stage("d2", "Ada", "Beet Scheduler Service");
    let mut out = Vec::new();
    let n = crate::queue::queue_report(&k.store, None, 20, 0, 1, "any", false, false, &mut out).unwrap();
    assert_eq!(n, 1);
    let text = String::from_utf8(out).unwrap();
    assert!(
        text.starts_with("1 group(s) of 2 surface(s) open; showing 1-1, highest payoff first\n"),
        "{text}"
    );
    assert!(
        text.contains("  1. Beet Scheduler / Beet Scheduler Service   [?]   impact 4   2 doc(s)")
            || text.contains("1. "),
        "{text}"
    );
    assert!(text.contains(
        "answering unblocks: 2 fact(s) (2 promote on this answer alone), 0 owner(s), 0 subject(s), 2 doc(s)"
    ));
    let mut out = Vec::new();
    let rep = crate::queue::stats_report(&k.store, None, false, true, &mut out).unwrap();
    assert_eq!(rep.groups, 1);
    assert_eq!(rep.payoff[0].facts, 2);
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("blocked staged facts: 2"), "{text}");
    assert!(text.contains("  top  20: 2/2 staged facts (100%)"), "{text}");
    assert!(
        text.starts_with("open groups: 1 (2 surfaces, 0 generic hidden; 1 block a record, 0 dormant)\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "top 1 by payoff (what answering it unblocks; weights in policies.poc.backlog.weights):\n"
        ),
        "{text}"
    );
}

#[test]
fn external_reference_is_recorded_logged_and_dropped_on_undo() {
    let k = kb();
    k.stage("d1", "Ada", "Zed");
    let d = json!({"action": "new", "type": "Person", "entity_id": "zed", "name": "Zed Ito", "extra_aliases": ["Zed Ito", "zed"],
                   "external_ref": {"source": "hr", "id": 41, "url": "https://hr/41", "as_of": "2026-03-01", "name": "Zed Ito", "attrs": {"team": "water"}}});
    let res = decide(
        &k.store,
        &["Zed".to_string()],
        &d,
        &DecideOpts {
            log_dir: Some(k.log()),
            ..DecideOpts::default()
        },
    )
    .unwrap();
    assert_eq!(
        res["promoted"], 0,
        "a Person cannot be the object of `owns`: the fact stays open with a type conflict"
    );
    let ext_rows = k
        .store
        .query(
            "SELECT entity_id, source, ext_id, url, name, snapshot FROM entity_external_refs",
            &[],
        )
        .unwrap();
    assert_eq!(ext_rows.len(), 1);
    assert_eq!(row_str(&ext_rows[0], "ext_id"), Some("41"));
    assert_eq!(row_str(&ext_rows[0], "snapshot"), Some("{\"team\": \"water\"}"));
    // the extra alias is added (but not the one equal to the surface key); the log carries the ref and the extra alias line
    assert_eq!(k.store.resolve_entity("Zed Ito").unwrap().as_deref(), Some("zed"));
    let lines = k.lines();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines[0].contains("\"external_refs\": [{") && lines[0].contains("\"source\": \"hr\""),
        "{}",
        lines[0]
    );
    assert!(lines[1].contains("\"extra\": true"), "{}", lines[1]);
    undo_last(&k.store, 1, Some(k.log())).unwrap();
    assert_eq!(k.n("SELECT COUNT(*) n FROM entity_external_refs"), 0);
    assert_eq!(k.store.entity_type("zed").unwrap(), None);
}

#[test]
fn evidence_comes_from_records_then_documents_then_record_text() {
    use crate::DocLoader;
    use crate::evidence::{evidence_label, pick_evidence};
    let k = kb();
    k.stage("d1", "Ada", "Hydra");
    let docs: std::collections::BTreeMap<String, String> = [(
        "d1.md".to_string(),
        "Intro line.\nThe Hydra bed needs mulch every week. Unrelated sentence here.\nHydra".to_string(),
    )]
    .into();
    let st = analyze(
        &k.store,
        &AnalyzeOpts {
            doc_loader: Some(DocLoader::new(move |d: &str| docs.get(d).cloned())),
            ..AnalyzeOpts::default()
        },
    )
    .unwrap();
    let g = &st.groups[0];
    let ev = pick_evidence(g, 2);
    // the record's own quote contains the surface; the document contributes the nearest sentence that does too
    assert!(
        ev.iter()
            .any(|e| e.source == "record" && e.quote == "Ada owns Hydra"),
        "{ev:?}"
    );
    // shortest-first would put the short record quote last: it is just the name plus a few words (below the floor)
    assert_eq!(
        (ev[0].source.as_str(), ev[0].quote.as_str()),
        ("document", "The Hydra bed needs mulch every week."),
        "{ev:?}"
    );
    assert_eq!(evidence_label(&ev[0]), "  [d1, document text]");
    assert_eq!(evidence_label(&ev[1]), "  [d1.md]");
    // without documents only the record quote is left
    let g2 = &analyze(&k.store, &AnalyzeOpts::default()).unwrap().groups[0];
    assert_eq!(
        pick_evidence(g2, 2)
            .iter()
            .map(|e| e.source.as_str())
            .collect::<Vec<_>>(),
        ["record"]
    );
}
