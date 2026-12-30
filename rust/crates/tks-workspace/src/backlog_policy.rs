//! `BacklogPolicy` (`tks/workspace.py`): the rules that keep the clarification backlog finite (`tks.backlog`, CB-1..CB-8, GQ-1..GQ-13,
//! RB-2/RB-3). Manifest form `policies.poc.backlog` (any subset of the fields; lists replace the defaults; `confidence` and `weights`
//! merge over the defaults and are kept sorted by key). D31: switches are booleans, list items and `identifier_regex` text, and
//! only `null` or `{}` is an empty section; another type is refused (`invalid_type`).

use serde_json::{Map, Value, json};
use tks_core::CollectBTree;
use tks_core::Fault;

/// The backlog policy (field order = the reference's dataclass order, which is the manifest key order).
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // the reference's switches, one per rule
pub struct BacklogPolicy {
    pub enabled: bool,
    pub concept_max_docs: i64,
    pub typed_name_max_docs: i64,
    pub named_phrase_max_docs: i64,
    pub descriptive_concept: bool,
    pub work_item_concept: bool,
    pub typed_name: bool,
    pub identifier_concept: bool,
    pub form_variant_alias: bool,
    pub near_duplicate_alias: bool,
    pub task_phrase_guard: bool,
    pub owns_min_docs: i64,
    pub head_noun_type: bool,
    pub task_verbs: Vec<String>,
    pub identifier_regex: String,
    pub min_acronym_len: i64,
    pub work_verbs: Vec<String>,
    pub work_nouns: Vec<String>,
    /// `(rule, confidence)`, sorted by rule
    pub confidence: Vec<(String, f64)>,
    /// `(part, weight)` of the payoff, sorted by part
    pub weights: Vec<(String, f64)>,
    pub recent_days: i64,
    pub dormant_days: i64,
    pub daily_review: i64,
    pub query_log: bool,
}

impl Default for BacklogPolicy {
    fn default() -> Self {
        let pairs = |v: &[(&str, f64)]| v.iter().map(|(k, x)| ((*k).to_string(), *x)).collect();
        Self {
            enabled: true,
            concept_max_docs: 1,
            typed_name_max_docs: 2,
            named_phrase_max_docs: 3,
            descriptive_concept: false,
            work_item_concept: false,
            typed_name: false,
            identifier_concept: false,
            form_variant_alias: true,
            near_duplicate_alias: true,
            task_phrase_guard: true,
            owns_min_docs: 1,
            head_noun_type: true,
            task_verbs: Vec::new(),
            identifier_regex: r"^[A-Za-z][A-Za-z0-9]{0,15}-\d{4,}$".into(),
            min_acronym_len: 5,
            work_verbs: Vec::new(),
            work_nouns: Vec::new(),
            confidence: pairs(&[
                ("descriptive_concept", 0.9),
                ("form_variant_alias", 0.9),
                ("identifier_concept", 0.95),
                ("near_duplicate_alias", 0.85),
                ("typed_name", 0.85),
                ("work_item_concept", 0.85),
            ]),
            weights: pairs(&[
                ("closed", 0.5),
                ("fact", 1.0),
                ("fact_alone", 3.0),
                ("owner", 4.0),
                ("query", 5.0),
                ("recent", 2.0),
                ("subject", 1.0),
            ]),
            recent_days: 30,
            dormant_days: 30,
            daily_review: 20,
            query_log: false,
        }
    }
}

const FIELDS: [&str; 24] = [
    "enabled",
    "concept_max_docs",
    "typed_name_max_docs",
    "named_phrase_max_docs",
    "descriptive_concept",
    "work_item_concept",
    "typed_name",
    "identifier_concept",
    "form_variant_alias",
    "near_duplicate_alias",
    "task_phrase_guard",
    "owns_min_docs",
    "head_noun_type",
    "task_verbs",
    "identifier_regex",
    "min_acronym_len",
    "work_verbs",
    "work_nouns",
    "confidence",
    "weights",
    "recent_days",
    "dormant_days",
    "daily_review",
    "query_log",
];

/// D31: a switch is a boolean (`"false"` was on by truthiness); anything else is refused.
fn b(m: &Map<String, Value>, k: &str, d: bool) -> Result<bool, Fault> {
    match m.get(k) {
        None => Ok(d),
        Some(Value::Bool(x)) => Ok(*x),
        Some(_) => Err(Fault::invalid_type(format!("backlog.{k} must be a boolean"))),
    }
}

fn i(m: &Map<String, Value>, k: &str, d: i64) -> Result<i64, Fault> {
    match m.get(k) {
        None => Ok(d),
        Some(v) => v
            .as_i64()
            .ok_or_else(|| Fault::invalid_type(format!("backlog.{k} must be an integer"))),
    }
}

fn list(m: &Map<String, Value>, k: &str, d: &[String]) -> Result<Vec<String>, Fault> {
    match m.get(k) {
        None => Ok(d.to_vec()),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| Fault::invalid_type(format!("backlog.{k} must be a list of text")))
            })
            .collect(),
        Some(_) => Err(Fault::invalid_type(format!("backlog.{k} must be a list"))),
    }
}

fn merged(
    m: &Map<String, Value>,
    field: &str,
    defaults: &[(String, f64)],
) -> Result<Vec<(String, f64)>, Fault> {
    let mut out: std::collections::BTreeMap<String, f64> = defaults.iter().cloned().collect_btree();
    match m.get(field) {
        None => {}
        Some(Value::Object(o)) => {
            for (key, v) in o {
                let x = v
                    .as_f64()
                    .ok_or_else(|| Fault::invalid_type(format!("backlog.{field}.{key} must be a number")))?;
                out.insert(key.clone(), x);
            }
        }
        Some(_) => return Err(Fault::invalid_type(format!("backlog.{field} must be a mapping"))),
    }
    Ok(out.into_iter().collect())
}

impl BacklogPolicy {
    /// `BacklogPolicy.from_dict`.
    pub fn from_value(d: Option<&Value>) -> Result<Self, Fault> {
        let base = Self::default();
        let m = match d {
            None | Some(Value::Null) => return Ok(base),
            Some(Value::Object(m)) => m,
            // D31: `null` and `{}` only are the empty section
            Some(_) => return Err(Fault::invalid_type("backlog must be an object")),
        };
        if let Some(k) = m.keys().find(|k| !FIELDS.contains(&k.as_str())) {
            return Err(Fault::invalid_type(format!(
                "BacklogPolicy.__init__() got an unexpected keyword argument {k:?}"
            )));
        }
        Ok(Self {
            enabled: b(m, "enabled", base.enabled)?,
            concept_max_docs: i(m, "concept_max_docs", base.concept_max_docs)?,
            typed_name_max_docs: i(m, "typed_name_max_docs", base.typed_name_max_docs)?,
            named_phrase_max_docs: i(m, "named_phrase_max_docs", base.named_phrase_max_docs)?,
            descriptive_concept: b(m, "descriptive_concept", base.descriptive_concept)?,
            work_item_concept: b(m, "work_item_concept", base.work_item_concept)?,
            typed_name: b(m, "typed_name", base.typed_name)?,
            identifier_concept: b(m, "identifier_concept", base.identifier_concept)?,
            form_variant_alias: b(m, "form_variant_alias", base.form_variant_alias)?,
            near_duplicate_alias: b(m, "near_duplicate_alias", base.near_duplicate_alias)?,
            task_phrase_guard: b(m, "task_phrase_guard", base.task_phrase_guard)?,
            owns_min_docs: i(m, "owns_min_docs", base.owns_min_docs)?,
            head_noun_type: b(m, "head_noun_type", base.head_noun_type)?,
            task_verbs: list(m, "task_verbs", &base.task_verbs)?,
            identifier_regex: match m.get("identifier_regex") {
                None => base.identifier_regex.clone(),
                Some(Value::String(r)) => r.clone(),
                Some(_) => return Err(Fault::invalid_type("backlog.identifier_regex must be text")),
            },
            min_acronym_len: i(m, "min_acronym_len", base.min_acronym_len)?,
            work_verbs: list(m, "work_verbs", &base.work_verbs)?,
            work_nouns: list(m, "work_nouns", &base.work_nouns)?,
            confidence: merged(m, "confidence", &base.confidence)?,
            weights: merged(m, "weights", &base.weights)?,
            recent_days: i(m, "recent_days", base.recent_days)?,
            dormant_days: i(m, "dormant_days", base.dormant_days)?,
            daily_review: i(m, "daily_review", base.daily_review)?,
            query_log: b(m, "query_log", base.query_log)?,
        })
    }

    /// `BacklogPolicy.to_dict` (the manifest form).
    #[must_use]
    pub fn to_value(&self) -> Value {
        let map = |v: &[(String, f64)]| -> Map<String, Value> {
            v.iter().map(|(k, x)| (k.clone(), json!(x))).collect()
        };
        json!({
            "enabled": self.enabled, "concept_max_docs": self.concept_max_docs, "typed_name_max_docs": self.typed_name_max_docs,
            "named_phrase_max_docs": self.named_phrase_max_docs, "descriptive_concept": self.descriptive_concept,
            "work_item_concept": self.work_item_concept, "typed_name": self.typed_name, "identifier_concept": self.identifier_concept,
            "form_variant_alias": self.form_variant_alias, "near_duplicate_alias": self.near_duplicate_alias,
            "task_phrase_guard": self.task_phrase_guard, "owns_min_docs": self.owns_min_docs, "head_noun_type": self.head_noun_type,
            "task_verbs": self.task_verbs, "identifier_regex": self.identifier_regex, "min_acronym_len": self.min_acronym_len,
            "work_verbs": self.work_verbs, "work_nouns": self.work_nouns, "confidence": map(&self.confidence),
            "weights": map(&self.weights), "recent_days": self.recent_days, "dormant_days": self.dormant_days,
            "daily_review": self.daily_review, "query_log": self.query_log,
        })
    }

    /// `dict(self.weights).get(k, default)`.
    #[must_use]
    pub fn weight(&self, k: &str, default: f64) -> f64 {
        self.weights
            .iter()
            .find(|(x, _)| x == k)
            .map_or(default, |(_, w)| *w)
    }

    /// `dict(self.confidence).get(rule)`.
    #[must_use]
    pub fn confidence_of(&self, rule: &str) -> Option<f64> {
        self.confidence.iter().find(|(x, _)| x == rule).map(|(_, c)| *c)
    }
}
