//! `facts.describe` (`spec/schemas/FactsDescribeRequest.json` -> `FactsDescribeResult.json`, docs/api.md): one
//! claim in full. **The Python POC has no reference for this operation** (`tks/l1_ops.py` has no `facts.describe`; the facade only has
//! `ask` / `query` / `search`), so this is written from the spec over the store and checked against the recorded results of
//! `spec/examples/scenarios/operation-reference.json` and `spec/examples/valid/FactsDescribeResult.json` (see the tests).
//!
//! Mapping of the POC's stored values to the spec shapes (`docs/SPEC_GAPS.md` G10 / G11 / G54 describe the same gap for the other rows):
//!
//! * ids: a stored 24-hex fact id is `fct_<hex>`, its claim key `clm_<hex>`, a staged fact `stg_<hex>`; a request accepts both the
//!   prefixed and the raw form. `subject` / `entity_id` / `doc_id` stay the POC's ids (`ent_` / `doc_` ids do not exist in the POC).
//! * `Fact.fidelity` = `source_fidelity`, `doc_id` = the document key (`source_doc` without `.md`), `revision` = the manifest revision,
//!   `spans` = the quotes of `source_spans_json`, `extractor` = `extractor_ver`, `ontology_version` = the current ontology version (the
//!   version a fact was validated under is not stored), `supersedes` is lower-cased (`SLOT` -> `slot`, none -> `none`), `qualifiers` is
//!   the `k=v` list as an object, `derived_from` the `date_basis.derive.from` record id, `flags` = `derived` and the `date_precision:<p>`
//!   marks of the stored date basis.
//! * `claim.signature`: the entity types the endpoints have NOW, the cardinality and `recency_first` of the ontology now.
//! * `decisions`: the `dismiss_claim` decision of every JUNK event of the claim and the automatic alias / new-entity decisions that
//!   touched the fact (`auto_decisions.touched_json`), oldest first, at most 20.
//! * `slot_values`: the [`SlotGroup`](crate::retrieve::slot_groups) of the slot when the predicate is recency-first, else absent.

use crate::read::{Retriever, bad, json_list, json_obj, opt, quotes_of, text, val};
use crate::retrieve::slot_groups;
use serde_json::{Map, Value, json};
use tks_core::SortDyn;
use tks_core::{Error, ErrorCode};
use tks_ontology::{Cardinality, ONTOLOGY_VERSION, is_recency_first, predicate};
use tks_search::doccat;
use tks_store::{Result, Row, row_str};

/// A raw 24-hex id from `fct_<hex>` / `<hex>` (any other text is returned as it is).
fn raw_id<'a>(prefix: &str, s: &'a str) -> &'a str {
    s.strip_prefix(prefix).unwrap_or(s)
}

fn prefixed(prefix: &str, id: &str) -> String {
    if id.starts_with(prefix) {
        id.to_string()
    } else {
        format!("{prefix}{id}")
    }
}

fn is_iso_day(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            _ => c.is_ascii_digit(),
        })
}

/// The POC's stored date basis (`{valid_from?, object?, derive?: {rule, version, from}}`, each date `{iso, confidence, basis, ...}`) in the
/// shape of the spec `DateBasis`: the three keys always present, every `DateInfo` complete (missing keys null, `precision` `day`),
/// `derive` as `{rule, rule_version, extractor, derived_from}`. A fact without a stored basis has `null`.
fn spec_date_basis(basis: &Value, extractor: Option<&str>) -> Value {
    let Value::Object(b) = basis else {
        return Value::Null;
    };
    let info = |v: Option<&Value>| -> Value {
        let Some(Value::Object(i)) = v else {
            return Value::Null;
        };
        let get = |k: &str| i.get(k).cloned().unwrap_or(Value::Null);
        let mut m = Map::new();
        for k in [
            "iso",
            "confidence",
            "basis",
            "direction",
            "direction_source",
            "raw",
            "llm_iso",
            "end",
        ] {
            m.insert(k.into(), get(k));
        }
        m.insert(
            "precision".into(),
            i.get("precision").cloned().unwrap_or_else(|| json!("day")),
        );
        for k in ["period", "time_resolution"] {
            m.insert(k.into(), get(k));
        }
        for k in ["relative_rule", "anchor"] {
            if let Some(x) = i.get(k) {
                m.insert(k.into(), x.clone());
            }
        }
        Value::Object(m)
    };
    let derive = match b.get("derive") {
        Some(Value::Object(d)) => json!({
            "rule": d.get("rule").cloned().unwrap_or(Value::Null),
            "rule_version": d.get("version").cloned().unwrap_or_else(|| json!(2)),
            "extractor": extractor,
            "derived_from": d.get("from").and_then(Value::as_str).map_or_else(Vec::new, |f| vec![json!(f)]),
        }),
        _ => Value::Null,
    };
    json!({"valid_from": info(b.get("valid_from")), "object": info(b.get("object")), "derive": derive})
}

fn quals_object(r: &Row) -> Value {
    let m: Map<String, Value> = json_list(row_str(r, "qualifiers_json"))
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|q| q.split_once('=').map(|(a, b)| (a.to_string(), json!(b))))
        .collect();
    Value::Object(m)
}

fn supersedes_of(r: &Row) -> Value {
    match text(r, "supersedes") {
        None => json!("none"),
        Some(s) => json!(s.to_lowercase()),
    }
}

/// `date_precision:<p>` marks and `derived` of a stored date basis.
fn fact_flags(r: &Row, basis: &Value) -> Vec<String> {
    let mut flags = Vec::new();
    if row_str(r, "source_fidelity") == Some("DERIVED") || basis.get("derive").is_some_and(Value::is_object) {
        flags.push("derived".to_string());
    }
    if let Value::Object(m) = basis {
        for (k, info) in m {
            if k == "derive" {
                continue;
            }
            if let Some(p) = info
                .get("precision")
                .and_then(Value::as_str)
                .filter(|p| *p != "day")
            {
                let f = format!("date_precision:{p}");
                if !flags.contains(&f) {
                    flags.push(f);
                }
            }
        }
    }
    flags
}

fn object_json(r: &Row) -> Value {
    if let Some(e) = text(r, "object_entity_id") {
        return json!({"kind": "entity", "entity_id": e});
    }
    let obj = row_str(r, "object").unwrap_or_default();
    if row_str(r, "predicate") == Some("target_date") && is_iso_day(obj) {
        return json!({"kind": "date", "iso": obj});
    }
    json!({"kind": "value", "text": obj})
}

fn revision_of(rt: &Retriever<'_>, doc: &str) -> Value {
    rt.catalog
        .item(doc, false)
        .get("revision")
        .cloned()
        .unwrap_or(json!(1))
}

fn fact_json(rt: &Retriever<'_>, r: &Row, dismissed: bool) -> Result<Value> {
    let basis = json_obj(row_str(r, "date_basis"));
    let doc = doccat::doc_key(row_str(r, "source_doc"));
    let derived_from = basis
        .get("derive")
        .and_then(|d| d.get("from"))
        .and_then(Value::as_str)
        .map_or(Value::Null, |f| json!([f]));
    let loose: Vec<Value> = rt
        .store
        .soft_links_for(row_str(r, "fact_id").unwrap_or_default())?
        .iter()
        .map(|s| json!({"surface": val(s, "surface"), "entity_id": val(s, "entity_id"), "confidence": val(s, "confidence")}))
        .collect();
    let id = row_str(r, "fact_id").unwrap_or_default();
    let mut f = Map::new();
    f.insert("fact_id".into(), json!(prefixed("fct_", id)));
    f.insert(
        "claim_key".into(),
        json!(prefixed("clm_", row_str(r, "claim_key").unwrap_or_default())),
    );
    f.insert("slot_key".into(), val(r, "slot_key"));
    f.insert("subject".into(), val(r, "subject"));
    f.insert("predicate".into(), val(r, "predicate"));
    f.insert("qualifiers".into(), quals_object(r));
    f.insert("object".into(), object_json(r));
    for k in [
        "valid_from",
        "valid_to",
        "observed_at",
        "ingested_at",
        "assertion_mode",
        "time_resolution",
    ] {
        f.insert(k.into(), val(r, k));
    }
    f.insert("fidelity".into(), val(r, "source_fidelity"));
    f.insert("doc_id".into(), json!(doc));
    f.insert("revision".into(), revision_of(rt, &doc));
    f.insert("spans".into(), json!(quotes_of(r)));
    f.insert("extractor".into(), val(r, "extractor_ver"));
    f.insert("ontology_version".into(), json!(ONTOLOGY_VERSION));
    f.insert("flags".into(), json!(fact_flags(r, &basis)));
    f.insert("supersedes".into(), supersedes_of(r));
    f.insert(
        "date_basis".into(),
        spec_date_basis(&basis, row_str(r, "extractor_ver")),
    );
    f.insert("date_confidence".into(), val(r, "date_confidence"));
    f.insert("derived_from".into(), derived_from);
    f.insert("dismissed".into(), json!(dismissed));
    f.insert("loose_links".into(), Value::Array(loose));
    Ok(Value::Object(f))
}

fn endpoint_json(r: &Row, side: &str) -> Value {
    let eid = text(r, &format!("{side}_entity_id"));
    let surface = text(r, &format!("{side}_surface")).or_else(|| {
        if side == "subject" {
            opt(r, "subject")
        } else {
            None
        }
    });
    json!({"surface": surface, "entity_id": eid, "type_guess": val(r, &format!("{side}_type_guess"))})
}

fn staged_json(rt: &Retriever<'_>, r: &Row) -> Value {
    let doc = doccat::doc_key(row_str(r, "source_doc"));
    let reason_text = text(r, "reject_reason");
    let reason = match reason_text.as_deref() {
        None => "unresolved_endpoint",
        Some(t) if t.starts_with("type_conflict") => "type_conflict",
        Some("date_unresolved") => "date_unresolved",
        Some("stage_only" | "held") => "held",
        Some(_) => "type_conflict",
    };
    // the POC also keeps provenance notes (`pass:relations`): they are not in the spec's `StagedFlag` and stay out of this view
    let flags: Vec<&str> = row_str(r, "flags")
        .unwrap_or_default()
        .split(',')
        .filter(|x| !x.is_empty() && !x.starts_with("pass:"))
        .collect();
    let queue_only = flags
        .iter()
        .any(|f| matches!(*f, "later_closure_possible" | "stale_context" | "date_unresolved"));
    let obj_text = row_str(r, "object").unwrap_or_default();
    let object = if let Some(surface) = text(r, "object_surface") {
        json!({"kind": "entity", "surface": surface, "entity_id": text(r, "object_entity_id"), "type_guess": val(r, "object_type_guess")})
    } else if row_str(r, "predicate") == Some("target_date") {
        let iso = is_iso_day(obj_text).then_some(obj_text);
        json!({"kind": "date", "iso": iso, "raw": json_obj(row_str(r, "date_basis")).get("object").and_then(|o| o.get("raw")).cloned().unwrap_or(Value::Null)})
    } else {
        json!({"kind": "value", "text": obj_text})
    };
    json!({
        "staged_fact_id": prefixed("stg_", row_str(r, "fact_id").unwrap_or_default()),
        "claim_key": prefixed("clm_", row_str(r, "claim_key").unwrap_or_default()),
        "slot_key": val(r, "slot_key"),
        "predicate": val(r, "predicate"),
        "qualifiers": quals_object(r),
        "subject": endpoint_json(r, "subject"),
        "object": object,
        "valid_from": val(r, "valid_from"),
        "observed_at": val(r, "observed_at"),
        "ingested_at": val(r, "ingested_at"),
        "assertion_mode": val(r, "assertion_mode"),
        "time_resolution": val(r, "time_resolution"),
        "fidelity": val(r, "source_fidelity"),
        "doc_id": doc,
        "revision": revision_of(rt, &doc),
        "quote": quotes_of(r).first().map_or(Value::Null, |q| json!(q)),
        "extractor": val(r, "extractor_ver"),
        "supersedes": supersedes_of(r),
        "date_basis": spec_date_basis(&json_obj(row_str(r, "date_basis")), row_str(r, "extractor_ver")),
        "date_confidence": val(r, "date_confidence"),
        "status": val(r, "status"),
        "reason": reason,
        "reason_detail": reason_text,
        "flags": flags,
        "queue_only": queue_only,
        "promoted_fact_id": text(r, "promoted_fact_id").map_or(Value::Null, |p| json!(prefixed("fct_", &p))),
    })
}

fn decision_effects() -> Value {
    json!({"aliases_added": [], "entity_created": null, "facts_promoted": 0, "commitments_bound": 0, "documents_to_requeue": []})
}

/// The decisions of the claim: JUNK dismissals (`events`) and automatic decisions that touched `fact_id`.
fn decisions_of(rt: &Retriever<'_>, claim_key: &str, fact_id: Option<&str>) -> Result<Vec<Value>> {
    let mut out: Vec<(String, Value)> = Vec::new();
    if rt.store.has_table("events")? {
        for e in rt.store.query(
            "SELECT * FROM events WHERE kind='JUNK' AND claim_key=? ORDER BY created_at, event_id",
            &[json!(claim_key)],
        )? {
            let eid = row_str(&e, "event_id").unwrap_or_default();
            let hex: String = eid.chars().filter(char::is_ascii_hexdigit).take(16).collect();
            out.push((
                row_str(&e, "created_at").unwrap_or_default().to_string(),
                json!({
                    "decision_id": format!("dec_{hex:0<16}"),
                    "action": "dismiss_claim",
                    "state": "active",
                    "claim_key": prefixed("clm_", claim_key),
                    "reason": val(&e, "reason"),
                    "provenance": {"actor_kind": "human", "actor_id": null, "basis": "human_stated", "rule": null, "confidence": null,
                                   "evidence": [], "decided_at": val(&e, "created_at"), "reversible": true, "reverted_by": null},
                    "effects": decision_effects(),
                }),
            ));
        }
    }
    if let (Some(fid), true) = (fact_id, rt.store.has_table("auto_decisions")?) {
        for d in rt.store.query(
            "SELECT * FROM auto_decisions ORDER BY created_at, decision_id",
            &[],
        )? {
            let touched = json_obj(row_str(&d, "touched_json"));
            let hit = touched
                .get("facts")
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(|f| f.as_str() == Some(fid)));
            if !hit {
                continue;
            }
            let did = row_str(&d, "decision_id").unwrap_or_default();
            let hex: String = did.chars().filter(char::is_ascii_hexdigit).take(16).collect();
            let state = match row_str(&d, "state") {
                Some("auto_contradicted") => "contradicted",
                Some("reverted") => "reverted",
                _ => "active",
            };
            let action = if row_str(&d, "action") == Some("new_entity") {
                "new_entity"
            } else {
                "alias"
            };
            let surface = val(&d, "surface");
            let mut dec = Map::new();
            dec.insert("decision_id".into(), json!(format!("dec_{hex:0<16}")));
            dec.insert("action".into(), json!(action));
            dec.insert("state".into(), json!(state));
            dec.insert("surfaces".into(), json!([surface]));
            dec.insert("entity_id".into(), val(&d, "entity_id"));
            if action == "new_entity" {
                let et = rt
                    .store
                    .entity_type(row_str(&d, "entity_id").unwrap_or_default())?;
                dec.insert(
                    "entity_type".into(),
                    et.map_or_else(|| val(&d, "kind"), |t| json!(t)),
                );
                dec.insert("definition".into(), Value::Null);
            }
            dec.insert(
                "provenance".into(),
                json!({"actor_kind": "auto", "actor_id": null, "basis": "rule_match", "rule": json_obj(row_str(&d, "rule_json")).get("pattern").cloned().unwrap_or(Value::Null),
                       "confidence": val(&d, "confidence"), "evidence": [], "decided_at": val(&d, "created_at"), "reversible": true, "reverted_by": null}),
            );
            dec.insert("effects".into(), decision_effects());
            out.push((
                row_str(&d, "created_at").unwrap_or_default().to_string(),
                Value::Object(dec),
            ));
        }
    }
    out.sort_by_dyn(|a, b| a.0.cmp(&b.0));
    Ok(out.into_iter().take(20).map(|(_, v)| v).collect())
}

fn signature_of(rt: &Retriever<'_>, r: &Row) -> Value {
    let pred = row_str(r, "predicate").unwrap_or_default();
    let Some(p) = predicate(pred) else {
        return Value::Null;
    };
    let etype = |e: Option<String>| e.and_then(|e| rt.store.entity_type(&e).ok().flatten());
    let subject_type = etype(opt(r, "subject"));
    let object_type = etype(text(r, "object_entity_id"));
    json!({
        "predicate": pred,
        "subject_type": subject_type,
        "object_type": object_type,
        "cardinality": if p.cardinality == Cardinality::Multi { "multi" } else { "single" },
        "recency_first": is_recency_first(pred),
        "ontology_version": ONTOLOGY_VERSION,
    })
}

/// `facts.describe`: `args` holds exactly one of `fact_id`, `claim_key`, `staged_fact_id`.
#[allow(clippy::too_many_lines)] // one operation: the lookups, the claim, the decisions
pub fn describe(rt: &Retriever<'_>, args: &Value) -> Result<Value> {
    let a = args.as_object().cloned().unwrap_or_default();
    let keys: Vec<&str> = ["fact_id", "claim_key", "staged_fact_id"]
        .into_iter()
        .filter(|k| a.get(*k).is_some_and(|v| !v.is_null()))
        .collect();
    if keys.len() != 1 {
        return Err(bad(
            "exactly one of fact_id, claim_key, staged_fact_id is required",
        ));
    }
    if let Some(k) = a
        .keys()
        .find(|k| !["fact_id", "claim_key", "staged_fact_id"].contains(&k.as_str()))
    {
        return Err(bad(format!("unexpected argument {k}")));
    }
    let key = keys[0];
    let given = a[key]
        .as_str()
        .ok_or_else(|| bad(format!("{key} must be a string")))?;
    let not_found = || {
        Error::new(
            ErrorCode::NotFound,
            format!("no {} {given}", key.replace('_', " ")),
        )
    };
    let (prefix, column) = match key {
        "fact_id" => ("fct_", "fact_id"),
        "claim_key" => ("clm_", "claim_key"),
        _ => ("stg_", "fact_id"),
    };
    let raw = raw_id(prefix, given).to_string();
    let mut fact: Option<Row> = None;
    let mut staged: Option<Row> = None;
    if key != "staged_fact_id" {
        fact = rt
            .store
            .query(
                &format!("SELECT * FROM facts WHERE {column}=? ORDER BY observed_at, fact_id LIMIT 1"),
                &[json!(raw)],
            )?
            .into_iter()
            .next();
    }
    if fact.is_none() && rt.store.has_table("staged_facts")? {
        staged = rt
            .store
            .query(
                &format!("SELECT * FROM staged_facts WHERE {column}=? ORDER BY observed_at, fact_id LIMIT 1"),
                &[json!(raw)],
            )?
            .into_iter()
            .next();
    }
    if key == "staged_fact_id"
        && let Some(pf) = staged.as_ref().and_then(|s| text(s, "promoted_fact_id"))
    {
        fact = rt
            .store
            .query("SELECT * FROM facts WHERE fact_id=?", &[json!(pf)])?
            .into_iter()
            .next();
    }
    let Some(base) = fact.as_ref().or(staged.as_ref()) else {
        return Err(not_found());
    };
    let claim_key = row_str(base, "claim_key").unwrap_or_default().to_string();
    let dismissed = rt.dismissed.contains(&claim_key);
    let corroborating: Vec<Value> = rt
        .store
        .query(
            "SELECT fact_id FROM facts WHERE claim_key=? ORDER BY fact_id",
            &[json!(claim_key)],
        )?
        .iter()
        .filter(|r| {
            fact.as_ref()
                .is_none_or(|f| row_str(f, "fact_id") != row_str(r, "fact_id"))
        })
        .take(100)
        .map(|r| json!(prefixed("fct_", row_str(r, "fact_id").unwrap_or_default())))
        .collect();
    let mut res = Map::new();
    res.insert(
        "fact".into(),
        match &fact {
            Some(f) => fact_json(rt, f, dismissed)?,
            None => Value::Null,
        },
    );
    res.insert(
        "staged_fact".into(),
        staged.as_ref().map_or(Value::Null, |s| staged_json(rt, s)),
    );
    res.insert(
        "claim".into(),
        json!({"claim_key": prefixed("clm_", &claim_key), "dismissed": dismissed, "corroborating_fact_ids": corroborating,
               "signature": fact.as_ref().map_or(Value::Null, |f| signature_of(rt, f))}),
    );
    res.insert(
        "decisions".into(),
        Value::Array(decisions_of(
            rt,
            &claim_key,
            fact.as_ref().and_then(|f| row_str(f, "fact_id")),
        )?),
    );
    if let Some(pred) = row_str(base, "predicate").filter(|p| is_recency_first(p)) {
        let row = {
            let mut m = Map::new();
            m.insert("predicate".into(), json!(pred));
            m.insert("confirmed".into(), json!(fact.is_some()));
            if fact.is_some() {
                m.insert("subject_entity_id".into(), val(base, "subject"));
            } else {
                m.insert("subject_entity_id".into(), val(base, "subject_entity_id"));
                m.insert("subject_surface".into(), val(base, "subject_surface"));
                m.insert("subject".into(), val(base, "subject"));
            }
            m
        };
        let groups = slot_groups(rt, &[row], true, None, None, 1)?;
        let mut group = groups.into_iter().next().unwrap_or(Value::Null);
        // `pass:<step>` provenance notes of a staged row are not in the spec's `ValueFlag` (`facts.query` shows them: the POC does)
        if let Some(Value::Array(vals)) = group.get_mut("values") {
            for v in vals {
                if let Some(Value::Array(f)) = v.get_mut("flags") {
                    f.retain(|x| !x.as_str().is_some_and(|x| x.starts_with("pass:")));
                }
            }
        }
        res.insert("slot_values".into(), group);
    }
    Ok(Value::Object(res))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read::Provenance;
    use tks_store::{OpenMode, SqliteStore, Store};

    fn store() -> SqliteStore {
        let s = SqliteStore::open(":memory:", OpenMode::ReadWrite, "2026-12-09T00:00:00Z").unwrap();
        s.add_entity("priya", "Person", "Priya Sharma", &["Priya".to_string()])
            .unwrap();
        s.add_entity(
            "sync-engine",
            "Service",
            "Sync Engine",
            &["Sync Engine".to_string()],
        )
        .unwrap();
        s
    }

    fn fact() -> Value {
        json!({"subject": "priya", "predicate": "owns", "qualifiers": {}, "object": "sync-engine", "object_entity_id": "sync-engine",
            "valid_from": "2026-12-01", "valid_to": null, "observed_at": "2026-12-01", "ingested_at": "2026-12-08T19:14:11Z",
            "assertion_mode": "FORWARD_DECISION", "time_resolution": "EXPLICIT_DATE", "source_fidelity": "STT_SUMMARY",
            "source_doc": "2026-12-01-sync.md", "source_spans": ["Priya now owns the sync engine."], "extractor_ver": "extract_chunk@1",
            "supersedes": "SLOT", "date_basis": null, "date_confidence": null})
    }

    #[test]
    fn describes_a_confirmed_fact_in_the_shape_of_the_spec_example() {
        let s = store();
        assert!(s.ingest_fact(&fact()).unwrap());
        let prov = Provenance::default();
        let rt = Retriever::new(&s, None, &prov).unwrap();
        let id = s
            .query("SELECT fact_id, claim_key FROM facts", &[])
            .unwrap()
            .remove(0);
        let fid = row_str(&id, "fact_id").unwrap().to_string();
        let r = describe(&rt, &json!({"fact_id": format!("fct_{fid}")})).unwrap();
        // the keys and their order are those of spec/examples/valid/FactsDescribeResult.json
        let spec: Value = tks_core::json::parse_str(include_str!(
            "../../../../spec/examples/valid/FactsDescribeResult.json"
        ))
        .unwrap();
        let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        assert_eq!(keys(&r), keys(&spec));
        assert_eq!(keys(&r["fact"]), keys(&spec["fact"]));
        assert_eq!(keys(&r["claim"]), keys(&spec["claim"]));
        assert_eq!(keys(&r["claim"]["signature"]), keys(&spec["claim"]["signature"]));
        assert_eq!(
            r["fact"]["object"],
            spec["fact"]["object"]
                .as_object()
                .map(|_| json!({"kind": "entity", "entity_id": "sync-engine"}))
                .unwrap()
        );
        assert_eq!(r["fact"]["supersedes"], "slot");
        assert_eq!(r["fact"]["spans"], spec["fact"]["spans"]);
        assert_eq!(r["claim"]["signature"]["subject_type"], "Person");
        assert_eq!(r["claim"]["signature"]["object_type"], "Service");
        assert_eq!(r["claim"]["signature"]["cardinality"], "multi");
        assert_eq!(r["staged_fact"], Value::Null);
        assert_eq!(r["decisions"], json!([]));
        // by claim key, and the errors
        let ck = row_str(&id, "claim_key").unwrap();
        assert_eq!(
            describe(&rt, &json!({"claim_key": ck})).unwrap()["fact"]["fact_id"],
            r["fact"]["fact_id"]
        );
        assert_eq!(
            describe(&rt, &json!({"fact_id": "fct_000000000000000000000000"}))
                .unwrap_err()
                .code,
            ErrorCode::NotFound
        );
        assert_eq!(
            describe(&rt, &json!({})).unwrap_err().code,
            ErrorCode::InvalidRequest
        );
        assert_eq!(
            describe(&rt, &json!({"fact_id": "a", "claim_key": "b"}))
                .unwrap_err()
                .code,
            ErrorCode::InvalidRequest
        );
    }
}
