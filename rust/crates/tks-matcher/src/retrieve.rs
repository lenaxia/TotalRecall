//! `Retriever.surface_vs_entity` of `tks/retrieve.py`: how well one surface matches ONE known entity.

use crate::propose::score_entity;
use crate::registry::{Index, Registry};
use std::collections::BTreeMap;
use tks_candidates::make_form;
use tks_core::Fault;

/// Which form of the entity an exact match hit; lower is better.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FormKind {
    Id,
    Name,
    Alias,
}

/// How a surface links to an entity.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceMatch {
    /// `alias` | `likely_variant` | `possible_variant`
    pub kind: &'static str,
    pub score: f64,
    pub reasons: Vec<String>,
}

/// A snapshot of the registry with the lookup tables of the reference's `Retriever`.
#[derive(Debug, Clone)]
pub struct Retriever {
    pub idx: Index,
    by_key: BTreeMap<String, BTreeMap<String, FormKind>>,
    by_compact: BTreeMap<String, BTreeMap<String, FormKind>>,
}

fn offer(table: &mut BTreeMap<String, BTreeMap<String, FormKind>>, key: &str, eid: &str, kind: FormKind) {
    if key.is_empty() {
        return;
    }
    let cur = table.entry(key.to_string()).or_default();
    if cur.get(eid).is_none_or(|k| kind < *k) {
        cur.insert(eid.to_string(), kind);
    }
}

impl Retriever {
    #[must_use]
    pub fn new(reg: &Registry) -> Self {
        let idx = Index::new(reg);
        let (mut by_key, mut by_compact) = (BTreeMap::new(), BTreeMap::new());
        for e in &reg.entities {
            let forms = std::iter::once((e.entity_id.as_str(), FormKind::Id))
                .chain(std::iter::once((e.name.as_str(), FormKind::Name)))
                .chain(e.aliases.iter().map(|a| (a.as_str(), FormKind::Alias)));
            for (raw, kind) in forms {
                let f = make_form(raw);
                offer(&mut by_key, &f.key, &e.entity_id, kind);
                offer(&mut by_compact, &f.compact, &e.entity_id, kind);
            }
        }
        Self {
            idx,
            by_key,
            by_compact,
        }
    }

    /// `{entity_id: 'id'|'name'|'alias'}` for the entities one of whose forms equals `text` normalised.
    #[must_use]
    pub fn exact_entities(&self, text: &str) -> BTreeMap<String, FormKind> {
        let f = make_form(text);
        let mut out: BTreeMap<String, FormKind> = BTreeMap::new();
        for (table, k) in [(&self.by_key, &f.key), (&self.by_compact, &f.compact)] {
            for (eid, kind) in table.get(k).into_iter().flatten() {
                if out.get(eid).is_none_or(|cur| *kind < *cur) {
                    out.insert(eid.clone(), *kind);
                }
            }
        }
        out
    }

    /// `kind` is `alias` (the surface equals a registry form), `likely_variant`, or `possible_variant` (only with `weak`).
    /// An entity id that is not in the registry is a `missing_key` fault, as in the reference.
    pub fn surface_vs_entity(
        &self,
        surface: &str,
        eid: &str,
        type_guess: Option<&str>,
        weak: bool,
    ) -> Result<Option<SurfaceMatch>, Fault> {
        if self.exact_entities(surface).contains_key(eid) {
            return Ok(Some(SurfaceMatch {
                kind: "alias",
                score: 1.0,
                reasons: vec![format!("surface equals a registry form of {eid}")],
            }));
        }
        if self.idx.position(eid).is_none() {
            return Err(Fault::missing_key(eid.to_string()));
        }
        let Some(c) = score_entity(&make_form(surface), eid, &self.idx, type_guess) else {
            return Ok(None);
        };
        Ok(match c.band {
            "likely_variant" => Some(SurfaceMatch {
                kind: "likely_variant",
                score: c.score,
                reasons: c.reasons,
            }),
            "possible_variant" if weak => Some(SurfaceMatch {
                kind: "possible_variant",
                score: c.score,
                reasons: c.reasons,
            }),
            _ => None,
        })
    }
}
