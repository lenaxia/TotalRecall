//! `guide_version`: `"<GUIDE_REV>.<sha256 of the guide body, 6 hex>"` (`tks/passes_compact.py`). The static guide text is the
//! reference's, generated from its f-string (`guide_template.txt`, placeholders `@@NAME@@`), so any change of the text, of the
//! ontology it is generated from or of the corpus digest bumps the version exactly when it does in the reference.

use crate::config::{CATEGORY_TYPES, DEFINITION_FORMS, ITEM_KINDS, TERM_KINDS};
use serde_json::Value;
use std::path::Path;
use tks_core::pyval::py_str;
use tks_ontology::{ASSERTION_MODES, Cardinality, ENTITY_TYPES, PREDICATES, STATUS_VALUES, TIME_RESOLUTIONS};
use tks_store::sha256_hex;

pub const GUIDE_REV: &str = "2";
/// Revision of the guide that contains the relations section (`tks.passes_relations`).
pub const GUIDE_REV_RELATIONS: &str = "3";
const TEMPLATE: &str = include_str!("guide_template.txt");
const KIND_ENUM: &str = "action|decision|blocker|milestone|event|risk";
const STATUS_ENUM: &str = "open|done|blocked|planned|hedged";

fn sorted_join(items: &[&str], sep: &str) -> String {
    let mut v: Vec<&str> = items.to_vec();
    v.sort_unstable();
    v.join(sep)
}

/// `digest.json` `rules` of the corpus (empty when the file is missing or not JSON).
#[must_use]
pub fn digest_rules(corpus_dir: &Path) -> Vec<Value> {
    std::fs::read_to_string(corpus_dir.join("digest.json"))
        .ok()
        .and_then(|t| tks_core::json::parse_str(&t).ok())
        .and_then(|v| v.get("rules").and_then(Value::as_array).cloned())
        .unwrap_or_default()
}

/// `relations_enabled(relations)`: an explicit argument, else the configuration (`TKS_PASSES_RELATIONS`).
#[must_use]
pub fn relations_on(relations: Option<bool>) -> bool {
    relations.unwrap_or_else(|| crate::config::PassConfig::from_env(&Value::Null).relations != 0)
}

/// `guide_rev(relations)`.
#[must_use]
pub fn guide_rev(relations: Option<bool>) -> &'static str {
    if relations_on(relations) {
        GUIDE_REV_RELATIONS
    } else {
        GUIDE_REV
    }
}

/// `guide_body(digest_rules, relations=)`.
#[must_use]
pub fn guide_body_for(rules: &[Value], relations: Option<bool>) -> String {
    let rel = relations_on(relations);
    let preds: Vec<String> = PREDICATES
        .iter()
        .map(|p| {
            let obj = if p.object_types.is_empty() {
                "VALUE".to_string()
            } else {
                p.object_types.join(", ")
            };
            format!(
                "  {}({} -> {obj}){}",
                p.id,
                p.subject_types.join(", "),
                if p.cardinality == Cardinality::Multi {
                    " [set: ending it = retracts:true]"
                } else {
                    ""
                }
            )
        })
        .collect();
    let modes: Vec<&str> = ASSERTION_MODES
        .iter()
        .copied()
        .filter(|m| *m != "RETRACTION")
        .collect();
    let set_list: Vec<&str> = PREDICATES
        .iter()
        .filter(|p| p.cardinality == Cardinality::Multi)
        .map(|p| p.id)
        .collect();
    let single_list: Vec<&str> = PREDICATES
        .iter()
        .filter(|p| p.cardinality != Cardinality::Multi)
        .map(|p| p.id)
        .collect();
    let rel_section = if rel {
        format!("\n{}", crate::relations::guide_section())
    } else {
        String::new()
    };
    let digest = if rules.is_empty() {
        String::new()
    } else {
        let lines: Vec<String> = rules
            .iter()
            .take(12)
            .map(|r| format!("- {}", py_str(r)).chars().take(300).collect())
            .collect();
        format!(
            "\n## {}. Corrections digest (known past failures; do not repeat them)\n{}\n",
            if rel { 9 } else { 8 },
            lines.join("\n")
        )
    };
    TEMPLATE
        .replace(
            "@@REL_LOOP@@",
            if rel {
                "then `relations` (every chunk, section 8), "
            } else {
                ""
            },
        )
        .replace("@@PREDS@@", &preds.join("\n"))
        .replace("@@MODES@@", &sorted_join(&modes, ", "))
        .replace("@@SINGLE_LIST@@", &single_list.join(", "))
        .replace("@@SET_LIST@@", &set_list.join(", "))
        .replace("@@FORM_ENUM@@", &DEFINITION_FORMS.join("|"))
        .replace("@@STATUS_ENUM@@", STATUS_ENUM)
        .replace("@@STATUS_VALUES@@", &sorted_join(STATUS_VALUES, ", "))
        .replace("@@KIND_ENUM@@", KIND_ENUM)
        .replace("@@CATEGORY_TYPES@@", &CATEGORY_TYPES.join("|"))
        .replace("@@TERM_ENUM@@", &TERM_KINDS.join("|"))
        .replace("@@ITEM_KINDS@@", &ITEM_KINDS.join("|"))
        .replace("@@ENTITY_TYPES@@", &sorted_join(ENTITY_TYPES, ", "))
        .replace("@@TIME_RESOLUTIONS@@", &sorted_join(TIME_RESOLUTIONS, ", "))
        .replace("@@REL_SECTION@@", &rel_section)
        .replace("@@DIGEST@@", &digest)
}

/// `guide_body(digest_rules)` with the configured relations switch.
#[must_use]
pub fn guide_body(rules: &[Value]) -> String {
    guide_body_for(rules, None)
}

/// `guide_version(digest_rules, relations=)`: `<rev>.<first 6 hex of sha256(body)>`.
#[must_use]
pub fn guide_version_for(rules: &[Value], relations: Option<bool>) -> String {
    format!(
        "{}.{}",
        guide_rev(relations),
        &sha256_hex(guide_body_for(rules, relations).as_bytes())[..6]
    )
}

/// `guide_version(digest_rules)`.
#[must_use]
pub fn guide_version(rules: &[Value]) -> String {
    guide_version_for(rules, None)
}

/// `build_guide(digest_rules, relations=)`: what `passes guide` prints.
#[must_use]
pub fn build_guide(rules: &[Value], relations: Option<bool>) -> String {
    let body = guide_body_for(rules, relations);
    let ver = format!("{}.{}", guide_rev(relations), &sha256_hex(body.as_bytes())[..6]);
    format!(
        "TKS PASSES GUIDE   guide_version={ver}\nStatic instructions for the multi-pass extraction loop. Read once and keep; the --compact step prompts rely on it and show this version in their first line.\n\n{body}"
    )
}

/// The guide version of a workspace (its corpus digest rules).
#[must_use]
pub fn current_guide_version(corpus_dir: &Path) -> String {
    guide_version(&digest_rules(corpus_dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_guide_version_is_the_references() {
        // `python3 -c "from tks.passes_compact import guide_version; print(guide_version([], None, False))"`
        assert_eq!(guide_version_for(&[], Some(false)), "2.33a7be");
        assert_eq!(guide_version_for(&[], Some(true)), "3.545fa6");
    }

    #[test]
    fn digest_rules_extend_the_body() {
        let rules = vec![Value::String("never quote the marker lines".into())];
        let b = guide_body_for(&rules, Some(false));
        assert!(b.ends_with("\n## 8. Corrections digest (known past failures; do not repeat them)\n- never quote the marker lines\n"));
    }
}
