//! The proposal of a group question with the generic fixes of DECISIONS RA-1 (`policies.poc.precheck.proposals`, off by default).
//! The classes come from a judged sample of review questions: no rule names an entity, a document or a phrase of
//! a corpus; the word lists are generic English and infrastructure vocabulary.
//!
//! In order:
//! 1. **Component suffix -> alias of the base** (class b): a member is a registry name plus only component words (`<X> table`,
//!    `<X>-preprod`, `<X>` plus a build-kit suffix, `<X> service`), or a registry name is the member plus one component word (`<X> layer`, `<X> tool`):
//!    an alias of that entity (a part of a service is answered by the service).
//! 2. **Noise shapes** (class d): a count (`22 ...`, `five ...`), a trailing instance number (`... (5124)`), an acronym that is no
//!    registry name followed only by infrastructure words (`<ACRONYM> queue`): noise. (A one-document phrase ending
//!    in a work-artifact noun was a rule here; it was 1 right / 1 wrong on dev and 1 wrong on the holdout, and was removed.)
//! 3. **Demotions** (class c): the top alias is NOT proposed when the member only matches as the part of a longer registry form and
//!    is seen in more documents than a name phrase may be (`named_phrase_max_docs`: a word used that often on its own names its
//!    own thing: `Ferry` is not `Acme Ferry`), or when the match is by sound alone between one token and a multi-word form.
//! 4. **Spelling variants** (class a): the top alias at `possible_variant` (>= 0.70) is proposed when the reason is spelling or
//!    sound (`spelling similarity` 0.75-0.99, `sounds alike`, `same words in a different order`) or the member is the initialism of
//!    the entity's name with the type matching, the runner-up is at least 0.05 lower, and neither side is a person.
//! 5. Otherwise the proposal of [`crate::pack::proposal`] (an alias at `min_confidence_alias`, a source person, a new entity of the
//!    type guess).

use crate::Result;
use tks_store::Store;
use tks_triage::{Group, State, Sugg};
use tks_workspace::Workspace;

/// Words that name a PART of a service or project (a table, a stage, a build artifact), not a thing of its own.
pub const COMPONENT_WORDS: &[&str] = &[
    "table",
    "tables",
    "dynamodb",
    "ddb",
    "cdk",
    "release",
    "preprod",
    "prod",
    "beta",
    "gamma",
    "stack",
    "stacks",
    "queue",
    "queues",
    "service",
    "services",
    "lambda",
    "lambdas",
    "layer",
    "tool",
    "tools",
    "package",
    "pipeline",
    "pipelines",
    "canary",
    "canaries",
    "dashboard",
    "dashboards",
    "alarm",
    "alarms",
    "bucket",
    "buckets",
    "cluster",
    "fleet",
    "fleets",
    "host group",
    "endpoint",
    "endpoints",
    "job",
    "jobs",
    "db",
    "database",
    "repo",
    "repository",
    "workflow",
];
/// Infrastructure words after an acronym that is no registry name (`SQS queue`): a resource, not a name.
pub const RESOURCE_WORDS: &[&str] = &[
    "queue",
    "queues",
    "table",
    "tables",
    "bucket",
    "buckets",
    "topic",
    "topics",
    "stream",
    "streams",
    "role",
    "roles",
    "key",
    "keys",
    "instance",
    "instances",
    "function",
    "functions",
];
/// Count words that start a phrase counting things (`five pipeline blockers`).
pub const COUNT_WORDS: &[&str] = &[
    "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "dozen",
    "several", "multiple",
];

fn words(s: &str) -> Vec<String> {
    s.split(|c: char| c.is_whitespace() || c == '-' || c == '_' || c == '/')
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn component(w: &str) -> bool {
    COMPONENT_WORDS.contains(&w) || tks_site::site().infra_words.iter().any(|x| x == w)
}

/// The component words: the generic ones, then the site profile's `infra_words`.
fn component_words() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = COMPONENT_WORDS.to_vec();
    v.extend(tks_site::site().infra_words.iter().map(String::as_str));
    v
}

fn label_for(ch: &[(String, String)], answer: &str) -> Option<String> {
    ch.iter().find(|(_, a)| a == answer).map(|(l, _)| l.clone())
}

/// Rule 1: the registry entity a member is a component of, by exact resolution of the base name.
fn component_base(store: &dyn Store, g: &Group) -> Result<Option<String>> {
    for m in &g.members {
        let raw: Vec<&str> = m
            .split(|c: char| c.is_whitespace() || c == '-' || c == '_' || c == '/')
            .filter(|w| !w.is_empty())
            .collect();
        // `<base> <component words>`: the longest base first
        for cut in (1..raw.len()).rev() {
            if raw[cut..].iter().all(|w| component(&w.to_lowercase())) {
                let base = raw[..cut].join(" ");
                if let Some(e) = store.resolve_entity(&base)?
                    && is_thing(store, &e)?
                {
                    return Ok(Some(e));
                }
            }
        }
        // one compact token with a component suffix (`<Base>` + a component word, no separator)
        if raw.len() == 1 {
            let lw = m.to_lowercase();
            for w in component_words() {
                if lw.len() > w.len() + 2 && lw.ends_with(w) {
                    let base = &m[..m.len() - w.len()];
                    if let Some(e) = store.resolve_entity(base)?
                        && is_thing(store, &e)?
                    {
                        return Ok(Some(e));
                    }
                }
            }
        }
        // `<member> <component word>` is a registry name: `X translation` -> `X translation layer`
        for w in component_words() {
            if let Some(e) = store.resolve_entity(&format!("{m} {w}"))?
                && is_thing(store, &e)?
            {
                return Ok(Some(e));
            }
        }
    }
    Ok(None)
}

/// A service, project or concept: what a component belongs to (never a person or a team).
fn is_thing(store: &dyn Store, e: &str) -> Result<bool> {
    Ok(matches!(
        store.entity_type(e)?.as_deref(),
        Some("Service" | "Project" | "Concept")
    ))
}

/// Rule 2: the group is a noise shape.
fn noise_shape(store: &dyn Store, g: &Group) -> Result<bool> {
    if g.person.like {
        return Ok(false);
    }
    for m in &g.members {
        let w = words(m);
        let Some(first) = w.first() else { continue };
        let count = first.chars().all(|c| c.is_ascii_digit()) || COUNT_WORDS.contains(&first.as_str());
        if count && w.len() >= 2 {
            return Ok(true);
        }
        let t = m.trim_end();
        if t.ends_with(')')
            && let Some(i) = t.rfind('(')
        {
            let inner = &t[i + 1..t.len() - 1];
            if !inner.is_empty() && inner.chars().any(|c| c.is_ascii_digit()) && i > 0 {
                return Ok(true);
            }
        }
        let raw: Vec<&str> = m.split_whitespace().collect();
        if raw.len() >= 2
            && raw[0].len() >= 2
            && raw[0].chars().all(|c| c.is_ascii_uppercase())
            && raw[1..]
                .iter()
                .all(|x| RESOURCE_WORDS.contains(&x.to_lowercase().as_str()))
            && store.resolve_entity(raw[0])?.is_none()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn via_form(s: &Sugg) -> Option<String> {
    let r = s.reasons.first()?;
    let i = r.rfind(" [")?;
    r.strip_suffix(']').map(|x| x[i + 2..].to_string())
}

fn spelling(s: &Sugg) -> Option<f64> {
    s.reasons.iter().find_map(|r| {
        r.strip_prefix("spelling similarity ")
            .and_then(|t| t.split_whitespace().next())
            .and_then(|x| x.parse::<f64>().ok())
    })
}

fn has(s: &Sugg, prefix: &str) -> bool {
    s.reasons.iter().any(|r| r.starts_with(prefix))
}

/// Rule 3: should the top alias NOT be proposed?
fn demoted(s: &Sugg, g: &Group, ws: &Workspace) -> bool {
    let via = via_form(s).unwrap_or_default();
    let member = s.via.clone().unwrap_or_else(|| g.head.clone());
    let (wm, wv) = (words(&member), words(&via));
    // the member is only a part of a longer form, and is used on its own in many documents
    let part = wv.len() > wm.len() && wm.iter().all(|w| wv.contains(w));
    let many = i64::try_from(g.docs.len()).unwrap_or(i64::MAX) > ws.policies.backlog.named_phrase_max_docs;
    if part && many && has(s, "substring of the other form") {
        return true;
    }
    // a match by sound alone between one token and a multi-word form
    let sound_only = has(s, "sounds alike") && spelling(s).is_none() && !has(s, "exact after normalisation");
    sound_only && wm.len() == 1 && wv.len() >= 2
}

/// Rule 4: is the top suggestion a spelling / sound / initialism variant safe to propose?
fn variant(s: &Sugg, next: Option<&Sugg>, g: &Group) -> bool {
    if s.score < 0.70 || g.person.like || s.ty.as_deref() == Some("Person") || g.type_guess == "Person" {
        return false;
    }
    if next.is_some_and(|n| n.score > s.score - 0.05) {
        return false;
    }
    let spell = spelling(s).is_some_and(|x| (0.75..1.0).contains(&x));
    let sound = has(s, "sounds alike") || has(s, "sounds nearly alike");
    let order = has(s, "same words in a different order");
    let member = s.via.clone().unwrap_or_else(|| g.head.clone());
    let init = s.reasons.iter().any(|r| {
        r.strip_prefix('\'')
            .and_then(|t| t.split_once("' is the initialism of"))
            .is_some_and(|(x, _)| x.eq_ignore_ascii_case(member.trim()))
    }) && has(s, "type matches");
    spell || sound || order || init
}

/// The label key `a` accepts (RA-1).
pub fn proposal(
    store: &dyn Store,
    st: &State,
    g: &Group,
    ch: &mut Vec<(String, String)>,
    ws: &Workspace,
) -> Result<Option<String>> {
    if let Some(e) = component_base(store, g)? {
        return Ok(Some(ensure_alias(store, ch, &e)?));
    }
    if noise_shape(store, g)?
        && let Some(l) = label_for(ch, "noise")
    {
        return Ok(Some(l));
    }
    let sugg = tks_triage::evidence::suggest(store, st, g, 2)?;
    if let Some(top) = sugg
        .first()
        .filter(|t| t.kind.as_deref() != Some("new_from_source") && t.entity_id.is_some())
    {
        let eid = top.entity_id.clone().unwrap_or_default();
        if demoted(top, g, ws) {
            return Ok(fallback(ch, g));
        }
        if (top.score >= ws.policies.auto_promotion.min_confidence_alias || variant(top, sugg.get(1), g))
            && let Some(l) = label_for(ch, &format!("alias:{eid}"))
        {
            return Ok(Some(l));
        }
    }
    crate::pack::proposal(store, st, g, ch, ws)
}

/// The label of the alias choice of `e`, added before the new-entity choices when the suggestions did not offer it.
fn ensure_alias(store: &dyn Store, ch: &mut Vec<(String, String)>, e: &str) -> Result<String> {
    let want = format!("alias:{e}");
    if let Some(l) = label_for(ch, &want) {
        return Ok(l);
    }
    let name = store
        .entity_row(e)?
        .and_then(|r| tks_store::row_str(&r, "name").map(str::to_string))
        .unwrap_or_else(|| e.to_string());
    let mut label = format!("Alias of {name}");
    if ch.iter().any(|(l, _)| *l == label) {
        label = format!("{label} [{e}]");
    }
    let at = ch.iter().position(|(_, a)| a.starts_with("new:")).unwrap_or(0);
    ch.insert(at, (label.clone(), want));
    Ok(label)
}

/// The proposal without the alias: a source person, else a new entity of the type guess.
fn fallback(ch: &[(String, String)], g: &Group) -> Option<String> {
    if let Some((l, _)) = ch.iter().find(|(_, a)| a.starts_with("new:Person:")) {
        return Some(l.clone());
    }
    let tg = g.type_guess.trim();
    if tg.is_empty() || tg == "unknown" {
        return None;
    }
    label_for(ch, &format!("new:{tg}"))
}

#[cfg(test)]
mod class_tests {
    use super::*;
    use tks_store::SqliteStore;

    fn store() -> SqliteStore {
        let s = SqliteStore::memory().unwrap_or_else(|_| unreachable!());
        for (id, ty, name, al) in [
            ("ferrowind", "Service", "Ferrowind", vec!["Ferrowind", "FRW"]),
            ("quillmoss-api", "Service", "QuillmossAPI", vec!["QuillmossAPI"]),
            (
                "tidecall-layer",
                "Service",
                "Tidecall Translation Layer",
                vec!["Tidecall Translation Layer"],
            ),
            ("lumen-team", "Team", "Lumen", vec!["Lumen"]),
            ("ilseok", "Person", "Ilse Okonkwo", vec!["Ilse Okonkwo"]),
        ] {
            let a: Vec<String> = al.iter().map(ToString::to_string).collect();
            s.add_entity(id, ty, name, &a).unwrap_or_else(|_| unreachable!());
        }
        s
    }

    fn group(members: &[&str], docs: usize) -> Group {
        Group {
            gid: "g".into(),
            members: members.iter().map(ToString::to_string).collect(),
            keys: members.iter().map(|m| m.to_lowercase()).collect(),
            head: members[0].to_string(),
            type_guess: "Service".into(),
            docs: (0..docs).map(|i| format!("doc-2030-{i}")).collect(),
            facts: std::collections::BTreeSet::new(),
            facts_alone: 0,
            owners: std::collections::BTreeSet::new(),
            subjects: std::collections::BTreeSet::new(),
            quotes: Vec::new(),
            impact: 0,
            forms: members.iter().map(ToString::to_string).collect(),
            person: tks_triage::PersonInfo::default(),
            person_cands: Vec::new(),
            rank: 1,
            loader: None,
            sugg: std::cell::OnceCell::new(),
            payoff: 1.0,
            payoff_parts: tks_triage::backlog::PayoffParts::default(),
            task_phrase: None,
            dormant: false,
        }
    }

    #[test]
    fn class_proposal_component_suffix_is_alias_of_base() {
        let s = store();
        let yes = [
            (vec!["Ferrowind table", "Ferrowind tables"], "ferrowind"),
            (vec!["Ferrowind-preprod"], "ferrowind"),
            (vec!["QuillmossAPICDK"], "quillmoss-api"),
            (vec!["Ferrowind DynamoDB table"], "ferrowind"),
            (vec!["Tidecall Translation"], "tidecall-layer"),
            (vec!["FRW service", "FRW Service"], "ferrowind"),
        ];
        for (m, want) in yes {
            assert_eq!(
                component_base(&s, &group(&m, 3)).ok().flatten().as_deref(),
                Some(want),
                "{m:?}"
            );
        }
        let no = [
            vec!["Ferrowind migration"],    // a project ABOUT the service
            vec!["Lumen table"],            // a team has no tables: not a thing
            vec!["Ilse Okonkwo service"],   // a person
            vec!["new Ferrowind stack"],    // the base is not a registry name
            vec!["Brasswick queue"],        // unknown base
            vec!["Ferrowind 2031 roadmap"], // non-component words
        ];
        for m in no {
            assert_eq!(component_base(&s, &group(&m, 3)).ok().flatten(), None, "{m:?}");
        }
    }

    /// ext-review item 5: the site profile's `infra_words` are component words too (`<service> <infra word>` is a part of the
    /// service), in every form the generic words take; without the profile the same groups are not components.
    #[test]
    fn class_site_infra_words_are_component_words() {
        let s = store();
        let site = tks_site::Site::from_value(
            &serde_json::json!({"version": 1, "infra_words": ["nodepool", "podgroup"]}),
        )
        .unwrap_or_else(|_| unreachable!());
        let yes = [
            vec!["Ferrowind nodepool"],
            vec!["Ferrowind podgroup", "Ferrowind Podgroup"],
            vec!["Ferrowind-podgroup"],
            vec!["FerrowindNodepool"],
            vec!["FRW podgroup"],
            vec!["Ferrowind preprod podgroup"],
        ];
        for m in &yes {
            let got = tks_site::with_site(site.clone(), || component_base(&s, &group(m, 3)).ok().flatten());
            assert_eq!(got.as_deref(), Some("ferrowind"), "{m:?}");
            assert_eq!(
                component_base(&s, &group(m, 3)).ok().flatten(),
                None,
                "{m:?} without the profile"
            );
        }
        for m in [
            vec!["Lumen podgroup"],
            vec!["Brasswick nodepool"],
            vec!["Ferrowind podgroups migration"],
        ] {
            let got = tks_site::with_site(site.clone(), || component_base(&s, &group(&m, 3)).ok().flatten());
            assert_eq!(got, None, "{m:?}");
        }
    }

    #[test]
    fn class_proposal_noise_shapes() {
        let s = store();
        let yes = [
            vec!["22 Ravelstone findings"],
            vec!["five pipeline blockers"],
            vec!["Seven Brasswick canaries"],
            vec!["Tidecall CR (40213)"],
            vec!["SQSX queue", "SQSX queues"],
            vec!["KMV topic"],
        ];
        for m in yes {
            assert!(noise_shape(&s, &group(&m, 1)).unwrap_or(false), "{m:?}");
        }
        let no = [
            vec!["FRW queue"],             // the acronym IS a registry name: a component, not noise
            vec!["Ravelstone"],            // a name
            vec!["Tidecall 2030"],         // a year is not a count
            vec!["Ravelstone (Tidecall)"], // no number in the parentheses
            vec!["Kestrel Dashboard"],     // not an acronym + resource
            vec!["5"],                     // a bare number has no thing counted
        ];
        for m in no {
            assert!(!noise_shape(&s, &group(&m, 1)).unwrap_or(true), "{m:?}");
        }
        let mut p = group(&["Seven Brasswick canaries"], 1);
        p.person.like = true;
        assert!(
            !noise_shape(&s, &p).unwrap_or(true),
            "a person-like group is never noise"
        );
    }

    fn sugg(score: f64, via: &str, reasons: &[&str], ty: &str) -> Sugg {
        let mut r: Vec<String> = reasons.iter().map(ToString::to_string).collect();
        if let Some(f) = r.first_mut() {
            *f = format!("{f} [{via}]");
        }
        Sugg {
            entity_id: Some("e".into()),
            score,
            band: tks_candidates::band(score).into(),
            reasons: r,
            via: None,
            ty: Some(ty.into()),
            ..Sugg::default()
        }
    }

    #[test]
    fn class_proposal_part_of_longer_form_and_variants() {
        let ws = Workspace::at("/nonexistent/db", "/nonexistent", None, None);
        // demoted: the member is only a part of a longer form and is used alone in many documents; sound alone, one token
        let part = sugg(
            0.97,
            "Ferrowind Lambda",
            &["spelling similarity 1.00", "substring of the other form"],
            "Service",
        );
        assert!(demoted(&part, &group(&["Lambda"], 12), &ws));
        assert!(
            !demoted(&part, &group(&["Lambda"], 2), &ws),
            "few documents: a sub-name of the entity"
        );
        let sound = sugg(
            0.9,
            "Q console",
            &["sounds alike (phonetic key 'kknsl')"],
            "Service",
        );
        assert!(demoted(&sound, &group(&["qconsole"], 5), &ws));
        let spelled = sugg(
            0.9,
            "Q console",
            &["sounds alike (phonetic key 'kknsl')", "spelling similarity 0.80"],
            "Service",
        );
        assert!(!demoted(&spelled, &group(&["qconsole"], 5), &ws));
        // variants proposed at possible_variant
        let g = group(&["Ferowind"], 4);
        for r in [
            vec!["spelling similarity 0.83"],
            vec!["sounds alike (phonetic key 'frwnt')"],
            vec!["same words in a different order"],
            vec!["sounds nearly alike"],
        ] {
            assert!(
                variant(&sugg(0.74, "Ferrowind", &r, "Service"), None, &g),
                "{r:?}"
            );
        }
        let near = [
            (
                sugg(0.74, "Ferrowind", &["spelling similarity 1.00"], "Service"),
                None,
            ), // a whole-token hit with extra words
            (
                sugg(0.66, "Ferrowind", &["spelling similarity 0.83"], "Service"),
                None,
            ), // below 0.70
            (
                sugg(0.74, "Ferrowind", &["prefix of the other form"], "Service"),
                None,
            ), // no spelling or sound reason
            (
                sugg(0.74, "Ilse Okonkwo", &["spelling similarity 0.83"], "Person"),
                None,
            ), // a person
            (
                sugg(0.74, "Ferrowind", &["spelling similarity 0.83"], "Service"),
                Some(sugg(0.72, "Ferrowynd", &["spelling similarity 0.8"], "Service")),
            ), // ambiguous
            (
                sugg(0.74, "Ferrowind", &["spelling similarity 0.70"], "Service"),
                None,
            ), // weak spelling
        ];
        for (s, next) in near {
            assert!(!variant(&s, next.as_ref(), &g), "{:?}", s.reasons);
        }
        // an initialism with the type matching
        let ini = sugg(
            0.7,
            "Ferrowind Router Works",
            &[
                "'FRW' is the initialism of 'Ferrowind Router Works'",
                "type matches (Service)",
            ],
            "Service",
        );
        assert!(variant(&ini, None, &group(&["FRW"], 9)));
        let ini_other_way = sugg(
            0.7,
            "FRW",
            &[
                "'FRW' is the initialism of 'Ferro Wind'",
                "type mismatch (guess Service, entity is Concept)",
            ],
            "Concept",
        );
        assert!(!variant(&ini_other_way, None, &group(&["Ferro Wind"], 9)));
    }
}
