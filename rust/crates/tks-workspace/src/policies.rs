//! `WorkspacePolicies` (spec `WorkspacePolicies.json` plus the proof-of-concept additions of `tks/workspace.py`).
//!
//! The first six fields follow the spec; `derive` and `leases` are POC additions that the environment switches `TKS_DERIVE` and
//! `TKS_LEASES` set. The lookup-source keys `sources`, `poc.sources_auto` and `poc.sources_auto_max` are read and ignored since
//! sources-prune (SP-3: the lookup sources are gone); the manifest form keeps writing their constant values (`[]`, `true`, `null`)
//! so manifests and fingerprints stay byte-identical. Unknown top-level keys of a manifest are ignored
//! (a newer file stays readable); an unknown key inside `auto_promotion` or `lease` is a `TypeError` of the reference
//! (`invalid_type` here), a bad `agent_answers` or `leases` value a `ValueError` (`invalid_value`).

use serde_json::{Map, Value, json};
use tks_core::Fault;

#[derive(Debug, Clone, PartialEq)]
pub struct PrivacyPolicy {
    pub blocked_flags: Vec<String>,
    pub max_context_chars: i64,
    pub keep_text: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AutoPromotionPolicy {
    /// `TKS_AUTO=0` switches it off
    pub enabled: bool,
    pub min_confidence_alias: f64,
    pub min_confidence_entity: f64,
    pub min_agreeing_documents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeasePolicy {
    pub default_seconds: i64,
    pub max_attempts: i64,
    pub independent_review: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetentionPolicy {
    pub keep_responses_days: i64,
    /// replay window of idempotency keys
    pub idempotency_days: i64,
}

#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // independent switches of the manifest, one per feature (G1P-1, WX-5)
pub struct WorkspacePolicies {
    pub privacy: PrivacyPolicy,
    pub auto_promotion: AutoPromotionPolicy,
    /// `queue_for_human` | `allow` | `deny`
    pub agent_answers: String,
    pub lease: LeasePolicy,
    pub retention: RetentionPolicy,
    /// `TKS_DERIVE=0`: reconcile does not derive facts
    pub derive: bool,
    /// `off` | `on`
    pub leases: String,
    /// the entity id of the person the workspace belongs to (its reader; `tks.addressee`); env `TKS_OWNER`
    pub owner: Option<String>,
    /// roles the owner holds (`manager`, `team lead`): an ask of that role is the reader's (CF-5)
    pub owner_roles: Vec<String>,
    /// `tks.backlog` (manifest `poc.backlog`)
    pub backlog: crate::BacklogPolicy,
    /// `PassConfig` overrides (manifest `poc.passes`), sorted `(name, int)` pairs
    pub passes: Vec<(String, i64)>,
    /// derive rule set (manifest `poc.derive_rule_version`; `None` = the built-in one)
    pub derive_rule_version: Option<i64>,
    /// PG-1: `extract promote` holds a fact that fails a fresh-confirmation check (`tks.promote_gate`)
    pub promote_gate: bool,
    /// G1P-1: `tks_recall` adds the person / topic block to page 1 (`policies.recall.relational_block`, default off)
    pub relational_block: bool,
    /// ns1-guard NS-5: `tks_recall` shows a blocked row's newer states from other documents (NS-1..NS-4; `policies.recall.newer_state`,
    /// default on)
    pub newer_state: bool,
    /// WX-5: `passes threadrows` adds the `status_line` rows (`policies.threads.status_lines`, default off)
    pub status_lines: bool,
}

impl Default for WorkspacePolicies {
    fn default() -> Self {
        Self {
            privacy: PrivacyPolicy {
                blocked_flags: vec!["possible_hr".into()],
                max_context_chars: 500,
                keep_text: true,
            },
            auto_promotion: AutoPromotionPolicy {
                enabled: true,
                min_confidence_alias: 0.85,
                min_confidence_entity: 0.90,
                min_agreeing_documents: 2,
            },
            agent_answers: "queue_for_human".into(),
            lease: LeasePolicy {
                default_seconds: 1800,
                max_attempts: 3,
                independent_review: true,
            },
            retention: RetentionPolicy {
                keep_responses_days: 90,
                idempotency_days: 7,
            },
            derive: true,
            leases: "off".into(),
            owner: None,
            owner_roles: Vec::new(),
            backlog: crate::BacklogPolicy::default(),
            passes: Vec::new(),
            derive_rule_version: None,
            promote_gate: true,
            relational_block: false,
            newer_state: true,
            status_lines: false,
        }
    }
}

fn obj_of<'a>(v: Option<&'a Value>, what: &str) -> Result<Option<&'a Map<String, Value>>, Fault> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(m)) => Ok(if m.is_empty() { None } else { Some(m) }),
        Some(other) if !tks_core::pyval::truthy(other) => Ok(None),
        Some(_) => Err(Fault::invalid_type(format!("{what} must be an object"))),
    }
}

fn int_of(m: &Map<String, Value>, k: &str, default: i64) -> Result<i64, Fault> {
    match m.get(k) {
        None => Ok(default),
        Some(v) => v
            .as_i64()
            .ok_or_else(|| Fault::invalid_type(format!("{k} must be an integer"))),
    }
}

fn bool_of(m: &Map<String, Value>, k: &str, default: bool) -> Result<bool, Fault> {
    match m.get(k) {
        None => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(Fault::invalid_type(format!("{k} must be a boolean"))),
    }
}

fn num_of(m: &Map<String, Value>, k: &str, default: f64) -> Result<f64, Fault> {
    match m.get(k) {
        None => Ok(default),
        Some(v) => v
            .as_f64()
            .ok_or_else(|| Fault::invalid_type(format!("{k} must be a number"))),
    }
}

fn reject_unknown(m: &Map<String, Value>, allowed: &[&str], what: &str) -> Result<(), Fault> {
    for k in m.keys() {
        if !allowed.contains(&k.as_str()) {
            return Err(Fault::invalid_type(format!(
                "{what}() got an unexpected keyword argument {k:?}"
            )));
        }
    }
    Ok(())
}

impl WorkspacePolicies {
    /// Construct with the reference's validation of `agent_answers` and `leases` (`ValueError`).
    pub fn validated(self) -> Result<Self, Fault> {
        if !["queue_for_human", "allow", "deny"].contains(&self.agent_answers.as_str()) {
            return Err(Fault::invalid_value(format!(
                "agent_answers must be queue_for_human|allow|deny, not {:?}",
                self.agent_answers
            )));
        }
        if !["off", "on"].contains(&self.leases.as_str()) {
            return Err(Fault::invalid_value(format!(
                "leases must be off|on, not {:?}",
                self.leases
            )));
        }
        Ok(self)
    }

    /// The manifest form (`to_dict`).
    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut v = json!({
            "privacy": {"blocked_flags": self.privacy.blocked_flags, "max_context_chars": self.privacy.max_context_chars,
                        "keep_text": self.privacy.keep_text},
            "auto_promotion": {"enabled": self.auto_promotion.enabled,
                               "min_confidence_alias": self.auto_promotion.min_confidence_alias,
                               "min_confidence_entity": self.auto_promotion.min_confidence_entity,
                               "min_agreeing_documents": self.auto_promotion.min_agreeing_documents},
            "agent_answers": self.agent_answers,
            "lease": {"default_seconds": self.lease.default_seconds, "max_attempts": self.lease.max_attempts,
                      "independent_review": self.lease.independent_review},
            "retention": {"keep_responses_days": self.retention.keep_responses_days},
            "sources": [],
            "poc": self.poc_value(),
        });
        // G1P-1: only an enabled switch is written, so a manifest without it reads and writes back unchanged
        if self.relational_block {
            v["recall"] = json!({"relational_block": true});
        }
        // NS-5: only a switch turned off is written (default on)
        if !self.newer_state {
            v["recall"]["newer_state"] = json!(false);
        }
        // WX-5: the same for the status lines of `passes threadrows`
        if self.status_lines {
            v["threads"] = json!({"status_lines": true});
        }
        v
    }

    fn poc_value(&self) -> Value {
        let mut poc = Map::new();
        poc.insert("derive".into(), json!(self.derive));
        // SP-3: the lookup-source keys are ignored on read; their constant values keep the manifest form byte-identical
        poc.insert("sources_auto".into(), json!(true));
        poc.insert("sources_auto_max".into(), Value::Null);
        poc.insert("leases".into(), json!(self.leases));
        poc.insert("idempotency_days".into(), json!(self.retention.idempotency_days));
        if let Some(o) = self.owner.as_ref().filter(|o| !o.is_empty()) {
            poc.insert("owner".into(), json!(o));
        }
        if !self.owner_roles.is_empty() {
            poc.insert("owner_roles".into(), json!(self.owner_roles));
        }
        if self.backlog != crate::BacklogPolicy::default() {
            poc.insert("backlog".into(), self.backlog.to_value());
        }
        if !self.passes.is_empty() {
            let m: Map<String, Value> = self.passes.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
            poc.insert("passes".into(), Value::Object(m));
        }
        if let Some(v) = self.derive_rule_version {
            poc.insert("derive_rule_version".into(), json!(v));
        }
        if !self.promote_gate {
            poc.insert("promote_gate".into(), json!(false));
        }
        Value::Object(poc)
    }

    /// `from_dict`: missing keys take the defaults, unknown top-level keys are ignored.
    #[allow(clippy::too_many_lines)] // one field after another, as the reference's from_dict
    pub fn from_value(d: Option<&Value>) -> Result<Self, Fault> {
        let base = Self::default();
        let top = match d {
            None | Some(Value::Null) => None,
            Some(Value::Object(m)) => Some(m),
            Some(other) if !tks_core::pyval::truthy(other) => None,
            Some(_) => return Err(Fault::invalid_type("policies must be an object")),
        };
        let empty = Map::new();
        let top = top.unwrap_or(&empty);
        let poc = obj_of(top.get("poc"), "poc")?.unwrap_or(&empty);
        let pv = obj_of(top.get("privacy"), "privacy")?.unwrap_or(&empty);
        let ap = obj_of(top.get("auto_promotion"), "auto_promotion")?.unwrap_or(&empty);
        let ls = obj_of(top.get("lease"), "lease")?.unwrap_or(&empty);
        let rt = obj_of(top.get("retention"), "retention")?.unwrap_or(&empty);
        reject_unknown(
            ap,
            &[
                "enabled",
                "min_confidence_alias",
                "min_confidence_entity",
                "min_agreeing_documents",
            ],
            "AutoPromotionPolicy",
        )?;
        reject_unknown(
            ls,
            &["default_seconds", "max_attempts", "independent_review"],
            "LeasePolicy",
        )?;
        let blocked_flags = match pv.get("blocked_flags") {
            None => base.privacy.blocked_flags.clone(),
            Some(Value::Array(a)) => a
                .iter()
                .map(|x| {
                    x.as_str()
                        .map(str::to_string)
                        .ok_or_else(|| Fault::invalid_type("blocked_flags must be text"))
                })
                .collect::<Result<_, _>>()?,
            Some(_) => return Err(Fault::invalid_type("blocked_flags must be a list")),
        };
        let str_of = |m: &Map<String, Value>, k: &str, default: &str| -> Result<String, Fault> {
            match m.get(k) {
                None => Ok(default.to_string()),
                Some(Value::String(s)) => Ok(s.clone()),
                Some(_) => Err(Fault::invalid_value(format!("{k} must be text"))),
            }
        };
        Self {
            privacy: PrivacyPolicy {
                blocked_flags,
                max_context_chars: int_of(pv, "max_context_chars", base.privacy.max_context_chars)?,
                keep_text: bool_of(pv, "keep_text", base.privacy.keep_text)?,
            },
            auto_promotion: AutoPromotionPolicy {
                enabled: bool_of(ap, "enabled", base.auto_promotion.enabled)?,
                min_confidence_alias: num_of(
                    ap,
                    "min_confidence_alias",
                    base.auto_promotion.min_confidence_alias,
                )?,
                min_confidence_entity: num_of(
                    ap,
                    "min_confidence_entity",
                    base.auto_promotion.min_confidence_entity,
                )?,
                min_agreeing_documents: int_of(
                    ap,
                    "min_agreeing_documents",
                    base.auto_promotion.min_agreeing_documents,
                )?,
            },
            agent_answers: str_of(top, "agent_answers", &base.agent_answers)?,
            lease: LeasePolicy {
                default_seconds: int_of(ls, "default_seconds", base.lease.default_seconds)?,
                max_attempts: int_of(ls, "max_attempts", base.lease.max_attempts)?,
                independent_review: bool_of(ls, "independent_review", base.lease.independent_review)?,
            },
            retention: RetentionPolicy {
                keep_responses_days: int_of(rt, "keep_responses_days", base.retention.keep_responses_days)?,
                idempotency_days: int_of(poc, "idempotency_days", base.retention.idempotency_days)?,
            },
            derive: bool_of(poc, "derive", base.derive)?,
            leases: str_of(poc, "leases", &base.leases)?,
            owner: poc
                .get("owner")
                .filter(|v| tks_core::pyval::truthy(v))
                .map(tks_core::pyval::py_str),
            owner_roles: poc
                .get("owner_roles")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(tks_core::pyval::py_str)
                .collect(),
            backlog: crate::BacklogPolicy::from_value(poc.get("backlog"))?,
            passes: passes_of(poc.get("passes"))?,
            derive_rule_version: match poc.get("derive_rule_version") {
                None | Some(Value::Null) => None,
                Some(v) if v.is_boolean() || v.as_i64().is_none() => {
                    return Err(Fault::invalid_value(format!(
                        "derive_rule_version must be an integer, not {}",
                        tks_core::pyval::py_repr(v)
                    )));
                }
                Some(v) => v.as_i64(),
            },
            promote_gate: poc.get("promote_gate").is_none_or(tks_core::pyval::truthy),
            relational_block: bool_of(
                obj_of(top.get("recall"), "recall")?.unwrap_or(&empty),
                "relational_block",
                false,
            )?,
            newer_state: bool_of(
                obj_of(top.get("recall"), "recall")?.unwrap_or(&empty),
                "newer_state",
                true,
            )?,
            status_lines: bool_of(
                obj_of(top.get("threads"), "threads")?.unwrap_or(&empty),
                "status_lines",
                false,
            )?,
        }
        .validated()
    }
}

/// The field names of `tks.passes_config.PassConfig` (`PassConfig.names()`): what `poc.passes` and `TKS_PASSES_<NAME>` may set.
/// tks-tasks owns `PassConfig`; this crate cannot depend on it, so the list is pinned here (a tks-tasks test should compare the two).
pub const PASS_CONFIG_NAMES: [&str; 27] = [
    "chunk_target",
    "chunk_hard_max",
    "table_row_group",
    "overlap_max_chars",
    "min_chunk",
    "min_adopted_piece",
    "lead_in_max",
    "pass1_fulltext_max",
    "pass1_head_chars",
    "pass1_tail_chars",
    "pass1_sample_budget",
    "rolling_terms_cap",
    "rolling_records_cap",
    "rolling_records_chars",
    "entity_lines_cap",
    "prompt_budget_chars",
    "meta_text_max",
    "compact",
    "compact_budget_chars",
    "compact_terms_cap",
    "compact_records_cap",
    "compact_records_chars",
    "compact_entity_cap",
    "compact_notes_max",
    "relations",
    "recategorize_revisions",
    "review",
];

fn bad_passes() -> Fault {
    Fault::invalid_value("passes must map PassConfig field names to integers")
}

/// `int(v)` of a JSON value: an integer, or text that parses as one.
fn py_int(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(_) => None,
        Value::String(s) => s.trim().parse().ok(),
        other => other.as_i64(),
    }
}

/// Sorted pairs, every name a `PassConfig` field (`WorkspacePolicies.__post_init__`).
pub fn check_passes(mut pairs: Vec<(String, i64)>) -> Result<Vec<(String, i64)>, Fault> {
    pairs.sort();
    let bad: Vec<String> = pairs
        .iter()
        .map(|(k, _)| k.as_str())
        .filter(|k| !PASS_CONFIG_NAMES.contains(k))
        .map(tks_core::pyval::py_repr_str)
        .collect();
    if !bad.is_empty() {
        return Err(Fault::invalid_value(format!(
            "passes: unknown PassConfig field(s) [{}]",
            bad.join(", ")
        )));
    }
    Ok(pairs)
}

/// `TKS_PASSES_<NAME>` for every `PassConfig` field (the environment workspace only).
pub fn passes_from_env<'a>(get: impl Fn(&str) -> Option<&'a str>) -> Result<Vec<(String, i64)>, Fault> {
    let mut out = Vec::new();
    for n in PASS_CONFIG_NAMES {
        if let Some(v) = get(&format!("TKS_PASSES_{}", n.to_uppercase()))
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            out.push((n.to_string(), v.parse().map_err(|_| bad_passes())?));
        }
    }
    check_passes(out)
}

/// `poc.passes`: a mapping of `PassConfig` field names to integers, kept as sorted pairs.
fn passes_of(v: Option<&Value>) -> Result<Vec<(String, i64)>, Fault> {
    let pairs: Vec<(String, i64)> = match v {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Object(m)) => m
            .iter()
            .map(|(k, x)| py_int(x).map(|n| (k.clone(), n)).ok_or_else(bad_passes))
            .collect::<Result<_, _>>()?,
        Some(x) if !tks_core::pyval::truthy(x) => return Ok(Vec::new()),
        Some(_) => return Err(bad_passes()),
    };
    check_passes(pairs)
}
