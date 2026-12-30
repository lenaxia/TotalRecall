//! The store as a registry.

use std::cell::RefCell;
use tks_core::Error;
use tks_matcher::Registry;
use tks_ontology::{EntityRecord, EntityRegistry};
use tks_store::{Store, row_str};
use tks_textnorm::is_py_space;

/// An [`EntityRegistry`] over a store. The trait is infallible (the reference's validators swallow store errors too); the first
/// storage error is remembered and surfaced by [`StoreRegistry::check`], which callers run after each validation, so a failing
/// database can never pass as "nothing resolves".
pub struct StoreRegistry<'a> {
    store: &'a dyn Store,
    err: RefCell<Option<Error>>,
}

impl<'a> StoreRegistry<'a> {
    #[must_use]
    pub fn new(store: &'a dyn Store) -> Self {
        Self {
            store,
            err: RefCell::new(None),
        }
    }

    /// The first storage error since the last call, if any.
    pub fn check(&self) -> Result<(), Error> {
        self.err.borrow_mut().take().map_or(Ok(()), Err)
    }

    fn keep<T>(&self, r: Result<T, Error>) -> Option<T> {
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                let mut slot = self.err.borrow_mut();
                if slot.is_none() {
                    *slot = Some(e);
                }
                None
            }
        }
    }
}

impl std::fmt::Debug for StoreRegistry<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoreRegistry").finish_non_exhaustive()
    }
}

impl EntityRegistry for StoreRegistry<'_> {
    fn resolve_entity(&self, surface: &str) -> Option<String> {
        self.keep(self.store.resolve_entity(surface)).flatten()
    }

    fn entity_type(&self, entity_id: &str) -> Option<String> {
        self.keep(self.store.entity_type(entity_id.trim_matches(is_py_space)))
            .flatten()
    }

    fn entity(&self, entity_id: &str) -> Option<EntityRecord> {
        let row = self.keep(self.store.entity_row(entity_id)).flatten()?;
        Some(EntityRecord {
            entity_id: row_str(&row, "entity_id")?.to_string(),
            type_id: row_str(&row, "type_id")?.to_string(),
            name: row_str(&row, "name")?.to_string(),
        })
    }

    fn aliases_of(&self, entity_id: &str) -> Vec<String> {
        self.keep(self.store.aliases_of(entity_id)).unwrap_or_default()
    }

    fn ignore_surfaces_list(&self) -> Vec<String> {
        self.keep(self.store.ignore_surfaces_list()).unwrap_or_default()
    }

    fn lookup_alias(&self, surface: &str) -> Option<String> {
        self.keep(self.store.lookup_alias(surface)).flatten()
    }
}

/// The matcher's registry from the store: entities ordered by id, their aliases ordered (what `candidates.Index(store)` reads).
pub fn matcher_registry(store: &dyn Store) -> Result<Registry, Error> {
    let mut reg = Registry::new();
    let mut aliases: std::collections::BTreeMap<String, Vec<String>> = std::collections::BTreeMap::new();
    for r in store.aliases_all()? {
        aliases
            .entry(row_str(&r, "entity_id").unwrap_or_default().to_string())
            .or_default()
            .push(row_str(&r, "alias").unwrap_or_default().to_string());
    }
    for e in store.entities_all()? {
        let id = row_str(&e, "entity_id").unwrap_or_default();
        reg.add_entity(
            id,
            row_str(&e, "type_id").unwrap_or_default(),
            row_str(&e, "name").unwrap_or_default(),
            aliases.get(id).map_or(&[][..], Vec::as_slice),
        );
    }
    Ok(reg)
}
