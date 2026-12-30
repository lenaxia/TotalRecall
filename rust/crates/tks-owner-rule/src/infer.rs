//! Owner inference from the author of a correspondence block (port of `tks/owner_infer.py`, D58 / D60): code, no model, nothing
//! corpus specific.
//!
//! Owners are mostly missing because the text names none (docs/OWNER.md section 1). In a ticket, an e-mail thread or a chat the
//! single largest recoverable case is the AUTHOR of a first-person commitment (`I'll order the part`): the block header says who wrote
//! it. This module holds the pure rules of that inference:
//!
//! * [`first_person`]: the first-person commitment wording of a quote (subject forms match anywhere, subjectless forms only at the
//!   start of a clause);
//! * [`other_owner`]: another person the quote makes the doer (`Pat to ship it`, `@sam will ...`, `assigned to Quinn`);
//! * [`decide`]: the decision for ONE record (kind, owner, the block the quote sits in, wording, other owner);
//! * [`coverage`]: owner coverage over ACTION records only (`explicit` / `inferred_author` / `tbd` / `absent`).
//!
//! What is not here: the document walk of `analyse_doc`, the `owner_infer.json` sidecar and `apply_fixes` (they need the chunk
//! session and the passes store: the engine's job). The patterns are the reference's own, generated into `infer_data.rs`, and run on
//! the Python-`re` compatible engine of `tks-dates`.

use crate::fix::same_person;
use crate::infer_data as data;
use serde_json::{Map, Value, json};
use std::sync::OnceLock;
use tks_chunker::correspondence::{Block, author_at};
use tks_core::pyval::truthy;
use tks_dates::pyre::Regex;
use tks_ontology::EntityRegistry;
use tks_textnorm::{collapse_ws, is_py_space};

pub use crate::is_placeholder;

/// `INFER_FLAG`: the `commitments.flags` value / record key of an owner inferred from a block author.
pub const INFER_FLAG: &str = "owner_inferred_author";
/// `INFER_TBD_FLAG`: the flag / record key of an owner that was a placeholder.
pub const INFER_TBD_FLAG: &str = "owner_tbd";
/// `INFER_RULE`.
pub const INFER_RULE: &str = "correspondence_block_author:first_person_commitment";
/// `INFER_BASIS_VERSION`: bumped when a rule changes (stored in the provenance).
pub const INFER_BASIS_VERSION: i64 = 1;
/// `passes_config.INFER_KINDS`.
pub use data::KINDS as INFER_KINDS;
/// `INFER_MIN_BLOCK_CONFIDENCE`.
pub use data::MIN_BLOCK_CONFIDENCE as INFER_MIN_BLOCK_CONFIDENCE;

struct Rx {
    /// `_FIRST + _BARE`, in the order of the reference: `(compiled, the bare form (match group `w`))`
    first: Vec<(Regex, bool)>,
    other: Vec<Regex>,
}

fn rx() -> &'static Rx {
    static CELL: OnceLock<Rx> = OnceLock::new();
    CELL.get_or_init(|| {
        let c = |p: &str, i: bool| Regex::new_py(p, i).unwrap_or_else(|_| Regex::never());
        let mut first: Vec<(Regex, bool)> = data::FIRST_PERSON.iter().map(|p| (c(p, true), false)).collect();
        first.extend(
            data::FIRST_PERSON_BARE
                .iter()
                .map(|p| (c(&format!("{}(?P<w>{p})", data::CLAUSE_BOUNDARY), true), true)),
        );
        Rx {
            first,
            other: data::OTHER_OWNER_PATTERNS.iter().map(|p| c(p, false)).collect(),
        }
    })
}

/// A unit test compiles every pattern: `Regex::never()` would make a broken pattern silent.
#[must_use]
pub fn patterns_compile() -> bool {
    let first = data::FIRST_PERSON.iter().all(|p| Regex::new_py(p, true).is_ok());
    let bare = data::FIRST_PERSON_BARE
        .iter()
        .all(|p| Regex::new_py(&format!("{}(?P<w>{p})", data::CLAUSE_BOUNDARY), true).is_ok());
    first
        && bare
        && data::OTHER_OWNER_PATTERNS
            .iter()
            .all(|p| Regex::new_py(p, false).is_ok())
}

/// The first-person commitment wording found in `quote` (the matched text), or `None`. Subject forms (`I'll`, `I will`,
/// `I'm going to`, `I can take`, `let me ...`) match anywhere; bare forms (`will follow up`, `on it`) only at the start of a clause,
/// so `Dana will follow up` is not a first-person commitment. Pure.
#[must_use]
pub fn first_person(quote: &str) -> Option<String> {
    if quote.trim_matches(is_py_space).is_empty() {
        return None;
    }
    let q: Vec<char> = collapse_ws(quote).chars().collect();
    for (rg, bare) in &rx().first {
        if let Some(m) = rg.search(&q) {
            let hit = if *bare { rg.named(&q, &m, "w") } else { None }
                .or_else(|| m.text(&q, 0))
                .unwrap_or_default();
            return Some(hit.trim_matches([' ', '.', ',', ';', ':', '-']).to_string());
        }
    }
    None
}

/// The name of ANOTHER person the quote makes the doer (`Dana to ship it`, `@sam will ...`, `assigned to Lee`) or `None`. A name that
/// is the author (same person: tokens, or one glossary entity) is not another person; pronouns and sentence openers
/// (`INFER_NAME_STOP`) are not names. Pure apart from the optional glossary lookup.
#[must_use]
pub fn other_owner(quote: &str, author: Option<&str>, reg: Option<&dyn EntityRegistry>) -> Option<String> {
    let q: Vec<char> = collapse_ws(quote).chars().collect();
    for rg in &rx().other {
        for m in rg.find_all(&q) {
            let n = rg.named(&q, &m, "n").unwrap_or_default();
            let n = n.trim_start_matches('@').trim_matches(is_py_space).to_string();
            if n.is_empty()
                || data::NAME_STOP
                    .iter()
                    .any(|s| s.to_lowercase() == n.to_lowercase())
            {
                continue;
            }
            if author.is_some_and(|a| !a.is_empty() && same_person(&n, a, reg)) {
                continue;
            }
            return Some(n);
        }
    }
    None
}

/// `owner and str(owner).strip()` of a JSON value.
fn owner_given(owner: &Value) -> bool {
    truthy(owner)
        && owner
            .as_str()
            .is_none_or(|s| !s.trim_matches(is_py_space).is_empty())
}

/// The inference decision for ONE record: `{"infer": bool, "reason": str, ...}`. `span` is where the quote sits in the document
/// (code points of the newline-normalised text the blocks were found in). `reason` is `inferred` or the first rule that said no: `kind`,
/// `owner_present`, `no_span`, `no_block`, `low_confidence`, `quoted`, `system_author`, `no_author`, `no_wording`, `other_owner`. On
/// `inferred` also `author`, `block_date`, `header`, `style`, `confidence`, `wording`.
#[must_use]
pub fn decide(
    span: Option<(usize, usize)>,
    quote: &str,
    kind: &Value,
    owner: &Value,
    blocks: &[Block],
    reg: Option<&dyn EntityRegistry>,
) -> Value {
    let no = |reason: &str| json!({"infer": false, "reason": reason});
    if !data::KINDS.iter().any(|k| kind.as_str() == Some(k)) {
        return no("kind");
    }
    if owner_given(owner) {
        return no("owner_present");
    }
    let Some((start, end)) = span else {
        return no("no_span");
    };
    let Some(a) = author_at(blocks, start, Some(end)) else {
        return no("no_block");
    };
    if a.quoted {
        return no("quoted");
    }
    if a.author_kind != "person" {
        return no("system_author");
    }
    if a.confidence < INFER_MIN_BLOCK_CONFIDENCE {
        return no("low_confidence");
    }
    let Some(author) = a.author.clone().filter(|s| !s.is_empty()) else {
        return no("no_author");
    };
    let Some(wording) = first_person(quote) else {
        return no("no_wording");
    };
    if other_owner(quote, Some(&author), reg).is_some() {
        return no("other_owner");
    }
    json!({"infer": true, "reason": "inferred", "author": author, "block_date": a.block_date, "header": a.header,
           "style": a.style, "confidence": a.confidence, "wording": wording})
}

/// `explicit` | `inferred_author` | `tbd` | `absent`, for ONE record dict (a reconciled record or a validated one).
#[must_use]
pub fn coverage_class(rec: &Map<String, Value>) -> &'static str {
    let owner = if rec.contains_key("owner") {
        rec.get("owner")
    } else {
        rec.get("owner_surface")
    };
    let null = Value::Null;
    let owner = owner.unwrap_or(&null);
    let placeholder = owner.as_str().is_some_and(is_placeholder);
    if owner_given(owner) && !placeholder {
        return if rec.get(INFER_FLAG).is_some_and(truthy) {
            "inferred_author"
        } else {
            "explicit"
        };
    }
    if rec.get(INFER_TBD_FLAG).is_some_and(truthy) || placeholder {
        "tbd"
    } else {
        "absent"
    }
}

/// `{"action_records", "explicit", "inferred_author", "tbd", "absent"}` over the ACTION kinds only: records of other kinds are not in
/// the denominator (95% of them have no owner by nature).
#[must_use]
pub fn coverage(records: &[Value]) -> Value {
    let (mut n, mut explicit, mut inferred, mut tbd, mut absent) = (0u64, 0u64, 0u64, 0u64, 0u64);
    for r in records.iter().filter_map(Value::as_object) {
        if !data::KINDS
            .iter()
            .any(|k| r.get("kind").and_then(Value::as_str) == Some(k))
        {
            continue;
        }
        n += 1;
        match coverage_class(r) {
            "explicit" => explicit += 1,
            "inferred_author" => inferred += 1,
            "tbd" => tbd += 1,
            _ => absent += 1,
        }
    }
    json!({"action_records": n, "explicit": explicit, "inferred_author": inferred, "tbd": tbd, "absent": absent})
}

// ---------------------------------------------------------------------------------------------
// application of a sidecar
// ---------------------------------------------------------------------------------------------

/// What [`apply_fixes`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ApplyCounts {
    pub inferred: usize,
    pub tbd: usize,
    pub due_anchor: usize,
    /// a record that has an explicit owner now: left alone
    pub owner_present: usize,
    /// no such record any more / unusable entry
    pub unmatched: usize,
}

impl ApplyCounts {
    #[must_use]
    pub fn to_value(self) -> Value {
        json!({"inferred": self.inferred, "tbd": self.tbd, "due_anchor": self.due_anchor,
               "owner_present": self.owner_present, "unmatched": self.unmatched})
    }
}

fn has_text(v: Option<&Value>) -> bool {
    v.is_some_and(|x| truthy(x) && !tks_core::pyval::py_str(x).trim_matches(is_py_space).is_empty())
}

/// `owner_infer.apply_fixes(sess, records, fixes)`: apply the entries of the sidecar to `records` in place; `meta` and `text` are the
/// document (the `due_anchor` entries re-resolve the due phrase against the block date).
///
/// # Errors
/// A truthy `provenance` that is not an object (the reference's `TypeError` of `{**provenance}`).
#[allow(clippy::too_many_lines)] // `apply_fixes` of the reference, statement for statement
pub fn apply_fixes(
    records: &mut [Value],
    fixes: &[Value],
    meta: &Value,
    text: &str,
) -> Result<ApplyCounts, tks_core::Fault> {
    use tks_dates::{parse_date_value, resolve_field};
    let mut counts = ApplyCounts::default();
    if fixes.is_empty() {
        return Ok(counts);
    }
    let mut by_key: std::collections::HashMap<String, Vec<usize>> = std::collections::HashMap::new();
    for (n, r) in records.iter().enumerate() {
        if !crate::fix::unreadable_record(r) {
            by_key.entry(crate::fix::fix_key(r)?).or_default().push(n);
        }
    }
    for f in fixes {
        let kind = f.get("kind").and_then(Value::as_str);
        let key = f.get("key").and_then(Value::as_str);
        let (Some(key), Some(kind @ ("infer" | "tbd" | "due_anchor"))) = (key, kind) else {
            counts.unmatched += 1;
            continue;
        };
        let targets = by_key.get(key).cloned().unwrap_or_default();
        if targets.is_empty() {
            counts.unmatched += 1;
            continue;
        }
        for n in targets {
            let r = &mut records[n];
            match kind {
                "infer" => {
                    if !r
                        .get("kind")
                        .and_then(Value::as_str)
                        .is_some_and(|k| data::KINDS.contains(&k))
                    {
                        counts.unmatched += 1; // the record is not an action any more: nothing is inferred
                        continue;
                    }
                    if has_text(r.get("owner")) {
                        counts.owner_present += 1; // an explicit owner appeared since: never overridden
                        continue;
                    }
                    let owner = f
                        .get("owner")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim_matches(is_py_space).is_empty());
                    let basis = f.get("basis").and_then(Value::as_object);
                    let (Some(owner), Some(basis)) = (owner, basis) else {
                        counts.unmatched += 1;
                        continue;
                    };
                    r["owner"] = json!(owner);
                    r[INFER_FLAG] = json!(true);
                    merge_provenance(r, basis.iter().map(|(k, v)| (k.clone(), v.clone())).collect())?;
                    counts.inferred += 1;
                }
                "tbd" => {
                    let owner_s = r.get("owner").and_then(Value::as_str).map(str::to_string);
                    if owner_s.as_deref().is_some_and(crate::is_placeholder) {
                        r["owner"] = Value::Null;
                    } else if has_text(r.get("owner")) {
                        counts.owner_present += 1;
                        continue;
                    }
                    r[INFER_TBD_FLAG] = json!(true);
                    counts.tbd += 1;
                }
                _ => {
                    let anchor = f.get("due_anchor").and_then(parse_date_value);
                    let raw = r.get("due_raw").and_then(Value::as_str).map(str::to_string);
                    let (Some(anchor), Some(raw)) = (anchor, raw) else {
                        counts.unmatched += 1;
                        continue;
                    };
                    let quote = r
                        .get("quote")
                        .filter(|q| truthy(q))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let (iso, info) = resolve_field(
                        r.get("due").unwrap_or(&Value::Null),
                        &json!(raw),
                        meta,
                        text,
                        &quote,
                        r.get("date_direction").and_then(Value::as_str),
                        &json!(anchor.to_string()),
                    )?;
                    if info.get("basis").and_then(Value::as_str) == Some("relative_to_block") {
                        r["due_anchor"] = json!(anchor.to_string());
                        r["due"] = iso.map_or(Value::Null, |s| json!(s));
                        r["date_direction"] = json!("future");
                        let add: Vec<(String, Value)> = vec![
                            ("due_basis".into(), json!("relative_to_block")),
                            (
                                "due_anchor_header".into(),
                                f.get("header").cloned().unwrap_or(Value::Null),
                            ),
                            ("old_due".into(), f.get("old_due").cloned().unwrap_or(Value::Null)),
                        ];
                        merge_provenance(r, add)?;
                        counts.due_anchor += 1;
                    }
                }
            }
        }
    }
    Ok(counts)
}

/// `r["provenance"] = {**(r.get("provenance") or {}), **add}` (keys of `add` replace; new keys come last).
fn merge_provenance(r: &mut Value, add: Vec<(String, Value)>) -> Result<(), tks_core::Fault> {
    let mut prov: Map<String, Value> = match r.get("provenance") {
        Some(Value::Object(m)) => m.clone(),
        Some(v) if truthy(v) => return Err(tks_core::Fault::invalid_type("provenance is not a mapping")),
        _ => Map::new(),
    };
    for (k, v) in add {
        prov.insert(k, v);
    }
    r["provenance"] = Value::Object(prov);
    Ok(())
}
