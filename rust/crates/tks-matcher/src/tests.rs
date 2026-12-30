//! Unit tests; expected values were produced by the reference (`tks/candidates.py`, `tks/retrieve.py`, `tks/scope_match.py`).

use super::*;
use std::collections::BTreeMap;

fn registry() -> Registry {
    let mut r = Registry::new();
    r.add_entity("sync-engine", "Service", "Sync Engine", &["SE".to_string()]);
    r.add_entity("priya", "Person", "Priya Natarajan", &[]);
    r.add_entity("priyanka", "Person", "Priyanka Rao", &[]);
    r
}

#[test]
fn propose_ranks_by_score_then_entity_id() {
    let got = propose("Sink Enjin", &registry(), None, 3);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].entity_id, "sync-engine");
    assert!((got[0].score - 0.9).abs() < 1e-12);
    assert_eq!(got[0].band, "likely_variant");
    assert_eq!(
        got[0].reasons,
        vec!["sounds alike (phonetic key 'snkenjn') [Sync Engine]"]
    );

    let got = propose("Priya", &registry(), Some("Person"), 3);
    let ids: Vec<&str> = got.iter().map(|p| p.entity_id.as_str()).collect();
    assert_eq!(ids, ["priya", "priyanka"]);
    assert_eq!(
        got[1].reasons,
        vec!["prefix of the other form [priyanka]", "type matches (Person)"]
    );
    assert!((got[1].score - 0.738).abs() < 1e-12);
}

#[test]
fn a_repeated_entity_id_keeps_its_first_name_and_merges_aliases() {
    let mut r = Registry::new();
    r.add_entity("a", "Service", "Alpha", &["A1".to_string()]);
    r.add_entity("a", "Person", "Other", &["A1".to_string(), "A2".to_string()]);
    assert_eq!(r.entities.len(), 1);
    assert_eq!(r.entities[0].name, "Alpha");
    assert_eq!(r.entities[0].type_id, "Service");
    assert_eq!(r.entities[0].aliases, ["A1", "A2"]);
}

#[test]
fn surface_vs_entity_kinds() {
    let rt = Retriever::new(&registry());
    let m = rt
        .surface_vs_entity("SE", "sync-engine", None, false)
        .unwrap()
        .unwrap();
    assert_eq!((m.kind, m.score), ("alias", 1.0));
    let m = rt
        .surface_vs_entity("Sync Engin", "sync-engine", None, true)
        .unwrap()
        .unwrap();
    assert_eq!(m.kind, "likely_variant");
    assert!((m.score - 0.94).abs() < 1e-12);
    assert!(
        rt.surface_vs_entity("Priya", "priyanka", None, false)
            .unwrap()
            .is_none()
    );
    let m = rt
        .surface_vs_entity("Priya", "priyanka", Some("Person"), true)
        .unwrap()
        .unwrap();
    assert_eq!(m.kind, "possible_variant");
    let err = rt.surface_vs_entity("x", "missing", None, false).unwrap_err();
    assert_eq!(err.kind, tks_core::FaultKind::MissingKey);
}

#[test]
fn person_shapes() {
    for (s, want) in [
        ("Dana", Some("first_name")),
        ("J. Smith", Some("initials")),
        ("Smith J", Some("initials")),
        ("@dana", Some("handle")),
        ("dana.k", Some("handle")),
        ("Data Plex", Some("full_name")),
        ("Mary-Ann Lee", None),
        ("Q3 team", None),
        ("deployment", None),
    ] {
        assert_eq!(person_shape(s), want, "{s}");
    }
}

#[test]
fn person_like_follows_the_type_guess() {
    assert!(is_person_like("Dana", None));
    assert!(is_person_like("anything goes here", Some("person")));
    assert!(!is_person_like("Dana", Some("Service")));
    assert!(!is_person_like("the team", Some("Person")));
}

#[test]
fn trust_caps() {
    assert!((trust_cap(None, false, false, None) - 0.85).abs() < 1e-12);
    assert!((trust_cap(Some("advisory"), true, false, None) - 0.92).abs() < 1e-12);
    assert!((trust_cap(Some("weak"), false, false, Some(false)) - 0.5).abs() < 1e-12);
    assert!((trust_cap(Some("authoritative"), false, true, None) - 0.5).abs() < 1e-12);
    assert!((trust_cap(Some("bogus"), true, false, None) - 0.85).abs() < 1e-12);
}

#[test]
fn clusters_join_variants_and_sort_by_documents() {
    let mut items = BTreeMap::new();
    let set = |xs: &[&str]| Docs::Set(xs.iter().map(|x| (*x).to_string()).collect());
    items.insert(
        "Trels".to_string(),
        Item {
            docs: set(&["a", "b"]),
            type_guess: None,
        },
    );
    items.insert(
        "Trel".to_string(),
        Item {
            docs: set(&["b"]),
            type_guess: None,
        },
    );
    items.insert(
        "Nova".to_string(),
        Item {
            docs: Docs::Count(3),
            type_guess: None,
        },
    );
    let got = cluster_surfaces(&items, None, tks_candidates::LIKELY);
    assert_eq!(got.len(), 2);
    assert_eq!(
        (got[0].head.as_str(), got[0].doc_count, got[0].docs.len()),
        ("Nova", 3, 0)
    );
    assert_eq!(got[1].head, "Trels");
    assert_eq!(got[1].members.len(), 2);
    assert_eq!(got[1].docs, ["a", "b"]);
    assert_eq!(got[1].type_guess, "unknown");
}
