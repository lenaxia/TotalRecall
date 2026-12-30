//! `facts.ask` with the slot-history verdict (`ask._history_verdict`): the engine's answer (`tks_engine::ask::answer_with_unconfirmed`,
//! which also takes `revision` / `revision_scope`), plus `history` when the slot history reads the statements differently from the fold.

use crate::util::truthy;
use crate::views::{SlotArgs, slot_history};
use serde_json::{Map, Value, json};
use tks_core::Error;
use tks_engine::ask::{AskArgs, answer_with_unconfirmed};
use tks_engine::read::Retriever;
use tks_ontology::fold::{CONTESTED, RESOLVED};

fn text_arg(kw: &Map<String, Value>, k: &str) -> Option<String> {
    match kw.get(k) {
        Some(Value::String(x)) => Some(x.clone()),
        Some(Value::Null) | None => None,
        Some(v) => Some(tks_core::pyval::py_str(v)),
    }
}

/// `_history_verdict(rt, key, predicate, as_of, got, docs)`: the slot history's current value when it differs from the fold's answer.
fn history_verdict(
    rt: &Retriever<'_>,
    key: &str,
    predicate: &str,
    as_of: Option<&str>,
    got: &Value,
) -> Option<Value> {
    let a = SlotArgs {
        as_of: as_of.map_or(Value::Null, |x| json!(x)),
        include_unconfirmed: false,
        limit: json!(1),
        restated_shown: 0,
        ..SlotArgs::default()
    };
    let h = slot_history(rt, key, &json!(predicate), &a).ok()?;
    let cur = h.get("current").filter(|c| truthy(c))?;
    let status = got.get("status").and_then(Value::as_str).unwrap_or("");
    let state = cur.get("state").and_then(Value::as_str).unwrap_or("");
    let py = tks_core::pyval::py_str;
    let same = (status == RESOLVED
        && py(got.get("answer").unwrap_or(&Value::Null)) == py(&cur["value"])
        && state == "settled")
        || (status == CONTESTED && state == "contested");
    if same {
        return None;
    }
    let mut out = Map::new();
    out.insert("current".into(), cur["value"].clone());
    out.insert("since".into(), cur["since"].clone());
    out.insert("state".into(), cur["state"].clone());
    out.insert("doc_id".into(), cur["doc_id"].clone());
    out.insert(
        "note".into(),
        json!(if state == "settled" {
            "the slot history (facts.history) reads the statements in order: a later statement of an already replaced value is a stale restatement, not a change"
        } else {
            "the slot history leaves this slot contested"
        }),
    );
    if let Some(cb) = cur
        .get("contested_by")
        .and_then(Value::as_array)
        .filter(|v| !v.is_empty())
    {
        out.insert(
            "contested_by".into(),
            Value::Array(
                cb.iter()
                    .map(|x| json!({"value": x["value"], "doc_id": x["doc_id"], "stated_on": x["stated_on"]}))
                    .collect(),
            ),
        );
    }
    Some(Value::Object(out))
}

/// `facts.ask` (`TKS.ask` / `l1_ops._facts_ask`): `subject`, `predicate`, and `as_of`, `via_object`, `include_unconfirmed`,
/// `include_weak`, `doc`, `compact`, `include_history`, `revision`.
pub fn facts_ask(rt: &Retriever<'_>, kw: &Map<String, Value>) -> Result<Value, Error> {
    let subject = text_arg(kw, "subject").unwrap_or_default();
    let predicate = text_arg(kw, "predicate").unwrap_or_default();
    let mut a = AskArgs::new(&subject, &predicate);
    a.as_of = text_arg(kw, "as_of");
    a.via_object = kw.get("via_object").is_some_and(truthy);
    a.include_unconfirmed = kw.get("include_unconfirmed").is_none_or(truthy);
    a.include_weak = kw.get("include_weak").is_some_and(truthy);
    a.doc = kw.get("doc").cloned().unwrap_or(Value::Null);
    a.compact = kw.get("compact").is_some_and(truthy);
    a.include_history = kw.get("include_history").is_some_and(truthy);
    a.revision = kw.get("revision").cloned().unwrap_or(Value::Null);
    let mut got = answer_with_unconfirmed(rt, &a)?;
    let status = got
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let Value::Object(m) = &mut got else {
        return Ok(got);
    };
    if tks_ontology::is_recency_first(&predicate)
        && !a.via_object
        && (status == RESOLVED || status == CONTESTED)
        && !m.contains_key("revision_scope")
        && !m.contains_key("doc_scope")
    {
        let key = m["subject_resolution"]["entity_id"]
            .as_str()
            .map_or_else(|| subject.clone(), str::to_string);
        let as_of = a.as_of.as_deref().filter(|x| !x.is_empty());
        if let Some(hv) = history_verdict(rt, &key, &predicate, as_of, &Value::Object(m.clone())) {
            let at = m
                .keys()
                .position(|k| matches!(k.as_str(), "headline" | "related_rows" | "related_rows_note"))
                .unwrap_or(m.len());
            m.shift_insert(at, "history".into(), hv);
        }
    }
    Ok(got)
}
