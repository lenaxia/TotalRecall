//! `tks_agent/answers.py`: turn a model's raw text into the JSON object a work item expects (the first fenced block that parses to an
//! object, else the whole text, else the first balanced top-level `{...}` that parses). The reason is short fixed text, never a slice
//! of the output.

use serde_json::{Map, Value};
use std::sync::LazyLock;
use tks_pull::pyrx::{Regex, S};

static ANSI: LazyLock<Regex> =
    LazyLock::new(|| Regex::constant(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)", 0));
static FENCE: LazyLock<Regex> = LazyLock::new(|| Regex::constant(r"```(?:json|JSON)?[ \t]*\r?\n(.*?)```", S));
const MAX_DEPTH: usize = 200;

/// Remove ANSI colour and OSC sequences.
#[must_use]
pub fn strip_ansi(s: &str) -> String {
    if !s.contains('\u{1b}') {
        return s.to_string();
    }
    ANSI.sub(s, "")
}

fn balanced_objects(s: &[char]) -> Vec<String> {
    let mut out = Vec::new();
    let (mut i, n) = (0, s.len());
    while i < n {
        if s[i] != '{' {
            i += 1;
            continue;
        }
        let (mut depth, mut j, mut in_str, mut esc) = (0usize, i, false, false);
        while j < n {
            let c = s[j];
            if in_str {
                if esc {
                    esc = false;
                } else if c == '\\' {
                    esc = true;
                } else if c == '"' {
                    in_str = false;
                }
            } else if c == '"' {
                in_str = true;
            } else if c == '{' {
                depth += 1;
                if depth > MAX_DEPTH {
                    break;
                }
            } else if c == '}' {
                depth -= 1;
                if depth == 0 {
                    out.push(s[i..=j].iter().collect());
                    break;
                }
            }
            j += 1;
        }
        i = if depth == 0 && j < n { j + 1 } else { i + 1 };
    }
    out
}

/// Python's `json.loads` of a text (NaN / Infinity are not accepted here; the reference's models never write them).
#[must_use]
pub fn loads(s: &str) -> Option<Value> {
    tks_core::json::parse_str(s).ok()
}

use tks_core::pyval::py_type_name as type_name;

/// `extract_json(raw)` -> (object, None) or (None, reason).
#[must_use]
pub fn extract_json(raw: &str) -> (Option<Map<String, Value>>, Option<String>) {
    if tks_pull::pystr::strip(raw).is_empty() {
        return (None, Some("the model returned no text".into()));
    }
    let text = strip_ansi(raw);
    let t: Vec<char> = text.chars().collect();
    for m in FENCE.find_iter(&t) {
        if let Some(Value::Object(o)) = m.text(&t, 1).and_then(|b| loads(&b)) {
            return (Some(o), None);
        }
    }
    if let Some(v) = loads(tks_pull::pystr::strip(&text)) {
        return match v {
            Value::Object(o) => (Some(o), None),
            other => (
                None,
                Some(format!(
                    "the answer is a JSON {}, not an object",
                    type_name(&other)
                )),
            ),
        };
    }
    for cand in balanced_objects(&t) {
        if let Some(Value::Object(o)) = loads(&cand) {
            return (Some(o), None);
        }
    }
    (None, Some("no JSON object found in the model output".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_object() {
        assert!(extract_json("noise ```json\n{\"a\": 1}\n``` more").0.is_some());
        assert!(
            extract_json("\u{1b}[31m{\"a\": {\"b\": \"}\"}}\u{1b}[0m")
                .0
                .is_some()
        );
        assert_eq!(
            extract_json("[1]").1.as_deref(),
            Some("the answer is a JSON list, not an object")
        );
        assert_eq!(
            extract_json("  ").1.as_deref(),
            Some("the model returned no text")
        );
    }
}
