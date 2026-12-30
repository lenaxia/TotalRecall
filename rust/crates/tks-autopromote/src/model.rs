//! The data of an auto-promotion run: evidence rows, the result of evaluating one group, the run report and its options.
//!
//! The reference passes plain dicts; here every key the code reads is a typed field. A key the reference leaves out of a row
//! (`origin`, `ext_ref`, ...) is `None` / `false` / `src: None`.

use serde_json::{Map, Value};
use std::path::Path;

use crate::pure::{CONF, EXPANSION_FORMS, GLOSSARY_FORMS, SOURCE_STRENGTH};
pub use crate::pure::{HELD_REASON, SOURCE_UNVERIFIED_CAP};

// `CONF`: the constants of the confidence model (role X's table).
pub const INCONSISTENT: f64 = CONF.inconsistent;
pub const TYPE_MISMATCH: f64 = CONF.type_mismatch;
pub const BONUS_PER_DOC: f64 = CONF.bonus_per_doc;
pub const BONUS_CAP: f64 = CONF.bonus_cap;
pub const MATCH_BASE: f64 = CONF.match_base;
pub const MATCH_WEIGHT: f64 = CONF.match_weight;
pub const CONTRADICTED_CAP: f64 = CONF.contradicted_cap;

/// Strength of a unique in-scope match by how it matched (`SOURCE_STRENGTH`).
#[must_use]
pub fn source_strength(tier: &str) -> Option<f64> {
    SOURCE_STRENGTH.iter().find(|(k, _)| *k == tier).map(|(_, v)| *v)
}

/// `GLOSSARY_FORMS`.
#[must_use]
pub fn is_glossary_form(form: Option<&str>) -> bool {
    form.is_some_and(|f| GLOSSARY_FORMS.contains(&f))
}

/// `EXPANSION_FORMS`.
#[must_use]
pub fn is_expansion_form(form: &str) -> bool {
    EXPANSION_FORMS.contains(&form)
}

/// What only a row from a lookup source has (`origin == "source"`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SrcInfo {
    pub source: String,
    pub trust: String,
    pub url: Option<String>,
    pub as_of: Option<String>,
    pub unverified: bool,
    pub cited: bool,
    pub source_conflict: Option<String>,
    pub person: bool,
    pub ext_id: Option<String>,
    pub ext_ref: Option<Value>,
    pub match_tier: Option<String>,
    /// The glossary Person this source member already is (a hint target of score 1.0).
    pub entity_hint: Option<String>,
}

/// One evidence row (scanner hit, `term_evidence` row, or lookup-source row).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ev {
    pub term: String,
    pub term_norm: String,
    pub expansion: Option<String>,
    pub definition: Option<String>,
    pub pattern: String,
    pub strength: f64,
    pub start: Option<i64>,
    pub end: Option<i64>,
    pub quote: String,
    pub doc: String,
    pub kind_guess: Option<String>,
    pub consistent: Option<bool>,
    pub fidelity: Option<String>,
    pub reverse: bool,
    /// `form` of a `term_evidence` row, `glossary` of an authoritative cited source row.
    pub form: Option<String>,
    pub src: Option<SrcInfo>,
}

impl Ev {
    /// `e.get("origin") == "source"`.
    #[must_use]
    pub fn is_source(&self) -> bool {
        self.src.is_some()
    }

    /// The expansion when truthy (Python `if e["expansion"]`).
    #[must_use]
    pub fn exp(&self) -> Option<&str> {
        self.expansion.as_deref().filter(|s| !s.is_empty())
    }

    #[must_use]
    pub fn kind(&self) -> Option<&str> {
        self.kind_guess.as_deref().filter(|s| !s.is_empty())
    }

    #[must_use]
    pub fn source_name(&self) -> &str {
        self.src.as_ref().map_or("", |s| s.source.as_str())
    }

    #[must_use]
    pub fn trust(&self) -> &str {
        self.src.as_ref().map_or("", |s| s.trust.as_str())
    }

    #[must_use]
    pub fn unverified(&self) -> bool {
        self.src.as_ref().is_some_and(|s| s.unverified)
    }
}

/// The result of `evaluate_group` (`status`: `promote` | `below` | `contradicted` | `blocked` | `held`), later completed by `run`.
#[derive(Debug, Clone, PartialEq)]
pub struct Res {
    pub status: String,
    pub reason: String,
    pub confidence: f64,
    /// `_brief` rows (JSON objects).
    pub evidence: Vec<Value>,
    /// `alias` | `new`
    pub action: Option<String>,
    pub entity_id: Option<String>,
    pub rule: Map<String, Value>,
    pub etype: Option<String>,
    pub name: Option<String>,
    pub expansion: Option<String>,
    pub definition: Option<String>,
    pub sources: Option<Vec<String>>,
    pub external: Vec<Value>,
    pub slug: Option<String>,
    pub unverified: Option<Vec<Value>>,
    pub held: Option<String>,
    pub held_sources: Vec<String>,
    pub held_trust: Vec<String>,
    /// `run` sets these.
    pub surface: String,
    pub group: Vec<String>,
    pub applied: Option<bool>,
}

impl Default for Res {
    fn default() -> Self {
        Self {
            status: "below".into(),
            reason: String::new(),
            confidence: 0.0,
            evidence: Vec::new(),
            action: None,
            entity_id: None,
            rule: Map::new(),
            etype: None,
            name: None,
            expansion: None,
            definition: None,
            sources: None,
            external: Vec::new(),
            slug: None,
            unverified: None,
            held: None,
            held_sources: Vec::new(),
            held_trust: Vec::new(),
            surface: String::new(),
            group: Vec::new(),
            applied: None,
        }
    }
}

/// A decision `run` applied: the candidate plus what `decide` returned.
#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    pub res: Res,
    pub decision_id: String,
    pub audit_id: String,
    pub promoted: i64,
    pub owners: i64,
    /// The entity the decision bound to (overrides `res.entity_id`, which is `None` for a new entity).
    pub entity_id: String,
}

/// The report of `run`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    pub candidates: Vec<Res>,
    pub applied: Vec<Applied>,
    pub flagged: Vec<Res>,
    pub skipped: Vec<(String, String)>,
    pub evaluated: Vec<String>,
    pub dry_run: bool,
    pub reevaluated: Vec<(String, String)>,
    pub held: Vec<Res>,
    pub scanned_docs: Vec<String>,
    pub changed_docs: Vec<String>,
}

/// One document given to `run`: its text and its manifest metadata (`type`, `date`, `file`, `flags`).
#[derive(Debug, Clone, PartialEq)]
pub struct DocEntry {
    pub text: String,
    pub meta: Value,
}

impl DocEntry {
    /// `meta.get("type")`.
    #[must_use]
    pub fn doc_type(&self) -> Option<String> {
        self.meta.get("type").and_then(Value::as_str).map(str::to_string)
    }
}

/// `{doc_id: (text, meta)}` in the order given.
pub type Docs = Vec<(String, DocEntry)>;

/// The thresholds of one run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cfg {
    pub alias_threshold: f64,
    pub new_threshold: f64,
    pub min_docs_new: i64,
}

/// The keyword arguments of `run`.
#[derive(Debug, Clone, Default)]
pub struct RunOpts<'a> {
    pub docs: Docs,
    pub only_docs: Option<Vec<String>>,
    pub dry_run: bool,
    pub alias_threshold: Option<f64>,
    pub new_threshold: Option<f64>,
    pub min_confidence: Option<f64>,
    pub full: bool,
    /// Registry log directory; `None` = the workspace's corpus directory.
    pub log_dir: Option<&'a Path>,
    pub quiet: bool,
}

/// An error the reference would have raised as an exception inside `run` / `evaluate_group` (a store failure, or the
/// `KeyError` of an entity the index does not know).
pub type Result<T> = std::result::Result<T, tks_core::Error>;

pub(crate) fn internal(msg: impl Into<String>) -> tks_core::Error {
    tks_core::Error::new(tks_core::ErrorCode::Internal, msg)
}
