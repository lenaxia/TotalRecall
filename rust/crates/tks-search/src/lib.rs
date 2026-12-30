//! `tks-search`: the pure part of the read side (`tks/search.py`, `tks/doccat.py`), no store.
//!
//! * [`tokens`]: `tokenize`, `stem`, stop words.
//! * [`query`]: the query grammar ([`query::parse_query`]), registry expansion ([`query::expand_units`], [`query::Registry`],
//!   [`query::RegistryView`]).
//! * [`corpus`]: rows with weighted fields, the inverted index, BM25 with an exactly rounded idf, matching, the total order
//!   of a result list, and [`corpus::rank_rows`] (the conformance `search.rank`).
//! * [`args`]: the argument checks (`check_date`, `check_limit`, `check_offset`, `as_set`) and the two commitment predicates
//!   (`overlaps_window`, `is_overdue`).
//! * [`doccat`]: `doc_key`, `head_of`, `title_matches`.
//!
//! Scores are integers: `quantise(x, 4)` of the float score (`tks_core::numeric`), never a float that is compared.

pub mod args;
pub mod bin;
pub mod compound;
pub mod corpus;
pub mod doccat;
pub mod query;
pub mod tokens;

#[cfg(test)]
mod class_tf2;

pub use corpus::{Corpus, Folds, Found, Hit, KIND_ORDER, RankRow, Ranked, rank_rows};
pub use query::{Alt, Parsed, Registry, RegistryView, Unit, expand_units, parse_query, parse_query_folded};
pub use tokens::{STOPWORDS, stem, stems, tokenize};
