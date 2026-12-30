//! Folded-name collisions (ED-3, debt-pass4 E-1; DECISIONS AG-2): a written form whose folded form (the matcher's `compact` key,
//! [`tks_candidates::make_form`]: case, spaces, hyphens and stems folded, the folding the engine's entity forms use) is already a
//! form of another registry entity. Two entities on one folded name make the graph tools refuse that name.
//!
//! One rule, three readers: the automatic path refuses such an alias or creation (tks-autopromote `member_names_other`, ED-3);
//! `tks merge --dry-run` and `tks alias_guard check` report the collisions in a `collisions` section and refuse nothing (whether two
//! entities are one thing is a review decision).

use crate::Result;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tks_candidates::make_form;
use tks_store::{Store, row_str};

/// The folded form of a written form (`""` when nothing is left after folding).
#[must_use]
pub fn folded(raw: &str) -> String {
    make_form(raw).compact
}

/// One hit: `form` folds to `folded`, which is already a form of `entity_id` (written there as `other_form`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collision {
    pub form: String,
    pub folded: String,
    pub entity_id: String,
    pub other_form: String,
}

impl Collision {
    /// The report row: `{form, folded, entity_id, other_form}`.
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({"form": self.form, "folded": self.folded, "entity_id": self.entity_id, "other_form": self.other_form})
    }
}

/// The hits of `forms` against `entities` (`(entity_id, its forms as (folded, written))`, in the caller's order: the matcher's
/// index passes its prebuilt `compact` keys), skipping the entities in `except`: in the order of `forms`, then of `entities`; one
/// hit per (form, entity), naming the entity's first form (in its own order) that folds the same. A form that folds to nothing hits
/// nothing.
pub fn collisions_in<'a, I, F>(entities: I, forms: &[String], except: &[&str]) -> Vec<Collision>
where
    I: IntoIterator<Item = (&'a str, F)>,
    F: IntoIterator<Item = (&'a str, &'a str)>,
{
    hits(entities, forms, except, usize::MAX)
}

/// The first hit of [`collisions_in`] (the same order), found without building the others (CL-1, debt5-fix D6F-10: the automatic
/// path asks only whether a member collides, for every group it evaluates; ED-3's loop returned at the first hit).
pub fn first_collision_in<'a, I, F>(entities: I, forms: &[String], except: &[&str]) -> Option<Collision>
where
    I: IntoIterator<Item = (&'a str, F)>,
    F: IntoIterator<Item = (&'a str, &'a str)>,
{
    hits(entities, forms, except, 1).into_iter().next()
}

/// At most `max` hits of [`collisions_in`], in its order.
fn hits<'a, I, F>(entities: I, forms: &[String], except: &[&str], max: usize) -> Vec<Collision>
where
    I: IntoIterator<Item = (&'a str, F)>,
    F: IntoIterator<Item = (&'a str, &'a str)>,
{
    let mut out = Vec::new();
    // fold the forms first: no form folds to anything, no entity needs collecting
    let folded_forms: Vec<(&String, String)> = forms
        .iter()
        .map(|form| (form, folded(form)))
        .filter(|(_, f)| !f.is_empty())
        .collect();
    if folded_forms.is_empty() || max == 0 {
        return out;
    }
    let ents: Vec<(&str, Vec<(&str, &str)>)> = entities
        .into_iter()
        .filter(|(eid, _)| !except.contains(eid))
        .map(|(eid, fs)| (eid, fs.into_iter().collect()))
        .collect();
    for (form, f) in &folded_forms {
        for (eid, fs) in &ents {
            if let Some((_, other)) = fs.iter().find(|(k, _)| *k == f.as_str()) {
                out.push(Collision {
                    form: (*form).clone(),
                    folded: f.clone(),
                    entity_id: (*eid).to_string(),
                    other_form: (*other).to_string(),
                });
                if out.len() >= max {
                    return out;
                }
            }
        }
    }
    out
}

/// One registry entity and its forms as `(folded, written)`: name, id and aliases, sorted by written form, distinct.
pub type EntityForms = (String, Vec<(String, String)>);

/// Every registry entity with its forms ([`EntityForms`]), by entity id.
///
/// # Errors
/// The store's errors.
pub fn entity_forms(store: &dyn Store) -> Result<Vec<EntityForms>> {
    let mut m: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for r in store.query("SELECT entity_id, name FROM entities ORDER BY entity_id", &[])? {
        let eid = row_str(&r, "entity_id").unwrap_or_default().to_string();
        let e = m.entry(eid.clone()).or_default();
        e.insert(eid);
        if let Some(n) = row_str(&r, "name") {
            e.insert(n.to_string());
        }
    }
    for r in store.query(
        "SELECT entity_id, alias FROM entity_aliases ORDER BY entity_id, alias",
        &[],
    )? {
        if let (Some(e), Some(a)) = (
            row_str(&r, "entity_id").and_then(|e| m.get_mut(e)),
            row_str(&r, "alias"),
        ) {
            e.insert(a.to_string());
        }
    }
    Ok(m.into_iter()
        .map(|(k, v)| (k, v.into_iter().map(|w| (folded(&w), w)).collect()))
        .collect())
}

/// `folded_collisions(store, forms, except)`: the hits of `forms` against every registry entity outside `except`
/// ([`collisions_in`] over [`entity_forms`]).
///
/// # Errors
/// The store's errors.
pub fn folded_collisions(store: &dyn Store, forms: &[String], except: &[&str]) -> Result<Vec<Collision>> {
    let ents = entity_forms(store)?;
    Ok(collisions_in(as_pairs(&ents), forms, except))
}

pub(crate) fn as_pairs(
    ents: &[EntityForms],
) -> impl Iterator<Item = (&str, impl Iterator<Item = (&str, &str)>)> {
    ents.iter()
        .map(|(e, fs)| (e.as_str(), fs.iter().map(|(k, w)| (k.as_str(), w.as_str()))))
}

/// Every existing collision of the registry, each pair of entities and folded form once: for each entity (by id) and each of its
/// forms (by written form), the later entities holding the same folded form, as `(entity_id, Collision)`.
///
/// # Errors
/// The store's errors.
pub fn all_collisions(store: &dyn Store) -> Result<Vec<(String, Collision)>> {
    let ents = entity_forms(store)?;
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for (i, (eid, fs)) in ents.iter().enumerate() {
        let written: Vec<String> = fs.iter().map(|(_, w)| w.clone()).collect();
        for c in collisions_in(as_pairs(&ents[i + 1..]), &written, &[]) {
            if seen.insert((eid.clone(), c.entity_id.clone(), c.folded.clone())) {
                out.push((eid.clone(), c));
            }
        }
    }
    Ok(out)
}
