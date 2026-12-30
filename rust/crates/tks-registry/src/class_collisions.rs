//! E-1 class test (debt-pass4, DECISIONS AG-4): `a folded name on two entities is reported`. A form of one entity whose folded
//! form (case, spaces, hyphens, stems) is a form of another entity is listed by [`crate::collisions::all_collisions`] (the
//! `collisions` section of `tks alias_guard check`), by [`crate::collisions::folded_collisions`], and in the `collisions` key of a
//! merge dry run for the forms the target would take; nothing is refused and nothing is written.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::collisions::{all_collisions, folded_collisions};
use crate::merge::{self, MergeRequest};
use serde_json::json;
use tks_store::statedump::dump_text;
use tks_store::{OpenMode, SqliteStore, Store};

const NOW: &str = "2030-06-01T00:00:00Z";

fn mem() -> SqliteStore {
    SqliteStore::open(":memory:", OpenMode::ReadWrite, NOW).expect("open")
}

fn entity(s: &dyn Store, id: &str, ty: &str, name: &str, aliases: &[&str]) {
    let mut al: Vec<String> = aliases.iter().map(|a| (*a).to_string()).collect();
    al.push(id.to_string());
    al.push(name.to_string());
    s.add_entity(id, ty, name, &al).unwrap();
}

/// Unrelated entities (corpus growth): none of their forms folds onto another's.
fn growth(s: &dyn Store, n: usize) {
    for i in 0..n {
        entity(
            s,
            &format!("grow-{i}"),
            "service",
            &format!("Marrowfen Unit {i}"),
            &[&format!("MFU{i}")],
        );
    }
}

/// (variant, entity a: id, name, aliases; entity b: id, name, aliases; collides?)
type Case = (
    &'static str,
    (&'static str, &'static str, &'static [&'static str]),
    (&'static str, &'static str, &'static [&'static str]),
    bool,
);

const CASES: [Case; 11] = [
    (
        "case",
        ("quillon-gw", "Quillon Gateway", &[]),
        ("qgw-team", "QGW team", &["quillon gateway"]),
        true,
    ),
    (
        "spaces",
        ("brindle-vault", "Brindle Vault", &[]),
        ("bv-svc", "BV service", &["BrindleVault"]),
        true,
    ),
    (
        "hyphen",
        ("tidecall", "Tidecall", &[]),
        ("tc-offsite", "TC offsite", &["Tide-call"]),
        true,
    ),
    (
        "spelled-out acronym (ED-3)",
        (
            "saltreed-as",
            "Saltreed Advisor Service (SAS)",
            &["Saltreed Advisor service"],
        ),
        ("saltreedadvisorservice", "SaltreedAdvisorService", &[]),
        true,
    ),
    (
        "an id is a form",
        ("pennant-hub", "Pennant", &[]),
        ("ph-desk", "PH desk", &["Pennant Hub"]),
        true,
    ),
    (
        "punctuation",
        ("wrenfield-faq", "Wrenfield FAQ", &[]),
        ("wf-docs", "WF docs", &["wrenfield, faq"]),
        true,
    ),
    // near-misses
    (
        "a longer name",
        ("quillon-gate", "Quillon Gate", &[]),
        ("quillon-gateway", "Quillon Gateway", &[]),
        false,
    ),
    (
        "reordered words",
        ("ys-portal", "Ysolde Portal", &[]),
        ("portal-ys", "Portal Ysolde", &[]),
        false,
    ),
    (
        "a shared word",
        ("brannoc", "Brannoc", &[]),
        ("brannoc-tull", "Brannoc Tull", &["Tull"]),
        false,
    ),
    (
        "two forms of one entity",
        ("oriel-vance", "Oriel Vance", &["oriel-vance", "OrielVance"]),
        ("halden", "Halden Ledger", &[]),
        false,
    ),
    (
        "digits differ",
        ("velmora-2030", "Velmora 2030 plan", &[]),
        ("velmora-2031", "Velmora 2031 plan", &[]),
        false,
    ),
];

#[test]
fn class_a_folded_name_on_two_entities_is_reported() {
    for (name, a, b, collides) in CASES {
        for grow in [0usize, 30] {
            let s = mem();
            growth(&s, grow);
            entity(&s, a.0, "service", a.1, a.2);
            entity(&s, b.0, "service", b.1, b.2);
            let before = dump_text(&s).unwrap();
            let all = all_collisions(&s).unwrap();
            let pairs: Vec<(String, String)> = all
                .iter()
                .map(|(x, c)| (x.clone(), c.entity_id.clone()))
                .collect();
            let want: Vec<(String, String)> = if collides {
                let (x, y) = if a.0 < b.0 { (a.0, b.0) } else { (b.0, a.0) };
                vec![(x.to_string(), y.to_string())]
            } else {
                Vec::new()
            };
            assert_eq!(pairs, want, "{name} (+{grow}): {all:?}");
            // the forms of `a` against everyone but `a`: the same answer, from the other reader
            let forms: Vec<String> = s.aliases_of(a.0).unwrap();
            let hits = folded_collisions(&s, &forms, &[a.0]).unwrap();
            assert_eq!(!hits.is_empty(), collides, "{name} (+{grow}): {hits:?}");
            assert!(hits.iter().all(|c| c.entity_id == b.0), "{name}: {hits:?}");
            // CL-1: the first hit alone is the first of all hits (the automatic path's question), also with every form of both
            let ents = crate::collisions::entity_forms(&s).unwrap();
            let mut both = forms.clone();
            both.extend(s.aliases_of(b.0).unwrap());
            for (fs, ex) in [(&forms, vec![a.0]), (&both, vec![]), (&both, vec![b.0])] {
                assert_eq!(
                    crate::collisions::first_collision_in(crate::collisions::as_pairs(&ents), fs, &ex),
                    crate::collisions::collisions_in(crate::collisions::as_pairs(&ents), fs, &ex)
                        .into_iter()
                        .next(),
                    "{name} (+{grow}) {ex:?}"
                );
            }
            // `except` leaves the other entity out
            assert!(
                folded_collisions(&s, &forms, &[a.0, b.0]).unwrap().is_empty(),
                "{name}"
            );
            assert_eq!(dump_text(&s).unwrap(), before, "{name}: a check wrote");
        }
    }
}

/// The merge dry run names a third entity that already holds a form the target would take; the source and the target never count;
/// the apply output has no `collisions` key (nothing is refused).
#[test]
fn class_a_folded_name_on_two_entities_is_reported_by_merge_dry_run() {
    // (variant, source alias, third entity's alias, collides?)
    let cases = [
        ("case", "Ledger Feed", "ledger feed", true),
        ("hyphen", "Ledger-Sync", "LedgerSync", true),
        ("spaces", "Halden Ledger Feed", "HaldenLedgerFeed", true),
        (
            "near-miss: another name",
            "Ledger Feed",
            "Ledger Feeder Job",
            false,
        ),
        (
            "near-miss: the target's own form",
            "Halden Ledger",
            "Pellmar Queue",
            false,
        ),
        ("near-miss: a shared word", "Ledger", "Ledger Feed", false),
    ];
    for (name, alias, third, collides) in cases {
        for grow in [0usize, 30] {
            let s = mem();
            growth(&s, grow);
            entity(&s, "hls", "service", "HaldenLedgerService", &[alias]);
            entity(&s, "halden-ledger", "service", "Halden Ledger", &[]);
            entity(&s, "pellmar", "service", "Pellmar", &[third]);
            let dir = tempfile::tempdir().unwrap();
            let log = dir.path().join("registry_log.jsonl");
            let req = |dry_run| MergeRequest {
                from: "hls",
                into: "halden-ledger",
                reason: "one service",
                evidence: vec![],
                dry_run,
            };
            let before = dump_text(&s).unwrap();
            let d = merge::apply(&s, &log, &req(true)).unwrap();
            assert_eq!(dump_text(&s).unwrap(), before, "{name}: a dry run wrote");
            let hits = d["collisions"].as_array().unwrap();
            if collides {
                assert_eq!(hits.len(), 1, "{name} (+{grow}): {d}");
                assert_eq!(hits[0]["entity_id"], json!("pellmar"), "{name}");
                assert_eq!(hits[0]["other_form"], json!(third), "{name}");
            } else {
                assert!(hits.is_empty(), "{name} (+{grow}): {d}");
            }
            let out = merge::apply(&s, &log, &req(false)).unwrap();
            assert!(out.get("collisions").is_none(), "{name}: {out}");
        }
    }
}
