//! `tks/passes_config.py`: the constants of the multi-pass pipeline that the work-item protocol needs (chunking sizes, the
//! enumerations of pass 1 and of terms, the coverage tolerances of the independent pass 3) and `PassConfig`.

use serde_json::{Map, Value};
use tks_chunker::ChunkConfig;

pub const CATEGORY_TYPES: [&str; 10] = [
    "meeting_notes",
    "email_thread",
    "ticket",
    "design_doc",
    "plan_or_schedule",
    "status_report",
    "chat",
    "contract",
    "log_or_alert",
    "other",
];
pub const ITEM_KINDS: [&str; 10] = [
    "actions",
    "decisions",
    "blockers",
    "milestones",
    "events",
    "risks",
    "ownership",
    "dependencies",
    "status_changes",
    "dates",
];
pub const DEFINITION_FORMS: [&str; 2] = ["explicit", "inferred"];
pub const TERM_KINDS: [&str; 8] = [
    "person",
    "team",
    "service",
    "project",
    "concept",
    "place",
    "date_term",
    "unknown",
];

/// Independent pass 3: a reported `paragraphs_checked` may differ from the real count by this share ...
pub const PASS3_PARAGRAPH_TOLERANCE: f64 = 0.25;
/// ... and by at least this many paragraphs.
pub const PASS3_PARAGRAPH_MIN_SLACK: i64 = 1;
/// Table rows: the share of rows that may be missing from `rows_checked`.
pub const PASS3_ROW_TOLERANCE: f64 = 0.0;
/// Characters per token of the reference's size estimates.
pub const CHARS_PER_TOKEN: f64 = 3.7;

/// `int(len(prompt) / CHARS_PER_TOKEN)`.
#[must_use]
#[allow(clippy::cast_possible_truncation)] // a prompt is far below 2^53 characters
pub fn estimated_tokens(chars: usize) -> i64 {
    (f64::from(u32::try_from(chars).unwrap_or(u32::MAX)) / CHARS_PER_TOKEN).trunc() as i64
}

/// `PassConfig`: every size of the pipeline (characters). The reference reads `TKS_PASSES_<NAME>` overrides; a library here
/// takes the values as arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassConfig {
    pub chunk_target: i64,
    pub chunk_hard_max: i64,
    pub table_row_group: i64,
    pub overlap_max_chars: i64,
    pub min_chunk: i64,
    pub min_adopted_piece: i64,
    pub lead_in_max: i64,
    pub pass1_fulltext_max: i64,
    pub pass1_head_chars: i64,
    pub pass1_tail_chars: i64,
    pub pass1_sample_budget: i64,
    pub rolling_terms_cap: i64,
    pub rolling_records_cap: i64,
    pub rolling_records_chars: i64,
    pub entity_lines_cap: i64,
    pub prompt_budget_chars: i64,
    pub meta_text_max: i64,
    pub compact: i64,
    pub compact_budget_chars: i64,
    pub compact_terms_cap: i64,
    pub compact_records_cap: i64,
    pub compact_records_chars: i64,
    pub compact_entity_cap: i64,
    pub compact_notes_max: i64,
    /// relations step: 0 off (the default since XF-3) | 1 on for new documents | 2 on for every document (policy `passes.relations`)
    pub relations: i64,
    /// 1: a revision with a new or changed chunk asks the first reader again (XF-6)
    pub recategorize_revisions: i64,
    /// 1: the independent review step (pass 3) per chunk; 0 (default, XF-7): no review step
    pub review: i64,
    /// The fields set explicitly through [`PassConfig::with_overrides`] (CLI flags, `[passes]` of a config file): they beat the
    /// workspace policy in [`PassConfig::with_policy`] even when their value equals the default, as the keyword arguments of the
    /// reference's `PassConfig.of(policy, **overrides)` do.
    pub explicit: std::collections::BTreeSet<&'static str>,
}

impl Default for PassConfig {
    fn default() -> Self {
        Self {
            chunk_target: 3000,
            chunk_hard_max: 6000,
            table_row_group: 25,
            overlap_max_chars: 800,
            min_chunk: 600,
            min_adopted_piece: 300,
            lead_in_max: 400,
            pass1_fulltext_max: 12000,
            pass1_head_chars: 2500,
            pass1_tail_chars: 1500,
            pass1_sample_budget: 12000,
            rolling_terms_cap: 40,
            rolling_records_cap: 60,
            rolling_records_chars: 5000,
            entity_lines_cap: 60,
            prompt_budget_chars: 30000,
            meta_text_max: 600,
            compact: 0,
            compact_budget_chars: 4500,
            compact_terms_cap: 20,
            compact_records_cap: 25,
            compact_records_chars: 1800,
            compact_entity_cap: 15,
            compact_notes_max: 500,
            relations: 0,
            recategorize_revisions: 1,
            review: 0,
            explicit: std::collections::BTreeSet::new(),
        }
    }
}

fn us(n: i64) -> usize {
    usize::try_from(n.max(0)).unwrap_or(0)
}

impl PassConfig {
    /// The fields of `asdict()` in declaration order.
    #[must_use]
    pub fn fields(&self) -> Vec<(&'static str, i64)> {
        vec![
            ("chunk_target", self.chunk_target),
            ("chunk_hard_max", self.chunk_hard_max),
            ("table_row_group", self.table_row_group),
            ("overlap_max_chars", self.overlap_max_chars),
            ("min_chunk", self.min_chunk),
            ("min_adopted_piece", self.min_adopted_piece),
            ("lead_in_max", self.lead_in_max),
            ("pass1_fulltext_max", self.pass1_fulltext_max),
            ("pass1_head_chars", self.pass1_head_chars),
            ("pass1_tail_chars", self.pass1_tail_chars),
            ("pass1_sample_budget", self.pass1_sample_budget),
            ("rolling_terms_cap", self.rolling_terms_cap),
            ("rolling_records_cap", self.rolling_records_cap),
            ("rolling_records_chars", self.rolling_records_chars),
            ("entity_lines_cap", self.entity_lines_cap),
            ("prompt_budget_chars", self.prompt_budget_chars),
            ("meta_text_max", self.meta_text_max),
            ("compact", self.compact),
            ("compact_budget_chars", self.compact_budget_chars),
            ("compact_terms_cap", self.compact_terms_cap),
            ("compact_records_cap", self.compact_records_cap),
            ("compact_records_chars", self.compact_records_chars),
            ("compact_entity_cap", self.compact_entity_cap),
            ("compact_notes_max", self.compact_notes_max),
            ("relations", self.relations),
            ("recategorize_revisions", self.recategorize_revisions),
            ("review", self.review),
        ]
    }

    /// `PassConfig.asdict()` (the keys are written to `chunks.json` as `config`).
    #[must_use]
    pub fn asdict(&self) -> Value {
        Value::Object(
            self.fields()
                .into_iter()
                .map(|(k, v)| (k.to_string(), Value::from(v)))
                .collect::<Map<_, _>>(),
        )
    }

    /// A config with the named fields replaced (`{"chunk_target": 500, ...}`); unknown names and non-integers are ignored.
    #[must_use]
    pub fn with_overrides(mut self, o: &Value) -> Self {
        let get = |k: &str| o.get(k).and_then(Value::as_i64);
        macro_rules! set {
            ($($f:ident),+) => { $(if let Some(v) = get(stringify!($f)) { self.$f = v; self.explicit.insert(stringify!($f)); })+ };
        }
        set!(
            chunk_target,
            chunk_hard_max,
            table_row_group,
            overlap_max_chars,
            min_chunk,
            min_adopted_piece,
            lead_in_max,
            pass1_fulltext_max,
            pass1_head_chars,
            pass1_tail_chars,
            pass1_sample_budget,
            rolling_terms_cap,
            rolling_records_cap,
            rolling_records_chars,
            entity_lines_cap,
            prompt_budget_chars,
            meta_text_max,
            compact,
            compact_budget_chars,
            compact_terms_cap,
            compact_records_cap,
            compact_records_chars,
            compact_entity_cap,
            compact_notes_max,
            relations,
            recategorize_revisions,
            review
        );
        self
    }

    /// `PassConfig.of(policy, **overrides)`: the defaults, then the workspace policy `passes` ((name, value) pairs), then `overrides`
    /// (CLI flags; an absent key = not given).
    #[must_use]
    pub fn of(policy: &[(String, i64)], overrides: &Value) -> Self {
        let pol: Map<String, Value> = policy.iter().map(|(k, v)| (k.clone(), Value::from(*v))).collect();
        let mut base = Self::default().with_overrides(&Value::Object(pol));
        base.explicit.clear(); // the policy is not an explicit override
        base.with_overrides(overrides)
    }

    /// The workspace policy under this config: the defaults, then `policy` (`WorkspacePolicies.passes`), then the caller's overrides:
    /// every field set through [`PassConfig::with_overrides`] (even to its default value) and every field that differs from the
    /// default (a field assigned directly). Explicit beats policy beats default, as the reference's `PassConfig.of(policy, **passes)`;
    /// a caller that passes `PassConfig::default()` gets the policy (`cfg or PassConfig.of(ws.policies.passes)`).
    #[must_use]
    pub fn with_policy(&self, policy: &[(String, i64)]) -> Self {
        let d = Self::default();
        let over: Map<String, Value> = self
            .fields()
            .into_iter()
            .zip(d.fields())
            .filter(|((k, a), (_, b))| a != b || self.explicit.contains(k))
            .map(|((k, a), _)| (k.to_string(), Value::from(a)))
            .collect();
        Self::of(policy, &Value::Object(over))
    }

    /// `PassConfig.from_env(**overrides)`: `TKS_PASSES_<NAME>` of every field (a non-integer value is ignored), then the overrides.
    #[must_use]
    pub fn from_env(overrides: &Value) -> Self {
        let mut kw = Map::new();
        for (name, _) in Self::default().fields() {
            let var = format!("TKS_PASSES_{}", name.to_uppercase());
            if let Some(v) = std::env::var(&var)
                .ok()
                .and_then(|v| v.trim().parse::<i64>().ok())
            {
                kw.insert(name.to_string(), Value::from(v));
            }
        }
        Self::default()
            .with_overrides(&Value::Object(kw))
            .with_overrides(overrides)
    }

    /// The fields the chunker reads.
    #[must_use]
    pub fn chunk_config(&self) -> ChunkConfig {
        ChunkConfig {
            chunk_target: us(self.chunk_target),
            chunk_hard_max: us(self.chunk_hard_max),
            table_row_group: us(self.table_row_group),
            overlap_max_chars: us(self.overlap_max_chars),
            min_chunk: us(self.min_chunk),
            min_adopted_piece: us(self.min_adopted_piece),
            lead_in_max: us(self.lead_in_max),
        }
    }
}

/// Key order of `chunks.json`: none needed since `serde_json` keeps insertion order and the chunker's structs serialise in the
/// reference's order (checked byte for byte on every document of both corpora).
pub const HINTS_CHUNKS: &[&str] = &[];
/// Key order of `pass1.json`.
pub const HINTS_PASS1: &[&str] = &[
    "category",
    "category_type",
    "purpose",
    "topics",
    "key_terms",
    "expected_item_kinds",
    "reading_notes",
    "suggested_chunking",
    "guide_version",
    "guide_held",
    "answered_at",
    "adopted_breaks",
    "name",
    "chunks",
    "spans",
    "term",
    "kind_guess",
    "definition",
    "definition_form",
    "expansion",
    "quote",
    "kind",
    "min",
    "max",
];
/// Key order of `pass2/<chunk>.json` and `pass3/<chunk>.json`.
pub const HINTS_ENTRY: &[&str] = &[
    "stage",
    "chunk",
    "response",
    "by",
    "guide_version",
    "guide_held",
    "answered_at",
    "independent",
    "coverage",
    "facts",
    "records",
    "entities",
    "new_terms",
    "unresolved_mentions",
    "no_item",
    "term",
    "kind_guess",
    "definition",
    "definition_form",
    "expansion",
    "quote",
];
/// Key order of `current.json`.
pub const HINTS_CURRENT: &[&str] = &[
    "doc",
    "stage",
    "chunk",
    "index",
    "total",
    "step_token",
    "expects",
    "prompt_file",
    "prompt_chars",
    "approx_tokens",
];
/// Key order of `errors.json`.
pub const HINTS_ERRORS: &[&str] = &[
    "failed_submits",
    "dropped_items",
    "log",
    "kind",
    "stage",
    "chunk",
    "errors",
    "dropped",
];
/// Key order of `terms.json` (rolling terms).
pub const HINTS_TERMS: &[&str] = &[
    "doc",
    "applied",
    "terms",
    "term",
    "surfaces",
    "kind_guess",
    "definition",
    "definition_form",
    "expansion",
    "chunk",
    "quote",
    "alternates",
    "first_chunk",
    "last_chunk",
    "seen",
    "origin",
];
/// Key order of `records.json` (the records already extracted, shown to later chunks).
pub const HINTS_RECORDS: &[&str] = &[
    "applied", "records", "id", "stage", "chunk", "type", "kind", "text", "owner",
];
/// Key order of `stale.json`.
pub const HINTS_STALE: &[&str] = &[
    "open",
    "history",
    "reconcile_stale",
    "dependents",
    "step",
    "at",
    "moved_to",
];
