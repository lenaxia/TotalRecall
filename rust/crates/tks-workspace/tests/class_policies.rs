//! WP05 class tests (D07, D31): a policy round trip keeps every key, and a policy value of the wrong type is refused the same way by
//! every reader of this crate (`WorkspacePolicies::from_value`, `Workspace::open`, `Workspace::from_env`'s `threads` read).
//!
//! D07: `to_value` wrote only the keys the type models, so a rewrite of `workspace.json` dropped `poc.precheck`, `poc.entities`,
//! and every other key it did not know, and the fingerprint did not see them. D31: a section that was `false`, `0`, `""` or `[]`
//! read as absent, a switch read by truthiness (`"false"` was on), the spec ranges were not checked (`max_attempts: 0`).
//!
//! Generated layouts: the live-shaped `poc` (precheck, derive, idempotency_days, leases, owner, owner_roles, passes, sources_auto,
//! sources_auto_max) and threads; unknown keys at the top level and in every section that accepts them, with nested objects, lists
//! and dates (2029-2031); known keys present at their default value; precheck / entities with keys this build does not read.
//! Near misses: a field changed in code after the read is written with its NEW value (the read value never comes back), and the
//! valid edge values of every range are accepted. Invented names.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::doc_markdown
)] // class tests: a test fails by panicking

use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use tks_workspace::{Workspace, WorkspacePolicies};

/// Every key path of `v` (objects only; a list is a leaf), with its value.
fn paths(v: &Value, prefix: &str, out: &mut BTreeMap<String, Value>) {
    if let Value::Object(m) = v {
        for (k, x) in m {
            let p = format!("{prefix}/{k}");
            out.insert(p.clone(), x.clone());
            paths(x, &p, out);
        }
    }
}

/// The layouts of the round trip: `(name, policies, unknown key paths that must come back verbatim)`.
fn layouts() -> Vec<(&'static str, Value, Vec<&'static str>)> {
    vec![
        (
            "live-shaped poc",
            json!({"agent_answers": "queue_for_human",
                   "auto_promotion": {"enabled": true, "min_agreeing_documents": 2, "min_confidence_alias": 0.85, "min_confidence_entity": 0.9},
                   "lease": {"default_seconds": 1800, "independent_review": true, "max_attempts": 3},
                   "poc": {"derive": true, "idempotency_days": 7, "leases": "off", "owner": "person:ilsa-marwick",
                           "owner_roles": ["team lead"], "passes": {"relations": 1}, "sources_auto": true, "sources_auto_max": null,
                           "precheck": {"enabled": true, "choices": true, "proposals": false, "prefill": true, "auto_resolve": false,
                                        "promote": false, "items": 40}},
                   "threads": {"status_lines": true},
                   "privacy": {"blocked_flags": ["possible_hr"], "keep_text": true, "max_context_chars": 500},
                   "retention": {"keep_responses_days": 90}, "sources": []}),
            vec!["/poc/precheck"],
        ),
        (
            "entities and an unknown top-level object",
            json!({"poc": {"entities": {"anchors": "provisional", "anchor_kinds": ["login", "ticket"], "next_kind_2031": "barge"}},
                   "harbour_rules": {"since": "2030-06-01", "berths": [3, 7], "pilot": {"name": "Cato Brennagh"}}}),
            vec!["/poc/entities", "/harbour_rules"],
        ),
        (
            "unknown keys in every open section",
            json!({"privacy": {"redact_after": "2029-11-30"}, "retention": {"idempotency_days": 3, "archive": {"years": 2}},
                   "poc": {"quay_mode": "tidal", "corpus_dir": "."}, "recall": {"lantern_block": [1, 2]},
                   "threads": {"fold_after": 12}, "derive": false}),
            vec![
                "/privacy/redact_after",
                "/retention/idempotency_days",
                "/retention/archive",
                "/poc/quay_mode",
                "/poc/corpus_dir",
                "/recall/lantern_block",
                "/threads/fold_after",
                "/derive",
            ],
        ),
        (
            "known keys at their defaults",
            json!({"recall": {"newer_state": true, "relational_block": false}, "threads": {"status_lines": false},
                   "poc": {"promote_gate": true, "owner_roles": [], "backlog": {"enabled": true}, "passes": {},
                           "derive_rule_version": null, "owner": null, "precheck": {}, "entities": {}}}),
            vec![],
        ),
        (
            "precheck with keys this build does not read",
            json!({"poc": {"precheck": {"enabled": false, "min_confidence": 0.75, "promote_min_docs": 3,
                                        "judge_model_2030": "slate-4", "weights": {"name": 0.5}}}}),
            vec!["/poc/precheck"],
        ),
        (
            "null sections and a backlog override",
            json!({"privacy": null, "recall": null, "poc": {"backlog": {"query_log": true, "weights": {"owner": 6.0}},
                   "berth_notes": ["2031-02-14 survey"]}}),
            vec!["/poc/berth_notes"],
        ),
        (
            "everything at once",
            json!({"poc": {"owner": "person:juno-tarrant", "promote_gate": false, "derive_rule_version": 2,
                           "precheck": {"enabled": true, "items": 200, "min_confidence": 1.0},
                           "entities": {"anchors": "off"}, "tide_table": {"2030-03-01": "high"}},
                   "recall": {"relational_block": true, "newer_state": false, "beacon": "on"},
                   "lease": {"default_seconds": 30, "max_attempts": 10}, "zeta": 1}),
            vec![
                "/poc/precheck",
                "/poc/entities",
                "/poc/tide_table",
                "/recall/beacon",
                "/zeta",
            ],
        ),
    ]
}

fn write_ws(root: &Path, policies: &Value) {
    std::fs::create_dir_all(root.join("corpus").join("docs")).unwrap();
    std::fs::create_dir_all(root.join("out")).unwrap();
    let wj = json!({"created_at": "2030-01-01T00:00:00Z", "location": {"backend": "sqlite", "path": "out/tks.db"},
                    "name": "tks-quay", "ontology_version": 5, "poc": {"corpus_dir": "corpus", "out_dir": "out"},
                    "policies": policies, "read_only": false, "spec_version": "1.0", "storage_schema_version": 1,
                    "workspace_id": "ws_0"});
    std::fs::write(root.join("workspace.json"), wj.to_string()).unwrap();
}

/// D07 (WP05). Every key of the policies read is in the manifest form written back, at every depth: a key the type does not model
/// verbatim, a modelled key with its value; the written form reads back to the same form (stable), through `Workspace::open` and a
/// manifest rewrite too; and the fingerprint sees a key the type does not model. Near misses: a field changed after the read is
/// written with its new value.
#[test]
fn class_policies_round_trip_keeps_every_key() {
    for (name, input, verbatim) in layouts() {
        let p =
            WorkspacePolicies::from_value(Some(&input)).unwrap_or_else(|e| panic!("{name}: refused {e:?}"));
        let out = p.to_value();
        let (mut want, mut got) = (BTreeMap::new(), BTreeMap::new());
        paths(&input, "", &mut want);
        paths(&out, "", &mut got);
        for k in want.keys() {
            assert!(
                got.contains_key(k),
                "{name}: the key {k} is kept by a round trip: {out}"
            );
        }
        for k in &verbatim {
            assert_eq!(got.get(*k), want.get(*k), "{name}: {k} comes back verbatim");
        }
        // stable: the written form reads back to itself
        let again = WorkspacePolicies::from_value(Some(&out)).unwrap().to_value();
        assert_eq!(again, out, "{name}: the manifest form is stable");
        // through the file: open, rewrite the manifest, open again
        let dir = tempfile::tempdir().unwrap();
        write_ws(dir.path(), &input);
        let ws = Workspace::open(dir.path(), false, None).unwrap();
        ws.write_manifest().unwrap();
        let disk: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.path().join("workspace.json")).unwrap())
                .unwrap();
        let mut on_disk = BTreeMap::new();
        paths(&disk["policies"], "", &mut on_disk);
        for k in want.keys() {
            assert!(on_disk.contains_key(k), "{name}: {k} survives a manifest rewrite");
        }
        for k in &verbatim {
            assert_eq!(on_disk.get(*k), want.get(*k), "{name}: {k} is written verbatim");
        }
        let reopened = Workspace::open(dir.path(), false, None).unwrap();
        assert_eq!(
            reopened.fingerprint(),
            ws.fingerprint(),
            "{name}: a rewrite keeps the fingerprint"
        );
        // the fingerprint covers the keys the type does not model
        for k in &verbatim {
            let mut changed = input.clone();
            match changed.pointer_mut(k).unwrap() {
                Value::Object(m) => {
                    m.insert("changed_2031".into(), json!(1));
                }
                leaf => *leaf = json!("changed-2031"),
            }
            let d2 = tempfile::tempdir().unwrap();
            write_ws(d2.path(), &changed);
            let other = Workspace::open(d2.path(), false, None).unwrap();
            assert_ne!(
                other.fingerprint(),
                ws.fingerprint(),
                "{name}: changing {k} changes the fingerprint"
            );
        }
    }
    // near misses: a field changed in code after the read is written with its new value, never the one read
    let read = json!({"poc": {"promote_gate": false, "owner": "person:ilsa-marwick", "passes": {"relations": 0},
                               "owner_roles": ["manager"], "leases": "on"},
                      "recall": {"relational_block": true}, "threads": {"status_lines": true}});
    let mut p = WorkspacePolicies::from_value(Some(&read)).unwrap();
    p.promote_gate = true;
    p.owner = None;
    p.passes.clear();
    p.owner_roles.clear();
    p.leases = "off".into();
    p.relational_block = false;
    p.status_lines = false;
    let out = p.to_value();
    let back = WorkspacePolicies::from_value(Some(&out)).unwrap();
    assert!(
        back.promote_gate && back.owner.is_none() && back.passes.is_empty() && back.owner_roles.is_empty(),
        "{out}"
    );
    assert_eq!(back.leases, "off", "{out}");
    assert!(!back.relational_block && !back.status_lines, "{out}");
    // built policies (nothing read) write the compact form as before
    assert!(
        WorkspacePolicies::default()
            .to_value()
            .pointer("/poc/precheck")
            .is_none()
    );
    let mut fresh = Map::new();
    fresh.insert("x_2030".into(), json!({"berth": 1}));
    assert_eq!(
        WorkspacePolicies::from_value(Some(&Value::Object(fresh)))
            .unwrap()
            .to_value()["x_2030"],
        json!({"berth": 1})
    );
}

/// The wrong-typed (or out-of-range) values, each `(pointer, value)` inside an otherwise empty `policies` object.
fn wrong() -> Vec<(&'static str, Value)> {
    let mut v: Vec<(&'static str, Value)> = Vec::new();
    // sections that are not objects (a falsy one read as absent before)
    for s in [
        "/privacy",
        "/auto_promotion",
        "/lease",
        "/retention",
        "/poc",
        "/recall",
        "/threads",
        "/poc/backlog",
        "/poc/precheck",
        "/poc/entities",
    ] {
        for x in [
            json!(false),
            json!(0),
            json!(""),
            json!([]),
            json!("yes"),
            json!(1),
        ] {
            v.push((s, x));
        }
    }
    v.push(("", json!(false)));
    v.push(("", json!([])));
    // switches by truthiness before
    for s in [
        "/poc/promote_gate",
        "/poc/backlog/enabled",
        "/poc/backlog/query_log",
        "/poc/backlog/typed_name",
        "/poc/backlog/head_noun_type",
        "/poc/precheck/enabled",
        "/poc/precheck/prefill",
        "/poc/precheck/choices",
        "/recall/newer_state",
        "/threads/status_lines",
        "/poc/derive",
        "/lease/independent_review",
        "/privacy/keep_text",
    ] {
        for x in [json!("false"), json!(1), json!(0), json!(null), json!("true")] {
            if x.is_null()
                && !s.starts_with("/poc/backlog")
                && !s.starts_with("/poc/precheck")
                && s != "/poc/promote_gate"
            {
                continue;
            }
            v.push((s, x));
        }
    }
    // text and lists of text
    for (s, x) in [
        ("/poc/owner", json!(7)),
        ("/poc/owner", json!(["person:juno-tarrant"])),
        ("/poc/owner", json!(true)),
        ("/poc/owner_roles", json!("manager")),
        ("/poc/owner_roles", json!([1, 2])),
        ("/poc/backlog/identifier_regex", json!(5)),
        ("/poc/backlog/task_verbs", json!(["moor", 3])),
        ("/poc/backlog/work_nouns", json!("survey")),
        ("/poc/entities/anchors", json!(false)),
        ("/poc/entities/anchor_kinds", json!(["login", 4])),
        ("/poc/entities/anchor_kinds", json!("login")),
        ("/poc/precheck/items", json!("40")),
        ("/poc/precheck/items", json!(4.5)),
        ("/poc/precheck/items", json!(-1)),
        ("/poc/precheck/min_confidence", json!("0.8")),
        ("/poc/precheck/min_confidence", json!(1.5)),
        ("/poc/precheck/promote_min_docs", json!(-2)),
        ("/agent_answers", json!(1)),
        ("/poc/leases", json!(true)),
        ("/poc/derive_rule_version", json!("2")),
        ("/poc/idempotency_days", json!("7")),
    ] {
        v.push((s, x));
    }
    // spec ranges
    for (s, x) in [
        ("/lease/max_attempts", 0),
        ("/lease/max_attempts", 11),
        ("/lease/default_seconds", 29),
        ("/lease/default_seconds", 3601),
        ("/auto_promotion/min_agreeing_documents", 0),
        ("/auto_promotion/min_agreeing_documents", 11),
        ("/retention/keep_responses_days", -1),
        ("/retention/keep_responses_days", 3651),
        ("/poc/idempotency_days", 0),
        ("/poc/idempotency_days", 366),
        ("/privacy/max_context_chars", -1),
        ("/privacy/max_context_chars", 5001),
    ] {
        v.push((s, json!(x)));
    }
    for (s, x) in [
        ("/auto_promotion/min_confidence_alias", 1.01),
        ("/auto_promotion/min_confidence_entity", -0.1),
    ] {
        v.push((s, json!(x)));
    }
    v
}

/// `{}` with `value` at `pointer` (intermediate objects created).
fn at(pointer: &str, value: Value) -> Value {
    if pointer.is_empty() {
        return value;
    }
    let mut root = json!({});
    let parts: Vec<&str> = pointer.trim_start_matches('/').split('/').collect();
    let mut cur = &mut root;
    for (i, p) in parts.iter().enumerate() {
        if i + 1 == parts.len() {
            cur[*p] = value.clone();
        } else {
            cur = cur
                .as_object_mut()
                .unwrap()
                .entry((*p).to_string())
                .or_insert(json!({}));
        }
    }
    root
}

/// D31 (WP05). Every wrong type (and every value outside its spec range) is refused by `from_value`, by `Workspace::open` of a
/// file holding it (INVALID_REQUEST, the manifest untouched), and, for `threads`, by the environment workspace's read. Near misses:
/// the valid edge values, `null` and `{}` sections, and the live layout are accepted.
#[test]
fn class_policy_values_of_the_wrong_type_are_refused() {
    let cases = wrong();
    assert!(cases.len() > 100, "{}", cases.len());
    for (ptr, x) in &cases {
        let pol = at(ptr, x.clone());
        assert!(
            WorkspacePolicies::from_value(Some(&pol)).is_err(),
            "from_value accepts {ptr} = {x}: {pol}"
        );
        let dir = tempfile::tempdir().unwrap();
        write_ws(dir.path(), &pol);
        let before = std::fs::read(dir.path().join("workspace.json")).unwrap();
        let e = Workspace::open(dir.path(), true, None).err();
        assert!(
            e.as_ref()
                .is_some_and(|e| e.message.starts_with("workspace.json:")),
            "open accepts {ptr} = {x}: {e:?}"
        );
        assert_eq!(std::fs::read(dir.path().join("workspace.json")).unwrap(), before);
        if ptr.starts_with("/threads") {
            assert!(
                Workspace::from_env(dir.path(), &BTreeMap::new()).is_err(),
                "the environment read accepts {ptr} = {x}"
            );
        }
    }
    // layout keys of the manifest itself
    for (k, x) in [
        ("corpus_dir", json!(5)),
        ("out_dir", json!(false)),
        ("passes_out", json!(["p"])),
    ] {
        let dir = tempfile::tempdir().unwrap();
        write_ws(dir.path(), &json!({}));
        let mut wj: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.path().join("workspace.json")).unwrap())
                .unwrap();
        wj["poc"][k] = x.clone();
        std::fs::write(dir.path().join("workspace.json"), wj.to_string()).unwrap();
        assert!(
            Workspace::open(dir.path(), true, None).is_err(),
            "open accepts poc.{k} = {x}"
        );
    }
    for x in [json!("true"), json!(1), json!("false")] {
        let dir = tempfile::tempdir().unwrap();
        write_ws(dir.path(), &json!({}));
        let mut wj: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.path().join("workspace.json")).unwrap())
                .unwrap();
        wj["read_only"] = x.clone();
        std::fs::write(dir.path().join("workspace.json"), wj.to_string()).unwrap();
        assert!(
            Workspace::open(dir.path(), true, None).is_err(),
            "open accepts read_only = {x}"
        );
    }
    // near misses: valid edges, empty sections, the live layout
    let good = [
        json!({"lease": {"max_attempts": 1, "default_seconds": 30}}),
        json!({"lease": {"max_attempts": 10, "default_seconds": 3600}}),
        json!({"auto_promotion": {"min_agreeing_documents": 1, "min_confidence_alias": 0, "min_confidence_entity": 1}}),
        json!({"auto_promotion": {"min_agreeing_documents": 10, "min_confidence_alias": 1.0}}),
        json!({"retention": {"keep_responses_days": 0}, "poc": {"idempotency_days": 1}}),
        json!({"retention": {"keep_responses_days": 3650}, "poc": {"idempotency_days": 365}}),
        json!({"privacy": {"max_context_chars": 0}}),
        json!({"privacy": {"max_context_chars": 5000}}),
        json!({"privacy": null, "auto_promotion": {}, "lease": null, "retention": {}, "poc": null, "recall": {}, "threads": null}),
        json!({"poc": {"backlog": null, "passes": null, "precheck": null, "entities": {}, "owner": "", "owner_roles": null}}),
        json!({"poc": {"precheck": {"items": 0, "min_confidence": 0, "promote_min_docs": 0, "promote_min_confidence": 1}}}),
        json!({"poc": {"passes": {"relations": "1"}, "backlog": {"task_verbs": [], "identifier_regex": "^X-\\d+$"}}}),
        layouts()[0].1.clone(),
    ];
    for g in &good {
        assert!(
            WorkspacePolicies::from_value(Some(g)).is_ok(),
            "refused a valid value: {g}"
        );
        let dir = tempfile::tempdir().unwrap();
        write_ws(dir.path(), g);
        assert!(
            Workspace::open(dir.path(), true, None).is_ok(),
            "open refused {g}"
        );
    }
}
