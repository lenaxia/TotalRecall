//! Tests. The first two re-derive the generated table from the spec files and from the reference and fail on any drift.

use super::*;
use serde_json::Value;
use std::path::PathBuf;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn json(rel: &str) -> Value {
    let text = std::fs::read_to_string(repo().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

fn owned(xs: &[&str]) -> Vec<String> {
    xs.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn predicate_table_equals_the_spec() {
    let rule = json("spec/schemas/PredicateRule.json");
    let variants = rule["oneOf"].as_array().expect("oneOf");
    assert_eq!(variants.len(), PREDICATES.len());
    let common = json("spec/schemas/Common.json");
    assert_eq!(
        strings(&common["$defs"]["Predicate"]["enum"]),
        PREDICATES.iter().map(|p| p.id.to_string()).collect::<Vec<_>>()
    );
    for v in variants {
        let p = &v["properties"];
        let id = p["id"]["const"].as_str().expect("id");
        let ours = predicate(id).unwrap_or_else(|| panic!("predicate {id} missing"));
        assert_eq!(
            strings(&p["subject_types"]["items"]["enum"]),
            owned(ours.subject_types),
            "{id} subject types"
        );
        assert_eq!(
            strings(&p["object_types"]["items"]["enum"]),
            owned(ours.object_types),
            "{id} object types"
        );
        let kind = match p["object_kind"]["const"].as_str() {
            Some("entity") => ObjectKind::Entity,
            Some("value") => ObjectKind::Value,
            Some("date") => ObjectKind::Date,
            other => panic!("object kind {other:?}"),
        };
        assert_eq!(kind, ours.object_kind, "{id} object kind");
        let card = if p["cardinality"]["const"] == "multi" {
            Cardinality::Multi
        } else {
            Cardinality::Single
        };
        assert_eq!(card, ours.cardinality, "{id} cardinality");
        let quals = if p["qualifiers"]["maxItems"] == 0 {
            Vec::new()
        } else {
            strings(&p["qualifiers"]["items"]["enum"])
        };
        assert_eq!(quals, owned(ours.qualifiers), "{id} qualifiers");
    }
}

#[test]
fn enums_and_version_equal_the_spec() {
    let common = json("spec/schemas/Common.json");
    let defs = &common["$defs"];
    assert_eq!(strings(&defs["AssertionMode"]["enum"]), owned(ASSERTION_MODES));
    assert_eq!(strings(&defs["TimeResolution"]["enum"]), owned(TIME_RESOLUTIONS));
    assert_eq!(strings(&defs["EntityType"]["enum"]), owned(ENTITY_TYPES));
    let mut fidelities = strings(&defs["Fidelity"]["enum"]);
    let mut ours: Vec<String> = FIDELITY_RANK.iter().map(|(f, _)| (*f).to_string()).collect();
    fidelities.sort();
    ours.sort();
    assert_eq!(fidelities, ours);
    let cap = json("spec/examples/valid/Capabilities.json");
    assert_eq!(
        cap["ontology_version"].as_u64(),
        Some(u64::from(ONTOLOGY_VERSION))
    );
    // the example rules of Capabilities carry the same signatures
    for r in cap["predicates"].as_array().expect("predicates") {
        let ours = predicate(r["id"].as_str().expect("id")).expect("known predicate");
        assert_eq!(strings(&r["subject_types"]), owned(ours.subject_types));
        assert_eq!(strings(&r["object_types"]), owned(ours.object_types));
    }
}

#[test]
fn slot_keys_follow_the_reference() {
    assert_eq!(
        slot_key("alex", "owns", [("milestone", "ga"), ("region", "emea")]),
        "alex|owns|milestone=ga,region=emea"
    );
    assert_eq!(slot_key("a", "b", [("a", "2"), ("B", "1")]), "a|b|B=1,a=2");
    assert_eq!(slot_key("alex", "owns", []), "alex|owns|");
    assert_eq!(canonical_qualifiers([("a", "x=y")]), ["a=x=y"]);
    assert_eq!(
        slot_key("j\u{fc}rgen", "owns", [("region", "\u{fc}ber")]),
        "j\u{fc}rgen|owns|region=\u{fc}ber"
    );
}

#[test]
fn qualifier_rules() {
    assert!(validate_qualifiers("owns", ["region"]).is_ok());
    assert!(validate_qualifiers("target_date", ["milestone"]).is_ok());
    let e = validate_qualifiers("owns", ["zone", "area"]).unwrap_err();
    assert_eq!(
        e.message,
        "predicate owns does not allow qualifiers ['area', 'zone']"
    );
    assert!(validate_qualifiers("unknown_predicate", ["x"]).is_err());
    assert!(validate_qualifiers("member_of", Vec::<&str>::new()).is_ok());
}

#[test]
fn type_guesses_and_values() {
    assert_eq!(normalize_type_guess(" concept "), "Concept");
    assert_eq!(normalize_type_guess("Persons"), "unknown");
    assert_eq!(normalize_type_guess(""), "unknown");
    assert!(validate_value_object("status", "At Risk").is_ok());
    assert!(validate_value_object("status", "great").is_err());
    assert!(validate_value_object("target_date", "2026-13-45").is_err()); // a real calendar day (D37)
    assert!(validate_value_object("target_date", "2026-02-30").is_err());
    assert!(validate_value_object("target_date", "2024-02-29").is_ok());
    assert!(validate_value_object("target_date", "2026-3-1").is_err());
    assert!(validate_value_object("uses", "  ").is_err());
}

#[test]
fn type_conflicts_describe_themselves() {
    let owns = predicate("owns").expect("owns");
    let err = check_subject_type(owns, "hydra", Some("Project")).unwrap_err();
    assert_eq!(
        err.reason(),
        "subject is Project, owns expects Person, Team, Service"
    );
    assert_eq!(
        err.message(),
        "predicate owns requires subject type in ('Person', 'Team', 'Service'), got 'Project'"
    );
    assert!(check_object_type(owns, "x", Some("Service")).is_ok());
    assert!(check_object_type(owns, "x", None).is_err());
}

#[test]
fn eligibility_and_fidelity() {
    assert!(is_eligible_mode(OBSERVATION) && is_eligible_mode(RETRACTION) && !is_eligible_mode(HEDGED));
    assert_eq!(fidelity_rank(DESIGN_DOC), Some(4));
    assert_eq!(fidelity_rank(DERIVED), Some(1));
    assert_eq!(fidelity_rank("nope"), None);
}

// ---- registry and the resolve-callback validators (rustF) -------------------------------------------------------------------

fn mem() -> MemRegistry {
    let al = |xs: &[&str]| xs.iter().map(ToString::to_string).collect::<Vec<_>>();
    let mut r = MemRegistry::new();
    r.add_entity(
        "ada",
        "Person",
        "Ada Lindqvist",
        &al(&["Ada Lindqvist", "Ada", "\u{c4}da"]),
    );
    r.add_entity("hydra", "Project", "Hydra", &al(&["Hydra"]));
    r.add_entity(
        "ct",
        "Service",
        "Compost Tracker",
        &al(&["Compost Tracker", "CT"]),
    );
    r.add_ignore_surface("Noise");
    r
}

#[test]
fn registry_resolves_like_the_store() {
    let r = mem();
    assert_eq!(r.resolve_entity(" ada ").as_deref(), Some("ada")); // stripped, exact id
    assert_eq!(r.resolve_entity("ADA").as_deref(), Some("ada")); // ASCII case-insensitive alias
    assert_eq!(r.resolve_entity("ct").as_deref(), Some("ct"));
    assert_eq!(
        r.resolve_entity("Compost  Tracker"),
        None,
        "no whitespace folding"
    );
    // non-ASCII: SQLite lower() folds ASCII only, so the match_key fallback decides
    assert_eq!(r.resolve_entity("\u{e4}da").as_deref(), Some("ada"));
    assert_eq!(r.resolve_entity("HYDRA").as_deref(), Some("hydra"));
    assert_eq!(r.entity_type("hydra").as_deref(), Some("Project"));
    assert_eq!(r.entity_type("Hydra"), None, "the id is exact");
    assert_eq!(r.aliases_of("ct"), ["CT", "Compost Tracker"]);
    assert_eq!(r.ignore_surfaces_list(), ["Noise"]);
}

#[test]
fn add_entity_is_insert_or_ignore() {
    let mut r = mem();
    r.add_entity("ada", "Team", "Other", &["Ada Two".to_string()]);
    assert_eq!(
        r.entity("ada").map(|e| (e.type_id, e.name)),
        Some(("Person".into(), "Ada Lindqvist".into()))
    );
    assert_eq!(r.resolve_entity("ada two").as_deref(), Some("ada"));
}

#[test]
fn validate_subject_and_object_with_a_callback() {
    let r = mem();
    let cb = |s: &str, w: bool| r.resolve(s, w);
    assert_eq!(
        validate_subject("owns", "Ada", &cb, false),
        Ok(Some("ada".into()))
    );
    assert_eq!(validate_subject("owns", "Zed", &cb, true), Ok(None));
    assert!(matches!(
        validate_subject("owns", "Zed", &cb, false),
        Err(OntologyError::Validation(_))
    ));
    assert!(matches!(
        validate_subject("owns", "  ", &cb, true),
        Err(OntologyError::Validation(_))
    ));
    assert!(matches!(
        validate_subject("owns", "Hydra", &cb, false),
        Err(OntologyError::TypeConflict(_))
    ));
    assert!(matches!(
        validate_subject("nope", "Ada", &cb, false),
        Err(OntologyError::Validation(_))
    ));
    let obj = |v: Value| validate_object(&v, &cb, true);
    assert_eq!(
        obj(serde_json::json!({"predicate": "owns", "object": "Hydra"})),
        Ok(Some("hydra".into()))
    );
    assert_eq!(
        obj(serde_json::json!({"predicate": "owns", "object": "Brand New"})),
        Ok(None)
    );
    assert!(matches!(
        obj(serde_json::json!({"predicate": "owns", "object": "Ada"})),
        Err(OntologyError::TypeConflict(_))
    ));
    assert_eq!(
        obj(serde_json::json!({"predicate": "status", "object": " On Track "})),
        Ok(Some("On Track".into()))
    );
    assert!(matches!(
        obj(serde_json::json!({"predicate": "status", "object": "soonish"})),
        Err(OntologyError::Validation(_))
    ));
    assert_eq!(
        obj(serde_json::json!({"predicate": "target_date", "object": "2026-03-01"})),
        Ok(Some("2026-03-01".into()))
    );
    assert!(obj(serde_json::json!({"predicate": "target_date", "object": "2026-02-30"})).is_err());
    assert!(matches!(
        obj(serde_json::json!({"predicate": "status", "object": 5})),
        Err(OntologyError::BadType(_))
    ));
    assert!(matches!(
        obj(serde_json::json!({"predicate": "status"})),
        Err(OntologyError::Validation(_))
    ));
    assert!(matches!(
        obj(serde_json::json!({"predicate": "bogus", "object": "x"})),
        Err(OntologyError::Validation(_))
    ));
    assert!(matches!(
        obj(serde_json::json!({"predicate": ["x"], "object": "x"})),
        Err(OntologyError::Validation(_))
    ));
    assert!(matches!(
        obj(serde_json::json!({"predicate": "owns", "object": "x", "object_kind": 5})),
        Err(OntologyError::BadType(_))
    ));
    // an entity-kind object under a value predicate is resolved, and `status` allows no object type at all
    assert!(matches!(
        obj(serde_json::json!({"predicate": "status", "object_kind": "entity", "object": "Hydra"})),
        Err(OntologyError::TypeConflict(_))
    ));
}

#[test]
fn is_date_is_the_calendar_rule() {
    assert!(is_date("2024-02-29"));
    for bad in [
        "2026-13-45",
        "2026-02-30",
        "2025-02-29",
        "2026-3-1",
        "2026-03-01 ",
        "\u{968}\u{966}\u{968}\u{96c}-03-01",
        "0000-01-01",
    ] {
        assert!(!is_date(bad), "{bad}");
    }
}

#[test]
fn graph_predicates_are_sets_between_things() {
    for id in crate::GRAPH_PREDICATES {
        let p = crate::predicate(id).expect("graph predicate");
        assert_eq!(p.qualifiers.len(), 0);
        assert_eq!(p.cardinality, crate::Cardinality::Multi);
        let want = if *id == "related_to" {
            crate::ALL_TYPES
        } else {
            crate::THING_TYPES
        };
        assert_eq!(p.subject_types, want);
        assert_eq!(p.object_types, want);
    }
    assert_eq!(crate::predicate_qualifiers("owns"), Some(&["region"][..]));
    assert_eq!(
        crate::predicate_qualifiers("target_date"),
        Some(&["milestone"][..])
    );
}

#[test]
fn qualifier_rule_is_the_references() {
    assert_eq!(
        crate::qualifier_rule(false),
        "qualifiers: owns takes {\"region\": \"...\"} (optional); target_date takes {\"milestone\": \"...\"} (optional); every other predicate takes only {}. Any other qualifier key rejects the whole answer: put a date in object / valid_from, never in qualifiers. target_date \"milestone\": the sub-item, phase, workstream, scenario or region the date belongs to when the sentence names one that is not the subject's own completion / launch (\"migrate X endpoints to TLS by 12/04\" -> subject X, milestone \"endpoints TLS migration\"; \"begin X before 12/18\" -> milestone \"start\"; \"phase 2 of X in March\" -> \"phase 2\"; a row under a section or group row -> that label); leave {} for the subject's own target date. Two dates of two milestones are two facts with two milestones, never one change"
    );
    assert_eq!(
        crate::qualifier_rule(true),
        "qualifiers: owns {\"region\"}, target_date {\"milestone\"}; any other predicate {}. target_date milestone = the part / phase / start the date is of, when not the subject's own end date"
    );
}
