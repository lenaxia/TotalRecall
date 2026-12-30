//! Pure read-side text rules shared by the history views (tks-history), the promote gate and the extraction passes:
//!
//! * [`items`]: `tks/items.py`, which item a slot statement is about (rules Q, S1-S4, L), `section_label`, `same_item`, `short_names`;
//! * [`date_clause`]: `tks/date_clause.py`, a target date that belongs to another clause of its quote (EV-7);
//! * [`availability`]: whether a record says when its person is away or available (rows-a4 item 5);
//! * [`cues`]: the word lists of `tks/passes_config.py` these rules read, and the change / reversal cue patterns of `tks/history.py`.
//!
//! Every pattern is the reference's Python pattern text, run by the Python-compatible engine `crate::pyre`; offsets are code point
//! indices, as in the reference.

pub mod availability;
pub mod cues;
pub mod date_clause;
#[allow(clippy::module_inception)]
// the crate tks-items kept its module layout when it moved here (simp-c A9)
pub mod items;
pub mod py;

pub use date_clause::other_clause;
pub use items::{Item, item_of, same_item, section_label, short_names};
