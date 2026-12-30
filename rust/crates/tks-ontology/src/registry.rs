//! The entity registry as the validators see it: the read side of `Store` that `tks/extract.py`, `tks/commitments.py` and
//! `tks/owner_rule.py` use (`resolve_entity`, the type of an entity, its name and aliases, the user's noise surfaces).
//!
//! [`EntityRegistry`] is the seam: the engine implements it over its store, tests use [`MemRegistry`]. The resolution rule is the
//! reference's `Store.resolve_entity`, exactly:
//!
//! 1. the surface is stripped (Python `str.strip`);
//! 2. an entity id equal to it (exact, case sensitive) wins;
//! 3. else the first alias (in `entity_id` order) with `lower(alias) = lower(surface)`: SQLite's `lower()` folds ASCII only;
//! 4. else, when the surface is not ASCII, the first alias (in `entity_id, alias` order) with an equal `match_key`.
//!
//! A name is NOT a form of its own: the seed lists the name among the aliases, so a registry that wants a name to resolve must hold
//! it as an alias (the reference's conformance harness does the same, and [`MemRegistry::add_entity`] does not add it).

use std::collections::{BTreeMap, BTreeSet};
use tks_textnorm::{is_py_space, match_key};

/// One entity of the registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityRecord {
    pub entity_id: String,
    pub type_id: String,
    pub name: String,
}

/// The reads the validators make. Every method is infallible: a store that cannot answer answers "nothing known" (the reference's
/// `owner_rule._forms` swallows store errors the same way).
pub trait EntityRegistry {
    /// `Store.resolve_entity(surface)`: the entity id the surface is an id or alias of, else `None`.
    fn resolve_entity(&self, surface: &str) -> Option<String>;

    /// `Store.resolve_entity(entity_id, want_type=True)`: the type of the entity whose id equals the (stripped) argument.
    fn entity_type(&self, entity_id: &str) -> Option<String>;

    /// The entity row by id (exact).
    fn entity(&self, entity_id: &str) -> Option<EntityRecord>;

    /// The aliases of an entity, ordered by alias (code point order).
    fn aliases_of(&self, entity_id: &str) -> Vec<String>;

    /// `Store.ignore_surfaces_list()`: the user-declared noise surfaces, ordered.
    fn ignore_surfaces_list(&self) -> Vec<String>;

    /// The alias half of the resolution (steps 3 and 4): the entity id whose alias equals the surface, else `None`.
    fn lookup_alias(&self, surface: &str) -> Option<String>;

    /// The callback form of the reference (`resolve_entity(surface, want_type=False)`): the type when `want_type`, else the id.
    fn resolve(&self, surface: &str, want_type: bool) -> Option<String> {
        if want_type {
            self.entity_type(surface)
        } else {
            self.resolve_entity(surface)
        }
    }
}

/// An in-memory registry with the `INSERT OR IGNORE` semantics of `Store.add_entity`: the first definition of an entity id keeps
/// its name and type, aliases accumulate, an exact duplicate is ignored.
#[derive(Debug, Clone, Default)]
pub struct MemRegistry {
    entities: BTreeMap<String, EntityRecord>,
    aliases: BTreeSet<(String, String)>,
    noise: BTreeSet<String>,
}

impl MemRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `Store.add_entity(entity_id, type_id, name, aliases)`.
    pub fn add_entity(&mut self, entity_id: &str, type_id: &str, name: &str, aliases: &[String]) {
        self.entities
            .entry(entity_id.to_string())
            .or_insert_with(|| EntityRecord {
                entity_id: entity_id.to_string(),
                type_id: type_id.to_string(),
                name: name.to_string(),
            });
        for a in aliases {
            self.aliases.insert((entity_id.to_string(), a.clone()));
        }
    }

    /// A user-declared noise surface (`ignore_surfaces`).
    pub fn add_ignore_surface(&mut self, surface: &str) {
        self.noise.insert(surface.to_string());
    }
}

impl EntityRegistry for MemRegistry {
    fn resolve_entity(&self, surface: &str) -> Option<String> {
        let s = surface.trim_matches(is_py_space);
        if self.entities.contains_key(s) {
            return Some(s.to_string());
        }
        self.lookup_alias_stripped(s)
    }

    fn entity_type(&self, entity_id: &str) -> Option<String> {
        self.entities
            .get(entity_id.trim_matches(is_py_space))
            .map(|e| e.type_id.clone())
    }

    fn entity(&self, entity_id: &str) -> Option<EntityRecord> {
        self.entities.get(entity_id).cloned()
    }

    fn aliases_of(&self, entity_id: &str) -> Vec<String> {
        self.aliases
            .iter()
            .filter(|(e, _)| e == entity_id)
            .map(|(_, a)| a.clone())
            .collect()
    }

    fn ignore_surfaces_list(&self) -> Vec<String> {
        self.noise.iter().cloned().collect()
    }

    fn lookup_alias(&self, surface: &str) -> Option<String> {
        self.lookup_alias_stripped(surface.trim_matches(is_py_space))
    }
}

impl MemRegistry {
    fn lookup_alias_stripped(&self, s: &str) -> Option<String> {
        let lowered = s.to_ascii_lowercase();
        if let Some((e, _)) = self
            .aliases
            .iter()
            .find(|(_, a)| a.to_ascii_lowercase() == lowered)
        {
            return Some(e.clone());
        }
        if s.is_ascii() {
            return None;
        }
        let key = match_key(s);
        self.aliases
            .iter()
            .find(|(_, a)| match_key(a) == key)
            .map(|(e, _)| e.clone())
    }
}
