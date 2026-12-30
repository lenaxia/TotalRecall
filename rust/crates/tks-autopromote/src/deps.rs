//! The seam to the other workers' code. Every item of `crate::pure` (role X) and `tks_triage` (role T) that the stateful part
//! uses is named HERE and nowhere else, so a signature change on their side is a one-file fix.

use tks_textnorm::is_py_space;

pub use crate::pure::{
    Hit, digest, digits, expansions_equivalent, fidelity_of, initials_ok, kind_from_definition,
    looks_acronym, nkey, scan_text,
};
pub use tks_triage::{canon_type, cid_of, key_of};

/// Python `" ".join(s.split())`.
#[must_use]
pub fn squash(s: &str) -> String {
    s.split(is_py_space)
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
