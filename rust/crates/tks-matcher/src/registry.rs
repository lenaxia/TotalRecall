//! The entity registry as the matcher sees it: entities (id, type, name) and their aliases, with the insertion semantics of
//! `Store.add_entity` (`INSERT OR IGNORE`: the first definition of an entity id keeps its name and type; aliases accumulate per
//! entity, an exact duplicate is ignored).

use std::collections::BTreeSet;
use tks_candidates::{Form, Weights, make_form, token_weights};

/// One registry entity with its aliases (in insertion order, duplicates removed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entity {
    pub entity_id: String,
    pub type_id: String,
    pub name: String,
    pub aliases: Vec<String>,
}

/// Entities in insertion order.
#[derive(Debug, Clone, Default)]
pub struct Registry {
    pub entities: Vec<Entity>,
}

impl Registry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `Store.add_entity(entity_id, type_id, name, aliases)`.
    pub fn add_entity(&mut self, entity_id: &str, type_id: &str, name: &str, aliases: &[String]) {
        let pos = if let Some(p) = self.entities.iter().position(|e| e.entity_id == entity_id) {
            p
        } else {
            self.entities.push(Entity {
                entity_id: entity_id.to_string(),
                type_id: type_id.to_string(),
                name: name.to_string(),
                aliases: Vec::new(),
            });
            self.entities.len() - 1
        };
        for a in aliases {
            if !self.entities[pos].aliases.contains(a) {
                self.entities[pos].aliases.push(a.clone());
            }
        }
    }

    #[must_use]
    pub fn get(&self, entity_id: &str) -> Option<&Entity> {
        self.entities.iter().find(|e| e.entity_id == entity_id)
    }
}

/// Precomputed forms of every known entity (its name, its id and its aliases) plus the token weights over all of them.
#[derive(Debug, Clone)]
pub struct Index {
    pub entities: Vec<Entity>,
    /// forms per entity (same order as `entities`): sorted by raw text, one per distinct key
    pub forms: Vec<Vec<Form>>,
    pub weights: Weights,
}

impl Index {
    #[must_use]
    pub fn new(reg: &Registry) -> Self {
        let mut forms: Vec<Vec<Form>> = Vec::with_capacity(reg.entities.len());
        for e in &reg.entities {
            let raws: BTreeSet<&str> = std::iter::once(e.name.as_str())
                .chain(std::iter::once(e.entity_id.as_str()))
                .chain(e.aliases.iter().map(String::as_str))
                .collect();
            let mut built: Vec<Form> = Vec::new();
            let mut keys: BTreeSet<String> = BTreeSet::new();
            for raw in raws {
                let fm = make_form(raw);
                if !fm.key.is_empty() && keys.insert(fm.key.clone()) {
                    built.push(fm);
                }
            }
            forms.push(built);
        }
        let all: Vec<Form> = forms.iter().flatten().cloned().collect();
        Self {
            entities: reg.entities.clone(),
            forms,
            weights: token_weights(&all),
        }
    }

    #[must_use]
    pub fn position(&self, entity_id: &str) -> Option<usize> {
        self.entities.iter().position(|e| e.entity_id == entity_id)
    }
}
