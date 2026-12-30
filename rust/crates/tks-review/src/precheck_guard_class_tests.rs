//! Class tests of the member-kind guards of the pack pre-check (DECISIONS RG-1, RG-2; `docs/CLASS_TESTS.md`). Invented names,
//! years 2029-2031, every document kind (mail, ticket, meeting, design, chat), the registry grown with unrelated entities, near misses
//! that must NOT trigger.
//!
//! * `class_rg_member_kind_sub_thing_is_never_automatic`: an agreed `alias:` / `anchor:` answer whose group holds a milestone, a code
//!   review or a package of the target is never applied automatically, and the pre-fill is the split that keeps those members apart
//!   (the member's own registered thing, else a package a new entity of the package anchors' type, a milestone or code review
//!   noise).
//! * `class_rg_member_kind_near_misses_stay_automatic`: a suffix or cue word that is part of the real name, no word boundary, a word
//!   that only looks like a cue, a kind word suffix (`...Service`), a member that is the target written another way.
//! * `class_rg_package_suffixes_are_learned_from_sibling_anchors`: two package anchors beside their siblings teach their one-word
//!   suffix; an anchor without a registered sibling, one teacher, two words, or a kind word teaches nothing.
//! * `class_rg_two_person_split_is_prefilled`: both judges `split` and every member names a registry Person: pre-filled as that
//!   split, whatever the class labels; never automatic. Near misses: a Service part, an unknown part, the same person twice, the
//!   judges not both splitting.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::type_complexity
)] // class tests: a test fails by panicking

use crate::precheck::{Guard, Outcome, Policy, judge_pair_guarded, pack_form, with_member_anchors};
use crate::precheck_guard::{Registry, SubKind, compound_suffix, sub_things};
use serde_json::{Value, json};
use tks_anchors::scan::Known;

fn on() -> Policy {
    Policy {
        enabled: true,
        auto_resolve: true,
        prefill: true,
        promote: true,
        ..Policy::default()
    }
}

fn known(id: &str, ty: &str, name: &str, forms: &[&str]) -> Known {
    Known {
        entity_id: id.into(),
        type_id: ty.into(),
        name: name.into(),
        forms: forms.iter().map(|f| (*f).to_string()).collect(),
    }
}

/// A provisional package anchor (as `tks_anchors::Provisional::entities` holds it) and its block.
fn package(name: &str) -> (Value, Value) {
    let id = format!("anchor:package:{}", name.to_lowercase());
    let e =
        json!({"entity_id": id, "type": "Service", "name": name, "aliases": [name], "kinds": ["package"]});
    let b = json!({"entity_id": id, "type": "Service", "name": name, "kinds": ["package"], "aliases": [name], "docs": 3});
    (e, b)
}

fn service_anchor(slug: &str, name: &str, aliases: &[&str]) -> (Value, Value) {
    let id = format!("anchor:service_name:{slug}");
    let e = json!({"entity_id": id, "type": "Service", "name": name, "aliases": aliases, "kinds": ["service_name"]});
    let b = json!({"entity_id": id, "type": "Service", "name": name, "kinds": ["service_name"], "aliases": aliases, "docs": 4});
    (e, b)
}

const PEOPLE: [(&str, &str, &str); 6] = [
    ("ilvarr", "Ilse Varrow", "Ilse"),
    ("tquent", "Teodor Quenby", "Teodor"),
    ("mekwas", "Marisol Ekwasi", "Marisol"),
    ("bokanu", "Bram Okanu", "Bram"),
    ("svarnl", "Saskia Varnell", "Saskia"),
    ("olindh", "Otto Lindhagen", "Otto"),
];

/// The invented registry, grown with `extra` unrelated entities and unrelated package anchors.
fn registry(extra: usize) -> Registry {
    let mut k = vec![
        known("quillmoss", "Service", "Quillmoss", &["Quillmoss", "quillmoss"]),
        known("ferrowind", "Service", "Ferrowind", &["Ferrowind"]),
        known("glimmerfen", "Service", "Glimmerfen", &["Glimmerfen"]),
        known("tidecall", "Service", "Tidecall", &["Tidecall"]),
        known("brasswick", "Service", "Brasswick", &["Brasswick"]),
        known("ravelstone", "Service", "Ravelstone", &["Ravelstone"]),
        known("sablecrest", "Service", "Sablecrest", &["Sablecrest"]),
        known("kestrelmoor", "Service", "Kestrelmoor", &["Kestrelmoor"]),
        known("orrinvale", "Service", "Orrinvale", &["Orrinvale"]),
        known("orrinvalegate", "Service", "OrrinvaleGate", &["OrrinvaleGate"]),
        known(
            "lanterncanary",
            "Service",
            "Lantern Canary",
            &["Lantern Canary", "LanternCanary"],
        ),
        known("beta-harbor", "Service", "Beta Harbor", &["Beta Harbor"]),
        known("marrowgate", "Service", "Marrowgate", &["Marrowgate"]),
        known("harrowlight", "Service", "Harrowlight", &["Harrowlight"]),
        known(
            "harrowlightservice",
            "Service",
            "HarrowlightService",
            &["HarrowlightService"],
        ),
        known("velloran", "Service", "Velloran", &["Velloran"]),
        known("pellucid-7f3a9c21", "Service", "PELL", &["PELL", "PellucidRelay"]),
    ];
    for (id, name, short) in PEOPLE {
        k.push(known(id, "Person", name, &[name, short]));
    }
    for i in 0..extra {
        k.push(known(
            &format!("filler-{i}"),
            "Concept",
            &format!("Filler {i} 2030"),
            &[],
        ));
        k.push(known(
            &format!("fillerpack-{i}"),
            "Service",
            &format!("Fillerpack{i}"),
            &[],
        ));
    }
    let mut prov = vec![
        // siblings, two teachers each: "Kit", "Bundle", "Qpt"
        package("RavelstoneKit"),
        package("OrrinvaleKit"),
        package("SablecrestBundle"),
        package("GlimmerfenBundle"),
        // its own anchor: a package of Kestrelmoor (and a second teacher of "Qpt")
        package("KestrelmoorQpt"),
        package("TidecallQpt"),
        // one teacher only: "Loom" is not learned
        package("MarrowgateLoom"),
        // more than one word after the sibling's name: teaches nothing
        package("RavelstoneQuietHarbor"),
        package("SablecrestQuietHarbor"),
        // a kind word teaches nothing: Harrowlight + HarrowlightService (anchor) + HarrowlightEngine
        package("HarrowlightEngine"),
        // no registered sibling: teaches nothing
        package("UnrootedWidget"),
        service_anchor("tidepool", "Tidepool", &["Tidepool", "tide pool"]),
    ];
    for i in 0..extra {
        prov.push(package(&format!("Fillerpack{i}Shard")));
    }
    Registry::build(&k, &prov)
}

fn item(members: &[&str], extra: Value) -> Value {
    let mut it = json!({"key": "k", "kind": "entity", "members": members, "head": members[0], "n_docs": 4,
                        "task_phrase": null, "person_like": false, "choices": [], "suggestions": []});
    if let Value::Object(m) = extra {
        for (k, v) in m {
            it[k] = v;
        }
    }
    it
}

fn docs(i: usize) -> (&'static str, String) {
    let kinds = [
        "mail-2029-04",
        "tk-2030-02",
        "ms-2031-06",
        "design-2029-11",
        "chat-2030-09",
        "mail-2031-12",
    ];
    let id = kinds[i % kinds.len()];
    (
        id,
        format!(
            "{id}: the thing in question is the one this document is about, as everyone on the thread agreed in 2030."
        ),
    )
}

fn verdict(class: &str, answer: &str, doc: &str) -> Value {
    json!({"key": "k", "class": class, "answer": answer, "confidence": 0.95,
           "quotes": [{"doc_id": doc, "quote": "the thing in question is the one this document is about"}]})
}

fn judge(
    reg: &Registry,
    it: &Value,
    a: &Value,
    b: &Value,
    pol: &Policy,
    doc: &(&str, String),
) -> (Outcome, Option<String>) {
    let load = |id: &str| (id == doc.0).then(|| doc.1.clone());
    let exists = |e: &str| !reg.forms_of(e).is_empty();
    let person = |p: &str| reg.person_of(p);
    let g = Guard { reg, person: &person };
    let (oc, ans, _) = judge_pair_guarded(it, Some(a), Some(b), pol, &load, &exists, &g);
    (oc, ans)
}

#[test]
fn class_rg_member_kind_sub_thing_is_never_automatic() {
    // (members, judges' answer, extra item fields, expected pre-filled answer, the kinds kept apart)
    let cases: Vec<(Vec<&str>, &str, Value, &str, Vec<SubKind>)> = vec![
        // a milestone after the name, in another spelling of the target
        (
            vec!["quillmoss", "*Quillmoss*", "Quillmoss GA"],
            "alias:quillmoss",
            json!({}),
            "split:quillmoss=alias:quillmoss;*Quillmoss*=alias:quillmoss;Quillmoss GA=noise",
            vec![SubKind::Milestone],
        ),
        // a milestone before the name, with a connective
        (
            vec!["Ferrowind", "launch of Ferrowind"],
            "alias:ferrowind",
            json!({}),
            "split:Ferrowind=alias:ferrowind;launch of Ferrowind=noise",
            vec![SubKind::Milestone],
        ),
        // a two-word event
        (
            vec!["Glimmerfen", "Glimmerfen code freeze"],
            "alias:glimmerfen",
            json!({}),
            "split:Glimmerfen=alias:glimmerfen;Glimmerfen code freeze=noise",
            vec![SubKind::Milestone],
        ),
        // code reviews, after and before the name: no entity
        (
            vec!["Tidecall", "Tidecall CR", "PR for Tidecall"],
            "alias:tidecall",
            json!({}),
            "split:Tidecall=alias:tidecall;Tidecall CR=noise;PR for Tidecall=noise",
            vec![SubKind::Review, SubKind::Review],
        ),
        // a seeded package suffix, no anchor of its own: a new entity of the package anchors' type
        (
            vec!["Brasswick", "BrasswickTests"],
            "alias:brasswick",
            json!({}),
            "split:Brasswick=alias:brasswick;BrasswickTests=new:Service",
            vec![SubKind::Package],
        ),
        // a learned suffix (Kit, taught by RavelstoneKit) on another service
        (
            vec!["Velloran", "VelloranKit"],
            "alias:velloran",
            json!({}),
            "split:Velloran=alias:velloran;VelloranKit=new:Service",
            vec![SubKind::Package],
        ),
        // a package with its own anchor, beside the plain name of the service whose alias is another form
        (
            vec!["Kestrelmoor", "KestrelmoorQpt"],
            "alias:kestrelmoor",
            json!({}),
            "split:Kestrelmoor=alias:kestrelmoor;KestrelmoorQpt=anchor:anchor:package:kestrelmoorqpt",
            vec![SubKind::Package],
        ),
        // a member that is a registry entity of its own and extends the name: whatever its suffix
        (
            vec!["Orrinvale", "OrrinvaleGate"],
            "alias:orrinvale",
            json!({}),
            "split:Orrinvale=alias:orrinvale;OrrinvaleGate=alias:orrinvalegate",
            vec![SubKind::Package],
        ),
        // one member, all of it a package of the target: its own answer, not a split
        (
            vec!["SablecrestBundle"],
            "alias:sablecrest",
            json!({}),
            "anchor:anchor:package:sablecrestbundle",
            vec![SubKind::Package],
        ),
        // the target named by an anchor answer (its block in the item), a review of it
        (
            vec!["Tidepool", "tide pool", "tide pool CR"],
            "anchor:anchor:service_name:tidepool",
            json!({"anchor": {"entity_id": "anchor:service_name:tidepool", "name": "Tidepool", "aliases": ["Tidepool"]}}),
            "split:Tidepool=anchor:anchor:service_name:tidepool;tide pool=anchor:anchor:service_name:tidepool;tide pool CR=noise",
            vec![SubKind::Review],
        ),
        // the target known only through a suggestion of the item (an acronym id), a package of a member
        (
            vec!["PellucidRelay", "PellucidRelayCanary"],
            "alias:pellucid-7f3a9c21",
            json!({"suggestions": [{"entity_id": "pellucid-7f3a9c21", "name": "PELL"}]}),
            "split:PellucidRelay=alias:pellucid-7f3a9c21;PellucidRelayCanary=new:Service",
            vec![SubKind::Package],
        ),
    ];
    for extra in [0usize, 60] {
        let reg = registry(extra);
        for (v, (members, ans, more, want, kinds)) in cases.iter().enumerate() {
            let it = item(members, more.clone());
            let doc = docs(v);
            for (ca, cb) in [
                ("already-answered", "already-answered"),
                ("obsolete", "answerable-from-evidence"),
            ] {
                let (oc, got) = judge(
                    &reg,
                    &it,
                    &verdict(ca, ans, doc.0),
                    &verdict(cb, ans, doc.0),
                    &on(),
                    &doc,
                );
                assert_eq!(oc, Outcome::Prefilled, "case {v} {members:?} extra {extra}");
                assert_eq!(got.as_deref(), Some(*want), "case {v} {members:?} extra {extra}");
            }
            // promote alone, and pre-fill off: still never applied
            let promote_only = Policy {
                auto_resolve: false,
                prefill: false,
                ..on()
            };
            let (oc, _) = judge(
                &reg,
                &it,
                &verdict("already-answered", ans, doc.0),
                &verdict("already-answered", ans, doc.0),
                &promote_only,
                &doc,
            );
            assert_eq!(oc, Outcome::Human, "case {v} promote-only");
            let ms: Vec<String> = members.iter().map(|m| (*m).to_string()).collect();
            let id = ans.split_once(':').map_or("", |x| x.1);
            let forms = {
                let mut f = reg.forms_of(id);
                f.push(id.rsplit(':').next().unwrap_or("").to_string());
                if let Some(n) = more["anchor"]["name"].as_str() {
                    f.push(n.to_string());
                }
                if let Some(n) = more["suggestions"][0]["name"].as_str() {
                    f.push(n.to_string());
                }
                f
            };
            let got: Vec<SubKind> = sub_things(&ms, id, &forms, &reg)
                .into_iter()
                .map(|s| s.kind)
                .collect();
            assert_eq!(&got, kinds, "case {v} kinds");
        }
    }
}

#[test]
fn class_rg_member_kind_near_misses_stay_automatic() {
    // (members, judges' answer): each stays the judges' answer, applied automatically
    let cases: Vec<(Vec<&str>, &str)> = vec![
        // the cue word is part of the real name
        (vec!["Lantern Canary", "LanternCanary"], "alias:lanterncanary"),
        (vec!["Beta Harbor", "beta harbor"], "alias:beta-harbor"),
        // no word boundary before the suffix
        (vec!["Marrowgate", "Marrowgatetests"], "alias:marrowgate"),
        // a word that only looks like a cue
        (vec!["Quillmoss", "Quillmoss GAP"], "alias:quillmoss"),
        (vec!["Tidecall", "Tidecall CRQ"], "alias:tidecall"),
        (vec!["Ferrowind", "Ferrowind builds"], "alias:ferrowind"),
        // a kind word suffix (taught by no anchor, seeded nowhere)
        (vec!["Brasswick", "BrasswickService"], "alias:brasswick"),
        (vec!["Velloran", "VelloranEngine"], "alias:velloran"),
        // a suffix only an anchor without a registered sibling has, one package taught, or two words after a sibling
        (vec!["Glimmerfen", "GlimmerfenWidget"], "alias:glimmerfen"),
        (vec!["Velloran", "VelloranLoom"], "alias:velloran"),
        (vec!["Velloran", "VelloranQuietHarbor"], "alias:velloran"),
        // the target written another way
        (vec!["QUILLMOSS", "Quill-moss", "@quillmoss"], "alias:quillmoss"),
        // a cue word as a whole member (nothing to be part of)
        (vec!["Tidecall", "Rollout"], "alias:tidecall"),
    ];
    for extra in [0usize, 60] {
        let reg = registry(extra);
        for (v, (members, ans)) in cases.iter().enumerate() {
            let it = item(members, json!({}));
            let doc = docs(v);
            let (oc, got) = judge(
                &reg,
                &it,
                &verdict("already-answered", ans, doc.0),
                &verdict("obsolete", ans, doc.0),
                &on(),
                &doc,
            );
            assert_eq!(
                oc,
                Outcome::AutoResolved,
                "near miss {v} {members:?} extra {extra}"
            );
            assert_eq!(got.as_deref(), Some(*ans), "near miss {v}");
        }
    }
    // the split helpers on their own
    assert_eq!(compound_suffix("OrbitDNS", "Orbit").as_deref(), Some("DNS"));
    assert_eq!(
        compound_suffix("HTTPServerTests", "HTTPServer").as_deref(),
        Some("Tests")
    );
    assert_eq!(compound_suffix("ABCKit", "ABC").as_deref(), Some("Kit"));
    assert_eq!(
        compound_suffix("Orbit-Canary", "Orbit").as_deref(),
        Some("Canary")
    );
    assert_eq!(compound_suffix("Orbitcanary", "Orbit"), None);
    assert_eq!(compound_suffix("Orbit", "Orbit"), None);
    assert_eq!(compound_suffix("Hy", "Orbit"), None);
}

#[test]
fn class_rg_package_suffixes_are_learned_from_sibling_anchors() {
    for extra in [0usize, 60] {
        let reg = registry(extra);
        let s = reg.suffixes();
        assert!(
            s.contains("kit") && s.contains("bundle") && s.contains("qpt"),
            "learned: {s:?}"
        );
        assert!(s.contains("tests") && s.contains("canary"), "seeded: {s:?}");
        assert!(
            !s.contains("engine") && !s.contains("service"),
            "kind words: {s:?}"
        );
        assert!(!s.contains("widget"), "no sibling: {s:?}");
        assert!(!s.contains("loom"), "one teacher: {s:?}");
        assert!(
            !s.contains("harbor") && !s.contains("quietharbor"),
            "two words: {s:?}"
        );
        // an unrelated filler package teaches only its own suffix, never one of the cases
        assert_eq!(s.contains("shard"), extra > 0);
    }
    // no package anchor in the registry: a package kept apart is a new Concept
    let bare = Registry::build(&[known("brasswick", "Service", "Brasswick", &["Brasswick"])], &[]);
    assert_eq!(bare.package_type(), "Concept");
    let ms = vec!["Brasswick".to_string(), "BrasswickTests".to_string()];
    let subs = sub_things(&ms, "brasswick", &["Brasswick".to_string()], &bare);
    assert_eq!(subs.len(), 1);
    assert_eq!(subs[0].answer, "new:Concept");
    // a split part naming another member's anchor carries its block, as the pack turns it into an entity
    let reg = registry(0);
    let it = item(&["Kestrelmoor", "KestrelmoorQpt"], json!({}));
    let ans = "split:Kestrelmoor=alias:kestrelmoor;KestrelmoorQpt=anchor:anchor:package:kestrelmoorqpt";
    let x = with_member_anchors(&it, ans, &reg);
    assert_eq!(
        x["member_anchors"]["anchor:package:kestrelmoorqpt"]["name"],
        json!("KestrelmoorQpt")
    );
    assert_eq!(
        x["member_anchors"]["anchor:package:kestrelmoorqpt"]["kind"],
        json!("package")
    );
    let store = tks_store::SqliteStore::memory().unwrap();
    let run = pack_form(&store, &x, ans).unwrap();
    assert!(
        run.starts_with("split:Kestrelmoor=alias:kestrelmoor;KestrelmoorQpt=new:Service:")
            && run.contains("kestrelmoorqpt"),
        "{run}"
    );
    // the item's own anchor is not repeated
    let own = item(
        &["Tidepool", "tide pool CR"],
        json!({"anchor": {"entity_id": "anchor:service_name:tidepool", "name": "Tidepool", "type": "Service"}}),
    );
    assert!(
        with_member_anchors(
            &own,
            "split:Tidepool=anchor:anchor:service_name:tidepool;tide pool CR=noise",
            &reg
        )
        .get("member_anchors")
        .is_none()
    );
}

#[test]
fn class_rg_two_person_split_is_prefilled() {
    // (members, answer a, answer b, expected pre-fill)
    let cases: Vec<(Vec<&str>, &str, &str, &str)> = vec![
        (vec!["Ilse / Teodor"], "split", "split", "people:ilvarr+tquent"),
        (
            vec!["Varrow, Ilse / Quenby, Teodor"],
            "split",
            "split:Ilse=alias:ilvarr;Teodor=alias:tquent",
            "people:ilvarr+tquent",
        ),
        (vec!["Marisol and Bram"], "split", "split", "people:mekwas+bokanu"),
        (vec!["@Saskia & @Otto"], "split", "split", "people:svarnl+olindh"),
        (
            vec!["Ilse/Teodor/Bram"],
            "split",
            "split",
            "people:ilvarr+tquent+bokanu",
        ),
        (
            vec!["Otto Lindhagen", "Varnell, Saskia"],
            "split",
            "split",
            "split:Otto Lindhagen=alias:olindh;Varnell, Saskia=alias:svarnl",
        ),
        (
            vec!["Marisol", "Teodor Quenby"],
            "split",
            "split",
            "split:Marisol=alias:mekwas;Teodor Quenby=alias:tquent",
        ),
    ];
    for extra in [0usize, 60] {
        let reg = registry(extra);
        for (v, (members, a, b, want)) in cases.iter().enumerate() {
            let it = item(members, json!({"person_like": true}));
            let doc = docs(v);
            // whatever the class labels (one judge needs a person), and stated by both: pre-filled, never automatic
            for (ca, cb) in [
                ("answerable-from-evidence", "needs-human"),
                ("already-answered", "already-answered"),
            ] {
                let (oc, got) = judge(
                    &reg,
                    &it,
                    &verdict(ca, a, doc.0),
                    &verdict(cb, b, doc.0),
                    &on(),
                    &doc,
                );
                assert_eq!(oc, Outcome::Prefilled, "case {v} {members:?}");
                assert_eq!(got.as_deref(), Some(*want), "case {v}");
            }
        }
        // near misses: escalated as before
        let misses: Vec<(Vec<&str>, &str, &str)> = vec![
            (vec!["Ilse / Quillmoss"], "split", "split"),
            (vec!["Ilse / Wendeline"], "split", "split"),
            (vec!["Ilse / Ilse Varrow"], "split", "split"),
            (vec!["Varrow, Ilse"], "split", "split"),
            (vec!["Ilse / Teodor"], "split", "alias:ilvarr"),
            (vec!["Ilse / Teodor"], "noise", "split"),
            (vec!["Ilse", "Ferrowind"], "split", "split"),
        ];
        for (v, (members, a, b)) in misses.iter().enumerate() {
            let it = item(members, json!({}));
            let doc = docs(v);
            let (oc, got) = judge(
                &reg,
                &it,
                &verdict("answerable-from-evidence", a, doc.0),
                &verdict("needs-human", b, doc.0),
                &on(),
                &doc,
            );
            assert_eq!(oc, Outcome::Human, "miss {v} {members:?}");
            assert!(got.is_none(), "miss {v}");
        }
    }
}
