//! D39 (digest-review): class `class_person_typed_name_is_a_review_question`. A name the extractor typed Person that the registry
//! does not know is a review question of the `any` pack on its own (a new person, or a vendor / team the model mistyped, such as
//! "Pellworth" in "the Pellworth vendor contract"): it joins the pool from `staged_entities` without another use, is not dormant
//! (answering it decides whether it can own and be asked: one owner of payoff), and is offered as its own question with the
//! `New Person` / `New Team` choices. Variants: invented vendor and person names, `Person` / `person` / ` PERSON ` spellings, one or
//! two documents, the name inside a longer phrase that is a question of its own; corpus growth: 0 / 25 unrelated staged names.
//! Near misses: the same name typed Service, typed Concept or untyped (not a question by itself: the old rule, a mention only with
//! `include_mentions`); a Person-typed name the registry already knows (resolved: no question); one marked noise (ignored: no
//! question); one whose clarification was answered (closed: no question).
#![allow(clippy::unwrap_used, clippy::panic, clippy::too_many_lines)] // class tests: a test fails by panicking

use crate::bulk::{PageOpts, make_pack};
use crate::{AnalyzeOpts, analyze};
use tks_store::{SqliteStore, Store};

/// (surface, doc stem, the longer phrase it stands in)
const NAMES: [(&str, &str, &str); 6] = [
    ("Pellwyn", "em-20290305", "Pellwyn vendor contract"),
    ("Corvasse", "tk-20300411", "Corvasse renewal quote"),
    ("Ilse Marrow", "sl-20310102", "Ilse Marrow handover notes"),
    ("Brinmoor", "ms-20291120", "Brinmoor invoice address"),
    ("Tavish Orde", "em-20300830", "Tavish Orde onboarding plan"),
    ("Quellby", "tk-20310615", "Quellby support contract"),
];

const SPELLINGS: [&str; 3] = ["Person", "person", " PERSON "];

fn store() -> SqliteStore {
    let s = SqliteStore::memory().unwrap();
    s.ensure_commitments().unwrap();
    s.add_entity(
        "hollis",
        "Person",
        "Hollis Wren",
        &["Hollis Wren".into(), "Hollis".into()],
    )
    .unwrap();
    s
}

fn heads(s: &SqliteStore) -> Vec<(String, String)> {
    let st = analyze(s, &AnalyzeOpts::default()).unwrap();
    let (_, index) = make_pack(
        s,
        Some(&st),
        &PageOpts {
            n: 200,
            kind: "any".into(),
            ..PageOpts::default()
        },
    )
    .unwrap();
    for g in &st.groups {
        if crate::state::typed_person(Some(&g.type_guess)) && g.facts.is_empty() && g.owners.is_empty() {
            assert!(
                !g.dormant && g.payoff > 0.0,
                "{}: dormant {} payoff {}",
                g.head,
                g.dormant,
                g.payoff
            );
        }
    }
    index
        .iter()
        .map(|(_, e)| {
            (
                e["head"].as_str().unwrap_or("").to_string(),
                e["choices"]
                    .as_object()
                    .map(|m| m.keys().cloned().collect::<Vec<_>>().join("|"))
                    .unwrap_or_default(),
            )
        })
        .collect()
}

#[test]
fn class_person_typed_name_is_a_review_question() {
    for growth in [0usize, 25] {
        for (v, (name, stem, phrase)) in NAMES.iter().enumerate() {
            let s = store();
            for g in 0..growth {
                s.insert_staged_entity(
                    &format!("Filler term {g} 2030"),
                    &format!("dd-2030010{}-{g:02}", g % 9),
                    None,
                    None,
                )
                .unwrap();
            }
            let spelling = SPELLINGS[v % SPELLINGS.len()];
            let docs = 1 + v % 2;
            for d in 0..docs {
                let doc = format!("{stem}-{d:02}");
                s.insert_staged_entity(name, &doc, Some(spelling), Some(&format!("the {phrase}")))
                    .unwrap();
                // the longer phrase is its own unresolved subject (a question of its own, as before)
                s.insert_staged_entity(phrase, &doc, None, Some(&format!("the {phrase}")))
                    .unwrap();
                s.open_clarification(phrase, &doc, "open", None, None, None)
                    .unwrap();
            }
            // near misses: other types and no type are not questions on their own
            for (i, other) in [Some("Service"), Some("Concept"), None, Some("unknown")]
                .iter()
                .enumerate()
            {
                s.insert_staged_entity(&format!("Near {name} {i}"), &format!("{stem}-9{i}"), *other, None)
                    .unwrap();
            }
            // near miss: a Person-typed name the registry knows
            s.insert_staged_entity("Hollis Wren", &format!("{stem}-80"), Some("Person"), None)
                .unwrap();
            // near miss: a Person-typed name the owner marked noise
            let noise = format!("{name} Noise");
            s.insert_staged_entity(&noise, &format!("{stem}-81"), Some("Person"), None)
                .unwrap();
            s.add_ignore_surface(&noise, "2030-01-01T00:00:00Z").unwrap();
            // near miss: a Person-typed name whose clarification was answered
            let closed = format!("{name} Closed");
            s.insert_staged_entity(&closed, &format!("{stem}-82"), Some("Person"), None)
                .unwrap();
            s.open_clarification(&closed, &format!("{stem}-82"), "new_entity", None, None, None)
                .unwrap();

            let h = heads(&s);
            let names: Vec<&str> = h.iter().map(|(n, _)| n.as_str()).collect();
            let tag = format!("growth {growth} variant {v} ({spelling:?}, {docs} doc(s))");
            let me = h.iter().find(|(n, _)| n == name);
            assert!(me.is_some(), "{tag}: {name} not offered: {names:?}");
            let choices = &me.unwrap().1;
            assert!(
                choices.contains("New Person") && choices.contains("New Team"),
                "{tag}: {choices}"
            );
            assert!(
                names.contains(phrase),
                "{tag}: the phrase {phrase} is still a question: {names:?}"
            );
            for i in 0..4 {
                let n = format!("Near {name} {i}");
                assert!(!names.contains(&n.as_str()), "{tag}: {n} offered: {names:?}");
            }
            for n in ["Hollis Wren", noise.as_str(), closed.as_str()] {
                assert!(!names.contains(&n), "{tag}: {n} offered: {names:?}");
            }
            assert!(
                !names.iter().any(|n| n.starts_with("Filler term")),
                "{tag}: {names:?}"
            );
        }
    }
}

/// The rule itself: Person in any case and with surrounding space; nothing else.
#[test]
fn typed_person_is_person_only() {
    for t in ["Person", "person", "PERSON", " Person "] {
        assert!(crate::state::typed_person(Some(t)), "{t}");
    }
    for t in ["", "unknown", "Team", "Persona", "People", "Service"] {
        assert!(!crate::state::typed_person(Some(t)), "{t}");
    }
    assert!(!crate::state::typed_person(None));
}
