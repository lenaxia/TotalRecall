//! Adapters of the rustD worker: every `dates.*` function. The decoding and encoding live in `tks_dates::adapt` (so the
//! `dates_jsonl` differential binary answers exactly what the cases check); this file only registers the function ids.

use serde_json::Value;
use tks_core::Fault;

pub type Adapter = fn(&Value) -> Result<Value, Fault>;

macro_rules! dates_adapters {
    ($($id:literal),* $(,)?) => {
        /// `(function id, adapter)` of every `dates.*` function.
        pub const ADAPTERS: &[(&str, Adapter)] = &[
            $(($id, |i| tks_dates::adapt::call($id, i).unwrap_or_else(|| Err(Fault::missing_key($id))))),*
        ];
    };
}

dates_adapters!(
    "dates.parse_date_value",
    "dates.is_iso_date",
    "dates.doc_anchor",
    "dates.full_dates",
    "dates.parse_partial",
    "dates.infer_direction",
    "dates.leading_header_end",
    "dates.order_hint",
    "dates.local_anchor",
    "dates.quoted_anchor",
    "dates.explicit_year",
    "dates.weekday_hint",
    "dates.pick_year",
    "dates.precision_of",
    "dates.info_precision",
    "dates.display",
    "dates.prompt_year_rules",
    "dates.proximity_alternative",
    "dates.resolve",
    "dates.resolve_field",
);

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    ADAPTERS.iter().find(|(f, _)| *f == function).map(|(_, a)| *a)
}
