//! DN-1 (dd-noise): a name only one design document uses is reference material, not a question for a person. The class
//! `class_dn_reference_name_is_no_daily_question`: a review group whose evidence is one document of manifest type `DESIGN_DOC` is a
//! reference group (its review item is dormant: out of the daily pack and the pre-check); the same name in two design documents, in a
//! design document and meeting notes, in a chat, a mail or a ticket only, or in a document the manifest does not know, is not. Six
//! surface shapes (an identifier, a phrase, an acronym, a two-word service, a person-like name, a hyphenated name), 0 and 30 unrelated
//! design-document names (corpus growth). Invented names, years 2029-2031.
#![allow(clippy::unwrap_used, clippy::panic, clippy::too_many_lines)] // class tests: a test fails by panicking

use serde_json::{Map, Value, json};
use tks_store::{OpenMode, SqliteStore, Store};

const SURFACES: [&str; 6] = [
    "QuillfenWriter",
    "the tarn ledger sweep",
    "QFXR",
    "Heron Planner",
    "Varga Brisk",
    "brine-gate",
];

/// Where a surface is named: the documents (id, manifest type or `None` for a document the manifest lacks), and whether its group is
/// reference material.
/// One placement: what it is, its documents (id, manifest type), whether its group is reference material.
type Placement = (&'static str, Vec<(String, Option<&'static str>)>, bool);

fn placements(year: u32) -> Vec<Placement> {
    let d = |k: &str, n: u32| format!("{k}-{year}0{n}10-01");
    vec![
        ("one design doc", vec![(d("dd", 1), Some("DESIGN_DOC"))], true),
        (
            "two design docs",
            vec![(d("dd", 2), Some("DESIGN_DOC")), (d("bu", 3), Some("DESIGN_DOC"))],
            false,
        ),
        (
            "design + meeting",
            vec![
                (d("dd", 4), Some("DESIGN_DOC")),
                (d("ms", 4), Some("STT_SUMMARY")),
            ],
            false,
        ),
        ("chat only", vec![(d("sl", 5), Some("RAW_TRANSCRIPT"))], false),
        ("meeting only", vec![(d("ms", 6), Some("STT_SUMMARY"))], false),
        ("unknown doc", vec![(d("dd", 7), None)], false),
    ]
}

fn workspace(root: &std::path::Path, manifest: &Map<String, Value>) -> tks_workspace::Workspace {
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::create_dir_all(root.join("out")).unwrap();
    std::fs::write(root.join("seed.json"), "{}").unwrap();
    let wj = json!({"created_at": "2030-01-01T00:00:00Z", "location": {"backend": "sqlite", "path": "tks.db"}, "name": "ws",
                    "ontology_version": 5, "poc": {"corpus_dir": ".", "out_dir": "out"}, "policies": {"poc": {"owner": "cwren"}}});
    std::fs::write(root.join("workspace.json"), wj.to_string()).unwrap();
    std::fs::write(
        root.join("manifest.json"),
        Value::Object(manifest.clone()).to_string(),
    )
    .unwrap();
    tks_workspace::Workspace::open(root, false, None).unwrap()
}

const SYL: [&str; 10] = [
    "zen", "ko", "vath", "mir", "pul", "dra", "ost", "quel", "ib", "tor",
];

/// An unrelated name of a design document (corpus growth), unlike every other one.
fn filler_name(f: usize) -> String {
    let w: String = [SYL[f % 10], SYL[(f / 10 + 3) % 10], SYL[(f * 7 + 1) % 10]].concat();
    let mut c = w.chars();
    c.next()
        .map(|x| x.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
        + &format!(" Index{f}")
}

#[test]
fn class_dn_reference_name_is_no_daily_question() {
    let mut bad = Vec::new();
    for (v, surf) in SURFACES.iter().enumerate() {
        let year = 2029 + u32::try_from(v % 3).unwrap();
        for (p, (why, docs, want)) in placements(year).into_iter().enumerate() {
            for filler in [0usize, 30] {
                let tmp = tempfile::tempdir().unwrap();
                let root = tmp.path().join("ws");
                let mut manifest = Map::new();
                let mut named: Vec<(String, String)> = Vec::new(); // (surface, doc)
                for (doc, ty) in &docs {
                    if let Some(t) = ty {
                        manifest.insert(
                            doc.clone(),
                            json!({"file": format!("{doc}.md"), "type": t, "date": format!("{year}-01-10")}),
                        );
                    }
                    named.push(((*surf).to_string(), doc.clone()));
                }
                for f in 0..filler {
                    let doc = format!("dd-{year}0320-{f:02}");
                    manifest.insert(doc.clone(), json!({"file": format!("{doc}.md"), "type": "DESIGN_DOC", "date": format!("{year}-03-20")}));
                    named.push((filler_name(f), doc));
                }
                std::fs::create_dir_all(root.join("docs")).unwrap();
                for doc in manifest.keys() {
                    std::fs::write(
                        root.join("docs").join(format!("{doc}.md")),
                        format!("Title: {doc}\n\nText.\n"),
                    )
                    .unwrap();
                }
                let ws = workspace(&root, &manifest);
                let store =
                    SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, "2031-01-10T00:00:00Z").unwrap();
                for (s, doc) in &named {
                    store
                        .add_unresolved(doc, std::slice::from_ref(s), &format!("{year}-01-10T00:00:00Z"))
                        .unwrap();
                    store
                        .open_clarification(s, doc, "open", None, None, None)
                        .unwrap();
                }
                let st = crate::bound::analyze(&store, &ws).unwrap();
                let refs = crate::bound::reference_groups(&store, &ws, &st).unwrap();
                let Some(gi) = st.groups.iter().position(|g| g.members.iter().any(|m| m == surf)) else {
                    bad.push(format!("v{v} p{p} g{filler} `{surf}` ({why}): no group"));
                    continue;
                };
                if refs.contains(&gi) != want {
                    bad.push(format!(
                        "v{v} p{p} g{filler} `{surf}` ({why}): reference {} (docs {:?})",
                        refs.contains(&gi),
                        st.groups[gi].docs
                    ));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

fn item(
    kind: &'static str,
    blocks: usize,
    reference: bool,
    settled: bool,
    expired: bool,
) -> crate::bound::Item {
    let blocks: Vec<crate::bound::Block> = (0..blocks)
        .map(|i| ("asks".to_string(), format!("rec-{i}")))
        .collect();
    let reason = crate::bound::dormant_reason(blocks.is_empty(), reference);
    crate::bound::Item {
        key: format!("{kind}-{}", blocks.len()),
        kind,
        group: (kind == "entity").then_some(0),
        correction: None,
        members: vec!["Quillfen Relay".into()],
        blocks,
        effect: json!({}),
        payoff: 0.0,
        newest: "2030-05-01".into(),
        order: 0,
        settled,
        dormant: reason.is_some(),
        dormant_reason: reason,
        tier: 2,
        expired,
    }
}

/// DN-V (debt4-fix D4F-7, class `a dormant review item does not say why`): an item that blocks nothing is dormant `blocks_nothing`,
/// a reference group that blocks something is dormant `reference` (DN-1), one that blocks and is no reference group is not dormant;
/// `totals.reference` counts the open reference items, an expired one too, a settled one not. Variants: entity / commitment items,
/// 0 / 1 / 3 blocks, reference or not, open / expired / settled.
#[test]
fn class_dn_dormant_item_says_why() {
    use crate::bound::{BLOCKS_NOTHING, REFERENCE, dormant_reason, reference_count};
    for (blocks, reference, want) in [
        (0, false, Some(BLOCKS_NOTHING)),
        (0, true, Some(BLOCKS_NOTHING)),
        (1, true, Some(REFERENCE)),
        (3, true, Some(REFERENCE)),
        (1, false, None),
        (3, false, None),
    ] {
        assert_eq!(
            dormant_reason(blocks == 0, reference),
            want,
            "{blocks} blocks, reference {reference}"
        );
    }
    let items = vec![
        item("entity", 2, true, false, false),
        item("entity", 1, true, false, true),
        item("entity", 1, true, true, true),
        item("entity", 0, true, false, false),
        item("entity", 1, false, false, false),
        item("commitment", 0, false, false, false),
    ];
    assert_eq!(reference_count(&items), 2);
    assert_eq!(items[3].dormant_reason, Some(BLOCKS_NOTHING));
    assert_eq!(items[4].dormant_reason, None);
}
