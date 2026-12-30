//! `tks-matcher`: the registry half of the matcher (M3 of rustB).
//!
//! * `registry`: the entity registry (`Store.add_entity` semantics) and the precomputed `Index`.
//! * `propose`: `score_entity`, `propose`, `best_suggestion`, `cluster_surfaces`.
//! * `retrieve`: `surface_vs_entity`.
//! * `scope`: `person_shape`, `is_person_like`, `trust_cap`.
//!
//! Pair scoring itself lives in `tks-candidates`. Suggestions only: nothing here binds an alias or creates an entity.

pub mod propose;
pub mod registry;
pub mod retrieve;
pub mod scope;

pub use propose::{
    Cluster, Docs, Item, Member, Proposal, best_suggestion, cluster_surfaces, propose, propose_in,
    score_entity,
};
pub use registry::{Entity, Index, Registry};
pub use retrieve::{FormKind, Retriever, SurfaceMatch};
pub use scope::{is_person_like, person_shape, trust_cap};

#[cfg(test)]
mod tests;
