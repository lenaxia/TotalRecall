use crate::commitments::{valid_date, validate_entities, validate_record};
use crate::extract::{fact_key_ids, parse_response, surface_in_source, type_conflicts, validate_fact};
use serde_json::{Value, json};
use tks_ontology::MemRegistry;

fn registry() -> MemRegistry {
    let mut r = MemRegistry::new();
    let al = |xs: &[&str]| xs.iter().map(ToString::to_string).collect::<Vec<_>>();
    r.add_entity("ada", "Person", "Ada Lindqvist", &al(&["Ada Lindqvist", "Ada"]));
    r.add_entity(
        "compost-tracker",
        "Service",
        "Compost Tracker",
        &al(&["Compost Tracker", "CT"]),
    );
    r.add_entity("hydra", "Project", "Hydra", &al(&["Hydra"]));
    r.add_entity("arq", "Concept", "ARQ", &al(&["ARQ"]));
    r
}

const TEXT: &str = "Notes. Ada will own the Compost Tracker. Hydra ships Mar 3. We use ARQ work heavily.";

fn meta() -> Value {
    json!({"date": "2026-03-01", "type": "STT_SUMMARY", "file": "n.md"})
}

fn cand(subject: &str, predicate: &str, object: &str, quote: &str) -> Value {
    json!({"subject": subject, "predicate": predicate, "object": object, "object_kind": "entity", "qualifiers": {},
           "quote": quote, "assertion_mode": "OBSERVATION", "time_resolution": "DEFAULTED_TO_OBSERVED",
           "valid_from": "2026-03-01", "supersedes": null})
}

#[test]
fn resolved_fact_is_not_staged() {
    let f = validate_fact(
        &cand(
            "Ada",
            "owns",
            "Compost Tracker",
            "Ada will own the Compost Tracker",
        ),
        TEXT,
        &meta(),
        &registry(),
    )
    .expect("valid");
    assert!(!f.staged);
    assert_eq!(f.subject, "ada");
    assert_eq!(f.object, "compost-tracker");
    assert_eq!(f.object_entity_id.as_deref(), Some("compost-tracker"));
    assert_eq!(f.flags, None);
    assert_eq!(f.extractor_ver, "poc-2");
}

#[test]
fn unresolved_subject_is_staged_and_flagged_when_invented() {
    let f = validate_fact(
        &cand("Zed Zorg", "owns", "Hydra", "Ada will own the Compost Tracker"),
        TEXT,
        &meta(),
        &registry(),
    )
    .expect("valid");
    assert!(f.staged);
    assert_eq!(f.subject, "Zed Zorg");
    assert_eq!(f.flags.as_deref(), Some("surface_composed"));
}

#[test]
fn type_conflict_is_staged_with_reason() {
    // Person cannot be the object of `owns`
    let f = validate_fact(
        &cand("Ada", "owns", "Ada", "Ada will own the Compost Tracker"),
        TEXT,
        &meta(),
        &registry(),
    )
    .expect("valid");
    assert!(f.staged && f.type_conflict);
    assert!(
        f.reject_reason
            .as_deref()
            .is_some_and(|r| r.starts_with("type_conflict: object is Person"))
    );
}

#[test]
fn dodge_is_caught() {
    let f = validate_fact(
        &cand("Ada", "uses", "ARQ work", "We use ARQ work heavily"),
        TEXT,
        &meta(),
        &registry(),
    );
    // `uses` takes Service|Concept: ARQ is a Concept, so the base is type-valid and `ARQ work` is just unresolved
    let f = f.expect("valid");
    assert!(f.staged);
    assert_eq!(f.object_entity_id, None);
    let g = validate_fact(
        &cand("Hydra", "owns", "ARQ work", "We use ARQ work heavily"),
        TEXT,
        &meta(),
        &registry(),
    )
    .expect("valid");
    assert!(g.type_conflict);
    assert_eq!(g.flags.as_deref(), Some("rephrased_to_dodge_type"));
}

#[test]
fn rejections_carry_the_reference_messages() {
    let reg = registry();
    let mut c = cand("Ada", "owns", "Hydra", "not in the doc");
    let e = validate_fact(&c, TEXT, &meta(), &reg).expect_err("quote");
    assert_eq!(e.message(), "quote not found verbatim in doc: 'not in the doc'");
    c["quote"] = json!("Hydra ships Mar 3");
    c["predicate"] = json!("loves");
    assert_eq!(
        validate_fact(&c, TEXT, &meta(), &reg)
            .expect_err("pred")
            .message(),
        "unknown predicate 'loves'"
    );
    assert_eq!(
        validate_fact(&json!(null), TEXT, &meta(), &reg)
            .expect_err("obj")
            .message(),
        "fact is not an object"
    );
    let mut d = cand("Ada", "owns", "Hydra", "Hydra ships Mar 3");
    d["assertion_mode"] = json!("MAYBE");
    assert_eq!(
        validate_fact(&d, TEXT, &meta(), &reg)
            .expect_err("mode")
            .message(),
        "bad assertion_mode 'MAYBE'"
    );
    d["assertion_mode"] = json!(["x"]);
    assert_eq!(
        validate_fact(&d, TEXT, &meta(), &reg)
            .expect_err("type")
            .message(),
        "bad type: assertion_mode must be a string, got array"
    );
    assert!(matches!(
        validate_fact(&d, TEXT, &meta(), &reg),
        Err(crate::Rejection::BadType(_))
    ));
}

#[test]
fn qualifier_and_retract_rules() {
    let reg = registry();
    let mut c = cand("Ada", "uses", "Hydra", "Hydra ships Mar 3");
    c["qualifiers"] = json!({"region": "eu"});
    assert!(
        validate_fact(&c, TEXT, &meta(), &reg)
            .expect_err("q")
            .message()
            .contains("does not allow qualifiers ['region']")
    );
    // `owns` is a set predicate since ontology 3: retracts is fine there, also on a qualified slot; a single predicate refuses it
    let mut r = cand("Ada", "reports_to", "Hydra", "Hydra ships Mar 3");
    r["retracts"] = json!(true);
    assert!(
        validate_fact(&r, TEXT, &meta(), &reg)
            .expect_err("r")
            .message()
            .starts_with("retracts is only valid")
    );
}

#[test]
fn fact_ids_hash_staged_surfaces() {
    let (a, _) = fact_key_ids(&json!({"assertion_mode": "OBSERVATION", "object": "BRAND  new", "object_entity_id": null,
        "object_surface": "BRAND  new", "observed_at": "2026-03-01", "predicate": "owns", "qualifiers": {}, "source_doc": "n.md",
        "staged": true, "subject": "ada", "subject_entity_id": "ada", "valid_from": "2026-03-01"})).expect("ids");
    assert_eq!(a, "168dfbaccff2dd8e523f9c18");
}

#[test]
fn parse_response_recovers() {
    assert_eq!(
        parse_response("```\n{\"a\": 1}\n```").expect("ok"),
        json!({"a": 1})
    );
    assert!(parse_response("no json").is_err());
    assert!(parse_response("{\"a\": 1} {\"b\": 2}").is_err());
}

#[test]
fn surface_and_conflicts() {
    assert!(surface_in_source("compost  tracker!", TEXT));
    assert!(!surface_in_source("", TEXT));
    let c = type_conflicts("owns", Some("ada"), Some("ada"), &registry()).expect("ok");
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].endpoint, "object");
}

#[test]
fn record_and_entities() {
    let reg = registry();
    let rec = json!({"kind": "action", "text": "Ada owns the tracker", "owner": "Ada", "quote": "Ada will own the Compost Tracker", "due": "2026-03-05"});
    let r = validate_record(&rec, TEXT, &meta(), &reg, None, "").expect("valid");
    assert_eq!(r.owner_entity_id.as_deref(), Some("ada"));
    assert_eq!(r.due.as_deref(), Some("2026-03-05"));
    assert_eq!(r.rec_id.len(), 16);
    let bad = json!({"kind": "action", "text": "x", "quote": "Ada will own the Compost Tracker", "due": "2026-3-5"});
    assert_eq!(
        validate_record(&bad, TEXT, &meta(), &reg, None, "")
            .expect_err("due")
            .message(),
        "bad due date '2026-3-5'"
    );
    let scoped = validate_record(&rec, TEXT, &meta(), &reg, Some("Mina is here"), "").expect("valid");
    assert!(scoped.owner_unverified && scoped.owner_surface.is_none());
    assert_eq!(scoped.owner_dropped, json!("Ada"));
    assert!(valid_date(&json!("2024-02-29")) && !valid_date(&json!("2026-02-30")));
    let (kept, dropped) = validate_entities(Some(&json!([{"surface": "Hydra", "quote": "Hydra ships Mar 3"}, {"surface": "X", "quote": "nope"}, 5])), TEXT).expect("ok");
    assert_eq!((kept.len(), dropped), (1, 2));
}

const TICKET: &str =
    "Source: ticket\nId: 7\n\n--- ravi @ 2026-04-10T09:00:00Z (reply)\nI'll order a gauge today.\n";

fn ticket_registry() -> MemRegistry {
    let mut r = MemRegistry::new();
    r.add_entity("ravi", "Person", "Ravi Shah", &["ravi".to_string()]);
    r
}

#[test]
fn placeholder_owners_become_owner_tbd_and_are_never_bound() {
    let reg = ticket_registry();
    let rec = json!({"kind": "action", "text": "order gauge", "owner": "TBD", "quote": "I'll order a gauge today."});
    let r = validate_record(
        &rec,
        TICKET,
        &json!({"date": "2026-04-10", "file": "t.md"}),
        &reg,
        None,
        "",
    )
    .expect("valid");
    assert!(r.owner_tbd && r.owner_surface.is_none() && r.owner_entity_id.is_none());
    let v = r.to_value();
    assert_eq!(v["owner_tbd"], true);
    assert!(
        v.get("owner_inferred_author").is_none(),
        "the flag keys are present only when true"
    );
    // a stored `owner_tbd` flag survives without an owner text
    let rec = json!({"kind": "action", "text": "order gauge", "owner_tbd": true, "quote": "I'll order a gauge today."});
    assert!(
        validate_record(
            &rec,
            TICKET,
            &json!({"date": "2026-04-10", "file": "t.md"}),
            &reg,
            None,
            ""
        )
        .expect("valid")
        .owner_tbd
    );
}

#[test]
fn an_inferred_owner_is_supported_by_its_header_in_the_document() {
    let reg = ticket_registry();
    let meta = json!({"date": "2026-04-10", "file": "t.md"});
    let header = "--- ravi @ 2026-04-10T09:00:00Z (reply)";
    let rec = json!({"kind": "action", "text": "order gauge", "owner": "ravi", "owner_inferred_author": true,
                     "provenance": {"owner_header": header}, "quote": "I'll order a gauge today."});
    // the chunk the record came from does not hold the header: the basis does
    let ok = validate_record(&rec, TICKET, &meta, &reg, Some("a later chunk"), "").expect("valid");
    assert!(ok.owner_inferred_author && !ok.owner_unverified);
    assert_eq!(ok.owner_entity_id.as_deref(), Some("ravi"));
    // the same owner without the flag is dropped, and so is an inferred one whose header is not in the document
    let mut plain = rec.clone();
    plain["owner_inferred_author"] = json!(false);
    let dropped = validate_record(&plain, TICKET, &meta, &reg, Some("a later chunk"), "").expect("valid");
    assert!(dropped.owner_unverified && dropped.owner_surface.is_none());
    let mut lying = rec.clone();
    lying["provenance"] = json!({"owner_header": "--- nobody @ 2026-04-10T09:00:00Z (reply)"});
    let lost = validate_record(&lying, TICKET, &meta, &reg, Some("a later chunk"), "").expect("valid");
    assert!(lost.owner_unverified && !lost.owner_inferred_author);
}

#[test]
fn a_due_anchor_resolves_a_relative_phrase_against_the_block_date() {
    let reg = ticket_registry();
    let meta = json!({"date": "2026-04-10", "file": "t.md"});
    let rec = json!({"kind": "action", "text": "order gauge", "due": "2026-04-11", "due_raw": "tomorrow", "due_anchor": "2026-04-13",
                     "quote": "I'll order a gauge today."});
    let r = validate_record(&rec, TICKET, &meta, &reg, None, "").expect("valid");
    assert_eq!(r.due.as_deref(), Some("2026-04-14"));
    let basis = r.due_basis.expect("basis");
    assert_eq!(
        (basis["basis"].as_str(), basis["llm_iso"].as_str()),
        (Some("relative_to_block"), Some("2026-04-11"))
    );
    // without the anchor the extractor's day is kept
    let mut plain = rec.clone();
    plain.as_object_mut().expect("object").remove("due_anchor");
    assert_eq!(
        validate_record(&plain, TICKET, &meta, &reg, None, "")
            .expect("valid")
            .due
            .as_deref(),
        Some("2026-04-11")
    );
}

#[test]
fn stated_by_and_stated_at_pass_through_and_a_bad_date_is_rejected() {
    let reg = ticket_registry();
    let meta = json!({"date": "2026-04-10", "file": "t.md"});
    let rec = json!({"kind": "action", "text": "order gauge", "stated_by": "  ravi ", "stated_at": "2026-04-10", "quote": "I'll order a gauge today."});
    let r = validate_record(&rec, TICKET, &meta, &reg, None, "").expect("valid");
    assert_eq!(
        (r.stated_by.as_deref(), r.stated_at.as_deref()),
        (Some("ravi"), Some("2026-04-10"))
    );
    let v = r.to_value();
    assert_eq!(
        (v["stated_by"].as_str(), v["stated_at"].as_str()),
        (Some("ravi"), Some("2026-04-10"))
    );
    // `stated_at` is kept only next to a writer; absent fields leave the old shape
    let mut only_date = rec.clone();
    only_date.as_object_mut().expect("object").remove("stated_by");
    let v = validate_record(&only_date, TICKET, &meta, &reg, None, "")
        .expect("valid")
        .to_value();
    assert!(v.get("stated_by").is_none() && v.get("stated_at").is_none());
    // a wrong type is BAD_TYPE, a date that is not a real ISO day a plain rejection
    let mut bad = rec.clone();
    bad["stated_by"] = json!(5);
    assert!(matches!(
        validate_record(&bad, TICKET, &meta, &reg, None, ""),
        Err(crate::Rejection::BadType(_))
    ));
    let mut bad = rec.clone();
    bad["stated_at"] = json!("2026-02-30");
    assert!(matches!(
        validate_record(&bad, TICKET, &meta, &reg, None, ""),
        Err(crate::Rejection::Rejected(m)) if m.starts_with("bad stated_at date")
    ));
}

#[test]
fn a_composite_owner_is_flagged_and_listed_but_a_registered_form_is_not() {
    let mut reg = ticket_registry();
    reg.add_entity("duo", "Team", "Ravi and Ines", &["Ravi and Ines".to_string()]);
    let meta = json!({"date": "2026-04-10", "file": "t.md"});
    let mut rec = json!({"kind": "action", "text": "order gauge", "owner": "Ravi / Ines", "quote": "I'll order a gauge today."});
    let r = validate_record(&rec, TICKET, &meta, &reg, None, "").expect("valid");
    assert!(r.owner_composite && r.owner_entity_id.is_none());
    assert_eq!(r.owner_components, vec!["Ravi".to_string(), "Ines".to_string()]);
    let v = r.to_value();
    assert_eq!(v["owner_composite"], true);
    assert_eq!(
        v["owner_provenance"],
        json!({"owner_components": ["Ravi", "Ines"]})
    );
    rec["owner"] = json!("Ravi and Ines");
    let r = validate_record(&rec, TICKET, &meta, &reg, None, "").expect("valid");
    assert!(!r.owner_composite && r.owner_entity_id.as_deref() == Some("duo"));
    assert!(r.to_value().get("owner_provenance").is_none());
}

#[test]
fn a_post_pass_due_resolve_replaces_the_basis_only_when_the_record_agrees() {
    let reg = ticket_registry();
    let meta = json!({"date": "2026-04-10", "file": "t.md"});
    let day = json!({"anchor": "2026-04-09", "basis": "relative_to_block", "rule": "tomorrow", "iso": "2026-04-10", "confidence": "high", "phrase": "tomorrow"});
    let mut rec = json!({"kind": "action", "text": "order gauge", "due": "2026-04-10", "due_resolve": day, "quote": "I'll order a gauge today."});
    let r = validate_record(&rec, TICKET, &meta, &reg, None, "").expect("valid");
    assert!(r.due_resolved_postpass && !r.due_period);
    assert_eq!(r.due.as_deref(), Some("2026-04-10"));
    let basis = r.due_basis.clone().expect("basis");
    assert_eq!(
        (
            basis["basis"].as_str(),
            basis["precision"].as_str(),
            basis["raw"].as_str(),
            basis["relative_rule"].as_str()
        ),
        (
            Some("relative_to_block"),
            Some("day"),
            Some("tomorrow"),
            Some("tomorrow")
        )
    );
    assert_eq!(r.due_confidence.as_deref(), Some("high"));
    assert_eq!(r.to_value()["due_resolved_postpass"], true);
    // the record's own due disagrees: the post-pass answer does not apply
    rec["due"] = json!("2026-04-12");
    let r = validate_record(&rec, TICKET, &meta, &reg, None, "").expect("valid");
    assert!(!r.due_resolved_postpass);
    assert_eq!(r.due.as_deref(), Some("2026-04-12"));
    // a period: `due` stays null, the period text is in the basis
    let period = json!({"anchor": "2026-04-09", "basis": "relative_to_meeting", "rule": "period_week_month", "period": true, "period_label": "next-week", "phrase": "next week"});
    let rec = json!({"kind": "action", "text": "order gauge", "due_resolve": period, "quote": "I'll order a gauge today."});
    let r = validate_record(&rec, TICKET, &meta, &reg, None, "").expect("valid");
    assert!(r.due_period && r.due.is_none());
    let basis = r.due_basis.expect("basis");
    assert_eq!(
        (basis["period"].as_str(), basis["precision"].as_str()),
        (Some("next-week"), Some("period"))
    );
}

#[test]
fn a_relations_fact_carries_the_pass_flag_on_its_staged_row() {
    let mut c = cand("Zed Zorg", "owns", "Hydra", "Ada will own the Compost Tracker");
    c["pass"] = json!("relations");
    let f = validate_fact(&c, TEXT, &meta(), &registry()).expect("valid");
    assert!(f.staged);
    assert!(
        f.flags
            .as_deref()
            .is_some_and(|s| s.split(',').any(|x| x == "pass:relations"))
    );
}

#[test]
fn a_derived_candidate_names_the_extractor_and_rule_version_it_was_written_under() {
    let derived = |version: Option<i64>| {
        let mut c = cand(
            "Ada",
            "owns",
            "Compost Tracker",
            "Ada will own the Compost Tracker",
        );
        c["derived"] = json!(true);
        c["derive_rule"] = json!("owns:marker");
        if let Some(v) = version {
            c["derive_rule_version"] = json!(v);
        }
        validate_fact(&c, TEXT, &meta(), &registry()).expect("valid")
    };
    let version_of = |f: &crate::extract::Fact| f.date_basis.as_ref().map(|d| d["derive"]["version"].clone());
    let v3 = derived(Some(3));
    assert_eq!(v3.extractor_ver, "derive-3");
    assert_eq!(version_of(&v3), Some(json!(3)));
    let v2 = derived(Some(2));
    assert_eq!(v2.extractor_ver, "derive-2");
    assert_eq!(version_of(&v2), Some(json!(2)));
    let none = derived(None); // a candidate without a version was written under rule version 2
    assert_eq!(none.extractor_ver, "derive-2");
    assert_eq!(version_of(&none), Some(json!(2)));
}

#[test]
fn a_partial_date_object_reads_as_the_flat_fields() {
    // QF-9: the spec's PartialDate `{iso, raw, direction}` equals `due` + `due_raw` + `date_direction`
    let reg = ticket_registry();
    let meta = json!({"date": "2026-04-10", "file": "t.md"});
    let flat = json!({"kind": "action", "text": "order gauge", "due": null, "due_raw": "May 3", "date_direction": "future",
                      "quote": "I'll order a gauge today."});
    let mut obj = flat.clone();
    obj["due"] = json!({"iso": null, "raw": "May 3", "direction": "future"});
    obj.as_object_mut().expect("object").remove("due_raw");
    obj.as_object_mut().expect("object").remove("date_direction");
    let a = validate_record(&flat, TICKET, &meta, &reg, None, "").expect("valid");
    let b = validate_record(&obj, TICKET, &meta, &reg, None, "").expect("valid");
    assert_eq!(a.due.as_deref(), Some("2026-05-03"));
    assert_eq!((a.due, a.due_raw), (b.due, b.due_raw));
    let mut iso = obj.clone();
    iso["due"] = json!({"iso": "2026-04-20", "raw": null, "direction": null});
    assert_eq!(
        validate_record(&iso, TICKET, &meta, &reg, None, "")
            .expect("valid")
            .due
            .as_deref(),
        Some("2026-04-20")
    );
    // not a PartialDate: still refused as before
    for bad in [
        json!({}),
        json!({"iso": null, "raw": "May 3"}),
        json!({"iso": 3, "raw": null, "direction": null}),
        json!({"iso": null, "raw": "May 3", "direction": "sideways"}),
    ] {
        let mut r = obj.clone();
        r["due"] = bad;
        assert!(validate_record(&r, TICKET, &meta, &reg, None, "").is_err());
    }
}

#[test]
fn a_value_of_a_dated_history_row_is_stated_on_its_row_date_and_keeps_its_id() {
    // RX-10: synthetic history table; the document is dated after every row
    let text = "Retro of Hydra.\n\n| When set | Target | Source |\n| --- | --- | --- |\n| 1/10/2025 | Hydra ships 6/1/2025 | plan |\n\
| ~3/2025 | Hydra ships 8/15/2025 | update |\n\n- **Planned:** Hydra ships **6/1/2025**.\n";
    let meta = json!({"date": "2026-03-01", "type": "DESIGN_DOC", "file": "r.md"});
    let mk = |obj: &str, quote: &str| {
        json!({"subject": "Hydra", "predicate": "target_date", "object": obj, "qualifiers": {}, "quote": quote,
               "assertion_mode": "OBSERVATION", "time_resolution": "DEFAULTED_TO_OBSERVED", "valid_from": "2026-03-01",
               "supersedes": null})
    };
    let row = validate_fact(
        &mk("2025-06-01", "| 1/10/2025 | Hydra ships 6/1/2025 | plan |"),
        text,
        &meta,
        &registry(),
    )
    .expect("valid");
    assert_eq!(row.valid_from.as_deref(), Some("2025-01-10"));
    assert_eq!(row.time_resolution, "EXPLICIT_DATE");
    let so = &row.date_basis.as_ref().expect("basis")["stated_on"];
    assert_eq!(so["basis"], "when_column");
    assert_eq!(so["reported_on"], "2026-03-01");
    assert_eq!(so["extracted_valid_from"], "2026-03-01");
    // the restatement in the summary takes the date its value was set, so the later row stays the newest
    let restated = validate_fact(
        &mk("2025-06-01", "- **Planned:** Hydra ships **6/1/2025**."),
        text,
        &meta,
        &registry(),
    )
    .expect("valid");
    let later = validate_fact(
        &mk("2025-08-15", "| ~3/2025 | Hydra ships 8/15/2025 | update |"),
        text,
        &meta,
        &registry(),
    )
    .expect("valid");
    assert!(restated.valid_from < later.valid_from);
    assert_eq!(restated.date_confidence.as_deref(), Some("medium"));
    // the fact id hashes the extraction's valid_from: the same answer stored before RX-10 has the same id
    let v = row.to_value();
    let mut before = v.clone();
    before["valid_from"] = json!("2026-03-01");
    before.as_object_mut().unwrap().remove("date_basis");
    assert_eq!(fact_key_ids(&v).unwrap(), fact_key_ids(&before).unwrap());
    // a fact the extraction dated itself is left alone
    let mut own = mk("2025-06-01", "| 1/10/2025 | Hydra ships 6/1/2025 | plan |");
    own["valid_from"] = json!("2025-01-01");
    own["time_resolution"] = json!("EXPLICIT_DATE");
    assert_eq!(
        validate_fact(&own, text, &meta, &registry())
            .expect("valid")
            .valid_from
            .as_deref(),
        Some("2025-01-01")
    );
}

#[test]
fn a_calendar_day_written_in_the_iso_field_is_read_as_its_raw_date() {
    // C-02 (synthetic): the reference refused these; Rust resolves them like any year-less date, at most `medium`
    let text = "Source: ticket\nDate: 2026-12-11\n\nThe Hydra change is out for approval. ECD 12/14\n\nNew year push: Hydra ships Jan 5.\n";
    let meta = json!({"date": "2026-12-11", "type": "TICKET", "file": "t.md"});
    let fact = |obj: &str, quote: &str| {
        json!({"subject": "Hydra", "predicate": "target_date", "object": obj, "qualifiers": {}, "quote": quote,
               "assertion_mode": "OBSERVATION", "time_resolution": "DEFAULTED_TO_OBSERVED", "valid_from": "2026-12-11", "supersedes": null})
    };
    for (obj, quote, want) in [
        (
            "12/14",
            "The Hydra change is out for approval. ECD 12/14",
            "2026-12-14",
        ),
        ("Jan 5", "New year push: Hydra ships Jan 5.", "2027-01-05"),
    ] {
        let f = validate_fact(&fact(obj, quote), text, &meta, &registry()).expect("valid");
        assert_eq!(f.object, want, "{obj}");
        let info = &f.date_basis.as_ref().expect("basis")["object"];
        assert_eq!(info["raw"], obj);
        assert!(
            info["basis"].as_str().unwrap().ends_with(";iso-field-text"),
            "{info}"
        );
        assert!(
            matches!(info["confidence"].as_str(), Some("medium" | "low")),
            "{info}"
        );
    }
    // text that is no date is still refused
    assert!(
        validate_fact(
            &fact("soon", "The Hydra change is out for approval. ECD 12/14"),
            text,
            &meta,
            &registry()
        )
        .is_err()
    );
    let reg = registry();
    let rec = |due: &str| {
        json!({"kind": "milestone", "text": "change approved", "due": due, "status": "planned",
               "quote": "The Hydra change is out for approval. ECD 12/14"})
    };
    let r = validate_record(&rec("12/14"), text, &meta, &reg, None, "").expect("valid");
    assert_eq!(
        (r.due.as_deref(), r.due_raw.as_deref()),
        (Some("2026-12-14"), Some("12/14"))
    );
    let v = r.to_value();
    let basis = v["due_basis"]
        .as_str()
        .map_or_else(|| v["due_basis"].to_string(), str::to_string);
    assert!(
        basis.contains("iso-field-text") && !basis.contains("\"confidence\": \"high\""),
        "{basis}"
    );
    assert!(validate_record(&rec("whenever"), text, &meta, &reg, None, "").is_err());
}

/// QF-9 (class): a record's `due` written as the spec's `PartialDate` `{iso, raw, direction}` validates exactly as the same date in
/// the flat fields (`due`, `due_raw`, `date_direction`), for every raw form, direction and iso / no iso; an object that is not a
/// `PartialDate` (missing, extra or mistyped keys, an unknown direction) is still refused.
#[test]
fn class_a_partial_date_object_equals_its_flat_fields() {
    let reg = ticket_registry();
    let meta = json!({"date": "2030-04-10", "file": "t.md"});
    let base = json!({"kind": "action", "text": "order gauge", "quote": "I'll order a gauge today."});
    let mut n = 0;
    for raw in [
        Some("May 3"),
        Some("5/3"),
        Some("next Friday"),
        Some("end of month"),
        Some("Q3"),
        None,
    ] {
        for dir in [Some("future"), Some("past"), Some("unknown"), None] {
            for iso in [None, Some("2030-04-20")] {
                if raw.is_none() && iso.is_none() {
                    continue;
                }
                let mut flat = base.clone();
                flat["due"] = json!(iso);
                flat["due_raw"] = json!(raw);
                flat["date_direction"] = json!(dir);
                let mut obj = base.clone();
                obj["due"] = json!({"iso": iso, "raw": raw, "direction": dir});
                let a = validate_record(&flat, TICKET, &meta, &reg, None, "");
                let b = validate_record(&obj, TICKET, &meta, &reg, None, "");
                match (a, b) {
                    (Ok(a), Ok(b)) => {
                        assert_eq!((a.due, a.due_raw), (b.due, b.due_raw), "{raw:?} {dir:?} {iso:?}");
                    }
                    (Err(_), Err(_)) => {}
                    (a, b) => panic!(
                        "{raw:?} {dir:?} {iso:?}: flat {} vs object {}",
                        a.is_ok(),
                        b.is_ok()
                    ),
                }
                n += 1;
            }
        }
    }
    assert!(n >= 40);
    for bad in [
        json!({}),
        json!({"iso": null, "raw": "May 3"}),
        json!({"iso": 3, "raw": null, "direction": null}),
        json!({"iso": null, "raw": "May 3", "direction": "sideways"}),
        json!({"iso": null, "raw": "May 3", "direction": null, "extra": 1}),
        json!({"iso": null, "raw": ["May 3"], "direction": null}),
    ] {
        let mut r = base.clone();
        r["due"] = bad.clone();
        assert!(
            validate_record(&r, TICKET, &meta, &reg, None, "").is_err(),
            "{bad}"
        );
    }
}
