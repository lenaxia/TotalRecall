//! rustH adapters (role w): filled by the worker of that role.

use crate::adapters::Adapter;

#[must_use]
pub fn lookup(_function: &str) -> Option<Adapter> {
    None
}
