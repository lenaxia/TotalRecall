//! Class-level regression tests of precheck-fix (DECISIONS PF-2..PF-4, `docs/CLASS_TESTS.md`): a split answer is one unit and never
//! creates one entity twice; a staged row whose reason was computed before a retype is gated again by `promote_only`. Invented
//! names, years 2029-2031, several document kinds, near misses that must NOT trigger.

use crate::bulk::{ApplyOpts, apply_pack, split_units};
use crate::promote::{promote_in, promote_only};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use tks_store::{SqliteStore, Store, row_str};

fn store() -> (tempfile::TempDir, SqliteStore) {
    let dir = tempfile::tempdir().unwrap_or_else(|_| unreachable!());
    let s = SqliteStore::memory().unwrap_or_else(|_| unreachable!());
    s.ensure_commitments().unwrap_or_else(|_| unreachable!());
    for (id, ty, name) in [
        ("orrin", "Person", "Orrin Vale"),
        ("vesna", "Person", "Vesna Kroll"),
        ("ilseok", "Person", "Ilse Okonkwo"),
        ("ferrowind", "Service", "Ferrowind"),
    ] {
        s.add_entity(id, ty, name, &[name.to_string()])
            .unwrap_or_else(|_| unreachable!());
    }
    (dir, s)
}

fn n(s: &SqliteStore, sql: &str) -> i64 {
    s.query(sql, &[]).unwrap_or_else(|_| unreachable!())[0]["n"]
        .as_i64()
        .unwrap_or(-1)
}

fn press(
    s: &SqliteStore,
    dir: &tempfile::TempDir,
    members: &[&str],
    answer: &str,
) -> crate::bulk::ApplyReport {
    let entry = json!({"members": members, "head": members[0], "type_guess": "Service",
                       "choices": {"Pre-check": answer}});
    let mut out = Vec::new();
    apply_pack(
        s,
        &[("q0".to_string(), entry)],
        &json!({"q0": "Pre-check"}),
        &ApplyOpts {
            log_dir: Some(dir.path()),
            actor: Some("t"),
            ..ApplyOpts::default()
        },
        &mut out,
    )
    .unwrap_or_else(|_| unreachable!())
}

/// PF-3 / PF-2: the members of one split answered with the same new entity id (written twice, or once and then `alias:<id>`, in any
/// order) become ONE entity with every such member as an alias; the other parts are decided as before; a split one of whose parts
/// fails leaves the store exactly as it was.
#[test]
#[allow(clippy::too_many_lines, clippy::type_complexity)] // the table of cases
fn class_split_member_answers_name_one_new_entity_once() {
    // (members, answer, the one new id, its aliases, noise surfaces)
    let cases: [(&[&str], &str, &str, &[&str], &[&str]); 7] = [
        // mail: the stored double form of a promoted provisional anchor
        (
            &["Quillmoss", "quill moss", "quill moss CR"],
            "split:Quillmoss=new:Service:quillmoss;quill moss=new:Service:quillmoss;quill moss CR=noise",
            "quillmoss",
            &["Quillmoss", "quill moss"],
            &["quill moss CR"],
        ),
        // ticket: the PF-1 form (new, then alias of it)
        (
            &["Glimmerfen", "glimmer fen", "Glimmerfen ticket 2030"],
            "split:Glimmerfen=new:Service:glimmerfen;glimmer fen=alias:glimmerfen;Glimmerfen ticket 2030=noise",
            "glimmerfen",
            &["Glimmerfen", "glimmer fen"],
            &["Glimmerfen ticket 2030"],
        ),
        // meeting: the alias part written BEFORE the part that creates it
        (
            &["Tidecall", "tide call", "Tidecall sync 2031"],
            "split:tide call=alias:tidecall;Tidecall sync 2031=noise;Tidecall=new:Service:tidecall",
            "tidecall",
            &["tide call", "Tidecall"],
            &["Tidecall sync 2031"],
        ),
        // design doc: three members, one new entity, no noise part
        (
            &["Brasswick", "brass wick", "BrassWick"],
            "split:Brasswick=new:Project:brasswick;brass wick=new:Project:brasswick;BrassWick=new:Project:brasswick",
            "brasswick",
            &["Brasswick", "brass wick", "BrassWick"],
            &[],
        ),
        // chat: a member aliased to an EXISTING entity stays its own decision beside the new one
        (
            &["Kestrel", "kestrel board", "Ferrowind 2029"],
            "split:Kestrel=new:Service:kestrel;kestrel board=alias:kestrel;Ferrowind 2029=alias:ferrowind",
            "kestrel",
            &["Kestrel", "kestrel board"],
            &[],
        ),
        // table row: the new part last, a person and noise before it
        (
            &["Ravelstone | 2030", "Ravel stone", "Ravelstone"],
            "split:Ravelstone | 2030=noise;Ravel stone=new:Service:ravelstone;Ravelstone=new:Service:ravelstone",
            "ravelstone",
            &["Ravel stone", "Ravelstone"],
            &["Ravelstone | 2030"],
        ),
        // a different type on the repeat still means the same id: the first part's decision wins
        (
            &["Lumen", "lumen team"],
            "split:Lumen=new:Team:lumen;lumen team=new:Team:lumen",
            "lumen",
            &["Lumen", "lumen team"],
            &[],
        ),
    ];
    for (members, answer, id, aliases, noise) in cases {
        let (dir, s) = store();
        let ents = n(&s, "SELECT COUNT(*) n FROM entities");
        let r = press(&s, &dir, members, answer);
        assert!(r.errors.is_empty(), "{answer}: {:?}", r.errors);
        assert_eq!(
            n(&s, "SELECT COUNT(*) n FROM entities"),
            ents + 1,
            "{answer}: one new entity"
        );
        for a in aliases {
            assert_eq!(
                s.resolve_entity(a).unwrap_or_else(|_| unreachable!()).as_deref(),
                Some(id),
                "{answer}: {a}"
            );
        }
        for x in noise {
            assert!(
                s.resolve_entity(x).unwrap_or_else(|_| unreachable!()).is_none(),
                "{answer}: {x} is noise"
            );
            assert_eq!(
                n(
                    &s,
                    &format!(
                        "SELECT COUNT(*) n FROM ignore_surfaces WHERE surface='{}'",
                        x.replace('\'', "''")
                    )
                ),
                1,
                "{answer}: {x}"
            );
        }
        assert_eq!(
            n(
                &s,
                &format!("SELECT COUNT(*) n FROM entities WHERE entity_id LIKE '{id}-%'")
            ),
            0
        );
    }
    // the units themselves: same-id parts are one unit at the creating part's place (an alias written before it joins it there);
    // everything else keeps its own unit, in order
    let parts = |spec: &[(&str, Value)]| -> Vec<Value> {
        spec.iter()
            .map(|(m, d)| json!({"member": m, "decision": d}))
            .collect()
    };
    let u = split_units(&parts(&[
        ("A", json!({"action": "alias", "entity_id": "zed"})),
        ("B", json!({"action": "noise"})),
        (
            "C",
            json!({"action": "new", "type": "Service", "entity_id": "zed"}),
        ),
        (
            "D",
            json!({"action": "new", "type": "Service", "entity_id": "zed"}),
        ),
        ("E", json!({"action": "skip"})),
    ]));
    let shape: Vec<(Vec<String>, String)> = u
        .iter()
        .map(|(m, d)| (m.clone(), d["action"].as_str().unwrap_or("").to_string()))
        .collect();
    assert_eq!(
        shape,
        vec![
            (vec!["B".to_string()], "noise".to_string()),
            (
                vec!["C".to_string(), "A".to_string(), "D".to_string()],
                "new".to_string()
            )
        ]
    );
    // near misses: two DIFFERENT new ids stay two entities; an alias of an existing entity is not joined to a new one
    let u = split_units(&parts(&[
        (
            "A",
            json!({"action": "new", "type": "Service", "entity_id": "zed"}),
        ),
        (
            "B",
            json!({"action": "new", "type": "Service", "entity_id": "zed-2031"}),
        ),
        ("C", json!({"action": "alias", "entity_id": "ferrowind"})),
    ]));
    assert_eq!(u.len(), 3);
    let (dir, s) = store();
    let r = press(
        &s,
        &dir,
        &["Moss 2029", "moss board"],
        "split:Moss 2029=new:Service:moss-2029;moss board=new:Service:moss-board",
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(
        n(
            &s,
            "SELECT COUNT(*) n FROM entities WHERE entity_id IN ('moss-2029','moss-board')"
        ),
        2
    );
    // PF-2: a part that fails (an alias of an entity nobody creates) undoes the parts before it: nothing at all is written
    for answer in [
        "split:Quillmoss=new:Service:quillmoss;quill moss=alias:nobody-2030",
        "split:quill moss=noise;Quillmoss=new:Service:ferrowind",
        "split:Quillmoss=alias:orrin;quill moss=alias:nobody-2031",
    ] {
        let (dir, s) = store();
        let before = s
            .query("SELECT * FROM entity_aliases ORDER BY entity_id, alias", &[])
            .unwrap_or_default();
        let ign = n(&s, "SELECT COUNT(*) n FROM ignore_surfaces");
        let ents = n(&s, "SELECT COUNT(*) n FROM entities");
        let r = press(&s, &dir, &["Quillmoss", "quill moss"], answer);
        assert_eq!(r.errors.len(), 1, "{answer}");
        assert_eq!(n(&s, "SELECT COUNT(*) n FROM entities"), ents, "{answer}");
        assert_eq!(n(&s, "SELECT COUNT(*) n FROM ignore_surfaces"), ign, "{answer}");
        assert_eq!(
            s.query("SELECT * FROM entity_aliases ORDER BY entity_id, alias", &[])
                .unwrap_or_default(),
            before,
            "{answer}"
        );
        assert_eq!(n(&s, "SELECT COUNT(*) n FROM review_audit"), 0, "{answer}");
    }
}

/// Stage `subject <pred> object` from `doc` (a `kind` document) through the extraction path, both surfaces as written.
fn stage(s: &SqliteStore, doc: &str, kind: &str, subject: &str, pred: &str, object: &str) -> String {
    let text = format!("{kind} notes. {subject} {pred} {object}.");
    let f = json!({"subject": subject, "predicate": pred, "object": object, "quote": format!("{subject} {pred} {object}"),
                   "qualifiers": {}, "object_kind": "entity", "valid_from": "2030-03-01", "time_resolution": "DEFAULTED_TO_OBSERVED",
                   "assertion_mode": "OBSERVATION", "supersedes": null, "subject_type_guess": null});
    let meta = json!({"date": "2030-03-01", "type": kind, "file": format!("{doc}.md")});
    let reg = tks_engine::registry::StoreRegistry::new(s);
    let fact =
        tks_validate::extract::validate_fact(&f, &text, &meta, &reg).unwrap_or_else(|_| unreachable!());
    let mut fv = fact.to_value();
    tks_engine::extract::store_fact(s, &mut fv, doc).unwrap_or_else(|_| unreachable!());
    fv["fact_id"].as_str().unwrap_or("").to_string()
}

fn staged(s: &SqliteStore, id: &str) -> (String, Option<String>) {
    let r = s
        .query(
            "SELECT status, reject_reason FROM staged_facts WHERE fact_id=?",
            &[json!(id)],
        )
        .unwrap_or_default();
    let r = r.first().cloned().unwrap_or_default();
    (
        row_str(&r, "status").unwrap_or("").to_string(),
        row_str(&r, "reject_reason").map(str::to_string),
    )
}

/// PF-4: a staged row whose `type_conflict` reason was computed while its endpoint had the old type is gated again, with the type the
/// registry has NOW, when it is named; a row that is not named is left exactly as it is; a conflict that still holds keeps its reason.
#[test]
#[allow(clippy::too_many_lines)] // the table of cases
fn class_staged_reason_is_recomputed_after_a_retype() {
    // (document kind, subject, predicate, object surface, entity, old type, new type)
    let cases = [
        (
            "STT_SUMMARY",
            "Orrin Vale",
            "member_of",
            "Lumen Crew",
            "lumen-crew",
            "Service",
            "Team",
        ),
        (
            "RAW_TRANSCRIPT",
            "Vesna Kroll",
            "member_of",
            "Moss Guild",
            "moss-guild",
            "Concept",
            "Project",
        ),
        (
            "DESIGN_DOC",
            "Ilse Okonkwo",
            "member_of",
            "Tidecall 2031",
            "tidecall-2031",
            "Service",
            "Project",
        ),
        (
            "STT_SUMMARY",
            "Orrin Vale",
            "member_of",
            "Brasswick Ring",
            "brasswick-ring",
            "Person",
            "Team",
        ),
        (
            "RAW_TRANSCRIPT",
            "Vesna Kroll",
            "member_of",
            "Kestrel Desk",
            "kestrel-desk",
            "Service",
            "Team",
        ),
        (
            "DESIGN_DOC",
            "Ilse Okonkwo",
            "member_of",
            "Glimmer 2029",
            "glimmer-2029",
            "Concept",
            "Team",
        ),
    ];
    for (kind, subj, pred, obj, eid, old, new) in cases {
        let (_dir, s) = store();
        s.add_entity(eid, old, obj, &[obj.to_string()])
            .unwrap_or_else(|_| unreachable!());
        let fid = stage(&s, &format!("d-{eid}"), kind, subj, pred, obj);
        // a second stale row, never named: it must keep its reason
        let other = stage(&s, &format!("e-{eid}"), kind, "Orrin Vale", pred, obj);
        promote_in(&s, None).unwrap_or_else(|_| unreachable!());
        let (st, why) = staged(&s, &fid);
        assert_eq!(st, "open", "{obj}");
        assert!(
            why.as_deref().is_some_and(|w| w.starts_with("type_conflict:")),
            "{obj}: {why:?}"
        );
        s.retype_entity(eid, new, None).unwrap_or_else(|_| unreachable!());
        let other_before = staged(&s, &other);
        let only: BTreeSet<String> = [fid.clone()].into_iter().collect();
        let c = promote_only(&s, None, Some(&only)).unwrap_or_else(|_| unreachable!());
        assert_eq!(c.promoted, 1, "{obj}");
        assert_eq!(staged(&s, &fid), ("promoted".to_string(), None), "{obj}");
        assert_eq!(
            staged(&s, &other),
            other_before,
            "{obj}: a row not named is not read"
        );
    }
    // near misses: the conflict still holds after the retype (a Person cannot be a member_of target), and a row with no conflict
    let (_dir, s) = store();
    s.add_entity("ravel-desk", "Service", "Ravel Desk", &["Ravel Desk".to_string()])
        .unwrap_or_else(|_| unreachable!());
    let fid = stage(
        &s,
        "d-ravel",
        "STT_SUMMARY",
        "Orrin Vale",
        "member_of",
        "Ravel Desk",
    );
    promote_in(&s, None).unwrap_or_else(|_| unreachable!());
    s.retype_entity("ravel-desk", "Person", None)
        .unwrap_or_else(|_| unreachable!());
    let only: BTreeSet<String> = [fid.clone()].into_iter().collect();
    let c = promote_only(&s, None, Some(&only)).unwrap_or_else(|_| unreachable!());
    assert_eq!(c.promoted, 0);
    let (st, why) = staged(&s, &fid);
    assert_eq!(st, "open");
    assert!(
        why.as_deref().is_some_and(|w| w.contains("object is Person")),
        "{why:?}"
    );
    // an unknown id is simply not read
    let none: BTreeSet<String> = ["no-such-row-2030".to_string()].into_iter().collect();
    assert_eq!(
        promote_only(&s, None, Some(&none))
            .unwrap_or_else(|_| unreachable!())
            .promoted,
        0
    );
}
