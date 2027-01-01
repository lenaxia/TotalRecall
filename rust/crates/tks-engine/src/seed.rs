//! `seed`: entities and aliases from `<corpus>/seed.json`, then the replay of `<corpus>/registry_log.jsonl` (`tks/seed.py`,
//! `autopromote.replay_event`). Replay is idempotent and runs on every open of a writable store: rows are keyed by ids stored in
//! the events, and events are applied in log order, so the last event for a surface wins as it did live.

use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::{Value, json};
use std::fmt;
use std::path::Path;
use tks_core::CollectBTree;
use tks_core::ids::{Part, stable_id};
use tks_core::pyval::{py_json_dumps, py_repr_str, truthy};
use tks_core::{Error, ErrorCode};
use tks_store::{AutoDecisionRow, Store, in_transaction, row_i64, row_str, sha256_hex};
use tks_textnorm::match_key;

type Result<T> = std::result::Result<T, Error>;

/// A JSON object read in FILE order (`serde_json`'s own map sorts keys; `seed.json` order decides which duplicate entity id wins).
struct Ordered<T>(Vec<(String, T)>);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Ordered<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct V<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for V<T> {
            type Value = Ordered<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> std::result::Result<Ordered<T>, A::Error> {
                let mut out = Vec::new();
                while let Some((k, v)) = m.next_entry::<String, T>()? {
                    out.push((k, v));
                }
                Ok(Ordered(out))
            }
        }
        d.deserialize_map(V(std::marker::PhantomData))
    }
}

fn bad(msg: impl Into<String>) -> Error {
    Error::new(ErrorCode::InvalidRequest, msg)
}

/// One entity of `seed.json`: (entity id, type, name, aliases).
pub type SeedEntity = (String, String, String, Vec<String>);

/// The entities of a parsed `seed.json` in file order, checked (D32): a two-level object; each entity an object with `type` and
/// `name` strings and `aliases` a list of strings (a non-string alias is refused, no longer dropped). Returns them with the warnings:
/// an entity id that appears in more than one group is applied in file order, the later one last, and named in a warning.
///
/// # Errors
/// `INVALID_REQUEST` naming the entity and the key, never the value.
pub fn entities(text: &str) -> Result<(Vec<SeedEntity>, Vec<String>)> {
    let groups: Ordered<Ordered<Value>> =
        serde_json::from_str(text).map_err(|e| bad(format!("seed.json is not a two-level object: {e}")))?;
    let mut out = Vec::new();
    let mut seen: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    let mut warnings = Vec::new();
    for (group, ents) in &groups.0 {
        for (eid, e) in &ents.0 {
            if !e.is_object() {
                return Err(bad(format!("seed.json: entity {eid} must be an object")));
            }
            let aliases = match e.get("aliases") {
                Some(Value::Array(a)) => a
                    .iter()
                    .enumerate()
                    .map(|(i, x)| {
                        x.as_str().map(str::to_string).ok_or_else(|| {
                            bad(format!("seed.json: entity {eid} aliases[{i}] must be a string"))
                        })
                    })
                    .collect::<Result<Vec<_>>>()?,
                Some(_) => {
                    return Err(bad(format!(
                        "seed.json: entity {eid} aliases must be a list of strings"
                    )));
                }
                None => return Err(bad(format!("seed.json: entity {eid} has no aliases"))),
            };
            let text_of = |k: &str| -> Result<String> {
                match e.get(k) {
                    Some(Value::String(v)) => Ok(v.clone()),
                    Some(_) => Err(bad(format!("seed.json: entity {eid} {k} must be a string"))),
                    None => Err(bad(format!("seed.json: entity {eid} has no {k}"))),
                }
            };
            let (t, n) = (text_of("type")?, text_of("name")?);
            if let Some(first) = seen.insert(eid.clone(), group.clone()) {
                warnings.push(format!(
                    "WARNING: seed.json: entity {eid} is in group {first} and in group {group}; the later one is applied last"
                ));
            }
            out.push((eid.clone(), t, n, aliases));
        }
    }
    Ok((out, warnings))
}

/// Replay the registry of `corpus` into `store`: seed.json, then the log.
pub fn seed(store: &dyn Store, corpus: &Path) -> Result<()> {
    let seed_text = std::fs::read_to_string(corpus.join("seed.json"))
        .map_err(|e| Error::new(ErrorCode::NotFound, format!("seed.json: {}", e.kind())))?;
    let (ents, warnings) = entities(&seed_text)?;
    for w in &warnings {
        tks_core::config_dir::warn_once(w);
    }
    in_transaction(store, || {
        for (eid, t, n, aliases) in &ents {
            store.add_entity(eid, t, n, aliases)?;
        }
        // the registry events in log order, the reverted ones left out (tks.registry_events, RE-1..RE-6)
        let events = tks_registry::read(&corpus.join("registry_log.jsonl"), true)?;
        let reverted = tks_registry::reverted_by(&events);
        for e in &events {
            if e.is_revert() {
                continue;
            }
            if let Some(&by) = reverted.get(&e.event_id) {
                let op = events[by].get_str("op");
                // a decision a rerun made and its undo took back leaves no row; otherwise its provenance stays, as live
                if e.status() == Some("auto_decision") && op != Some("backlog.rerun.undo") {
                    let state = if op == Some("backlog.rerun") {
                        "retracted"
                    } else {
                        "reverted"
                    };
                    reverted_decision(store, &Value::Object(e.ev.clone()), state)?;
                }
                continue;
            }
            replay_at(
                store,
                &Value::Object(e.ev.clone()),
                &e.raw,
                i64::try_from(e.lineno).unwrap_or(i64::MAX),
            )?;
        }
        Ok(())
    })?;
    // documents / document_revisions from manifest + files (docs/DOCUMENT_REVISIONS.md section 2): idempotent, writes nothing when they agree
    crate::revisions::backfill_in(store, corpus)?;
    // migration 5: the document id of every fact / staged fact row
    let man = crate::revisions::docs::read_manifest_in(corpus);
    let fmap: std::collections::BTreeMap<String, String> = man
        .iter()
        .filter_map(|(did, m)| {
            m.get("file")
                .and_then(Value::as_str)
                .map(|f| (f.to_string(), did.clone()))
        })
        .collect_btree();
    store.backfill_doc_ids(&fmap)?;
    Ok(())
}

/// The `sqlite_stat1` row (`tbl`, `idx` NULL) holding the key of the last seed of this database ([`seed_key`]), beside the change
/// counters of the read caches (`read::ensure_table_versions`, rows `tv:*`).
const SEED_MARK: &str = "ts:";

/// What a seed reads, as one key: this binary, the schema version, the per-table change counters of the database
/// (`read::counters_token`) and the size and modification time of `seed.json`, `registry_log.jsonl`, `manifest.json` and the
/// documents directory. `None` without the counters (every open then seeds).
fn seed_key(store: &dyn Store, corpus: &Path) -> Option<String> {
    let token = crate::read::counters_token(store)?;
    let schema = store
        .query("PRAGMA schema_version", &[])
        .ok()?
        .first()
        .and_then(|r| r.get("schema_version").map(Value::to_string))?;
    let stat = |n: &str| tks_core::fsio::stat_sig(&corpus.join(n)).unwrap_or_else(|| "-".to_string());
    Some(format!(
        "{}|{schema}|{}|{}|{}|{}|{token}",
        tks_search::bin::code_key(),
        stat("seed.json"),
        stat("registry_log.jsonl"),
        stat("manifest.json"),
        stat("docs")
    ))
}

fn seed_mark(store: &dyn Store) -> Option<String> {
    store
        .query(
            "SELECT stat FROM sqlite_stat1 WHERE tbl = ? AND idx IS NULL",
            &[json!(SEED_MARK)],
        )
        .ok()?
        .first()
        .and_then(|r| row_str(r, "stat").map(str::to_string))
}

/// [`seed`] unless nothing it reads changed since the last seed of this database (LV-1): the seed is idempotent, so a second one
/// over the same database and the same files writes the same rows again. Those no-op writes are not free: they fire the change
/// counters of `entities`, `entity_aliases` and `clarifications` and touch the database files, which invalidates every read cache of
/// every process, and the replay of the whole registry log costs about 0.2 s on the live workspace. A writable open that seeds records
/// the key after its seed, in the same unit of work, so a write by another process in between cannot be mistaken for seeded.
/// Returns whether it seeded.
///
/// # Errors
/// The errors of [`seed`] and of the store.
pub fn seed_if_changed(store: &dyn Store, corpus: &Path) -> Result<bool> {
    if let Some(k) = seed_key(store, corpus)
        && seed_mark(store).as_deref() == Some(k.as_str())
    {
        return Ok(false);
    }
    in_transaction(store, || {
        seed(store, corpus)?;
        if let Some(k) = seed_key(store, corpus) {
            store.execute(
                "DELETE FROM sqlite_stat1 WHERE tbl = ? AND idx IS NULL",
                &[json!(SEED_MARK)],
            )?;
            store.execute(
                "INSERT INTO sqlite_stat1(tbl, idx, stat) VALUES (?, NULL, ?)",
                &[json!(SEED_MARK), json!(k)],
            )?;
        }
        Ok(())
    })?;
    Ok(true)
}

/// `seed._reverted_decision`: the `auto_decisions` row of a reverted automatic decision, in `state`, with the evidence it was made
/// on (what `undo` leaves in the live database). No clarification, alias or audit row: the decision has no effect.
fn reverted_decision(store: &dyn Store, ev: &Value, state: &str) -> Result<()> {
    let surface = need(ev, "surface")?;
    let key = text(ev, "surface_key").map_or_else(|| match_key(surface), str::to_string);
    let detail =
        py_json_dumps(&json!({"members": ev.get("members").cloned().unwrap_or_else(|| json!([surface]))}));
    store.insert_auto_decision(&AutoDecisionRow {
        decision_id: need(ev, "decision_id")?.to_string(),
        surface_key: key,
        surface: surface.to_string(),
        action: text(ev, "action").map(str::to_string),
        entity_id: text(ev, "entity_id").map(str::to_string),
        confidence: ev.get("confidence").and_then(Value::as_f64),
        evidence: json_or(ev.get("evidence"), json!([])),
        rule: json_or(ev.get("rule"), json!({})),
        created_at: need(ev, "decided_at")?.to_string(),
        state: state.into(),
        audit_id: text(ev, "audit_id").map(str::to_string),
        touched: json_or(ev.get("touched"), json!({})),
        detail: Some(detail),
    })?;
    Ok(())
}

/// A registry alias target is resolved through at most this many hops (`seed.ALIAS_CHAIN_CAP`).
pub const ALIAS_CHAIN_CAP: usize = 8;

fn alias_error(code: ErrorCode, message: String, line: i64, target: &str) -> Error {
    let mut e = Error::new(code, message);
    e.details = Some(json!({"line": line, "target": target}));
    e
}

/// `seed.canonical_entity`: the entity an `alias` event of the registry log applies to. `reference` itself when it is an entity
/// id, else the entity its surface resolves to (an alias, or the name of a merged surface), hop by hop with a cycle guard and a
/// depth cap. A target that resolves to nothing is `NOT_FOUND`, a cycle or a chain longer than `cap` is `INVALID_REQUEST`; both
/// name the log line and carry `details {line, target}`. The log itself is never touched.
pub fn canonical_entity(store: &dyn Store, reference: &str, line: i64, cap: usize) -> Result<String> {
    let mut seen: Vec<String> = Vec::new();
    let mut cur = reference.to_string();
    for _ in 0..=cap {
        if store.entity_type(&cur)?.is_some() {
            return Ok(cur);
        }
        if seen.contains(&cur) {
            let path = seen
                .iter()
                .map(String::as_str)
                .chain([cur.as_str()])
                .collect::<Vec<_>>()
                .join(" -> ");
            return Err(alias_error(
                ErrorCode::InvalidRequest,
                format!(
                    "registry_log.jsonl line {line}: alias target {} is part of an alias cycle ({path})",
                    py_repr_str(reference)
                ),
                line,
                reference,
            ));
        }
        seen.push(cur.clone());
        match store.resolve_entity(&cur)? {
            Some(next) => cur = next,
            None => {
                return Err(alias_error(
                    ErrorCode::NotFound,
                    format!(
                        "registry_log.jsonl line {line}: alias event names {}, which is neither an entity nor an alias or merged surface of one",
                        py_repr_str(reference)
                    ),
                    line,
                    reference,
                ));
            }
        }
    }
    Err(alias_error(
        ErrorCode::InvalidRequest,
        format!(
            "registry_log.jsonl line {line}: alias target {} needs more than {cap} hops to reach an entity",
            py_repr_str(reference)
        ),
        line,
        reference,
    ))
}

/// `seed._note_resolved`: the replay note of a resolved chain, one `entity_audit` row (`replay_alias_resolved`, old = the id the
/// event named, new = the entity it was applied to). The id is deterministic, so replaying twice or rebuilding writes it once.
fn note_resolved(store: &dyn Store, given: &str, canonical: &str) -> Result<()> {
    let id =
        stable_id("replay", &[Part::Str(given), Part::Str(canonical)], 24).map_err(|f| bad(f.message))?;
    store.execute(
        &store.dialect().insert_ignore(
            "entity_audit",
            &[
                "audit_id",
                "entity_id",
                "action",
                "old_value",
                "new_value",
                "created_at",
            ],
        ),
        &[
            json!(id),
            json!(canonical),
            json!("replay_alias_resolved"),
            json!(given),
            json!(canonical),
            json!("replayed"),
        ],
    )?;
    Ok(())
}

fn text<'a>(ev: &'a Value, k: &str) -> Option<&'a str> {
    ev.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn need<'a>(ev: &'a Value, k: &str) -> Result<&'a str> {
    ev.get(k)
        .and_then(Value::as_str)
        .ok_or_else(|| bad(format!("registry event has no {k}")))
}

/// Apply one registry event (the log line is unknown: 0, as the reference's default).
pub fn replay(store: &dyn Store, ev: &Value, raw: &str) -> Result<()> {
    replay_at(store, ev, raw, 0)
}

/// Apply the event of line `line` of the registry log.
pub fn replay_at(store: &dyn Store, ev: &Value, raw: &str, line: i64) -> Result<()> {
    let st = ev.get("status").and_then(Value::as_str);
    let mut eid = text(ev, "entity_id");
    let kind = text(ev, "kind");
    let canonical;
    match (st, eid, kind) {
        (Some("alias"), Some(e), _) => {
            // an alias of an alias (or of a merged surface) is applied to the entity itself
            canonical = canonical_entity(store, e, line, ALIAS_CHAIN_CAP)?;
            store.add_alias(&canonical, need(ev, "surface")?)?;
            if canonical != e {
                note_resolved(store, e, &canonical)?;
                eid = Some(&canonical); // the clarification row and the refs below point at the entity
            }
        }
        (Some("new_entity"), Some(e), Some(k)) => {
            let name = text(ev, "name").map_or_else(|| need(ev, "surface"), Ok)?;
            store.add_entity(e, k, name, &[need(ev, "surface")?.to_string()])?;
            if let Some(d) = text(ev, "definition") {
                store.set_definition(e, Some(d))?;
            }
        }
        (Some(s), _, _) if s.starts_with("auto_") => replay_auto(store, ev, raw)?,
        (Some("noise"), _, _) => store.add_ignore_surface(need(ev, "surface")?, "replayed")?,
        (Some("junk"), _, _) if text(ev, "claim_key").is_some() => {
            let ck = need(ev, "claim_key")?;
            let id = match text(ev, "event_id") {
                Some(i) => i.to_string(),
                None => stable_id("junk", &[Part::Str(ck)], 24).map_err(|f| bad(f.message))?,
            };
            store.add_junk_event(
                &id,
                ck,
                text(ev, "reason").unwrap_or(""),
                text(ev, "created_at").unwrap_or("replayed"),
            )?;
        }
        // a conflated entity split in two (tks.split, EV-8); an unspecific alias taken out (tks.alias_guard, G-5)
        (Some("split"), Some(_), _) if ev.get("new_entity_id").is_some_and(truthy) => {
            if let Some(m) = ev.as_object() {
                tks_registry::apply::apply_split(store, m, false)?;
            }
        }
        // two entities that name one thing merged (ent-dupes ED-2): the registry part only, rows were rebound live
        (Some("merge"), Some(_), _) if ev.get("into_entity_id").is_some_and(truthy) => {
            if let Some(m) = ev.as_object() {
                tks_registry::merge::apply_merge(store, m)?;
            }
        }
        (Some("alias_remove"), Some(_), _) => {
            if let Some(m) = ev.as_object() {
                tks_registry::apply::apply_alias_remove(store, m)?;
            }
        }
        (Some("retype"), Some(e), Some(k)) => {
            if let Some(old) = store.entity_type(e)?
                && old != k
            {
                store.retype_entity(e, k, Some("replayed"))?;
            }
        }
        _ => {}
    }
    if matches!(st, Some("alias" | "new_entity" | "noise"))
        && text(ev, "surface").is_some()
        && !ev.get("auto").is_some_and(truthy)
        && !ev.get("extra").is_some_and(truthy)
    {
        let surface = need(ev, "surface")?;
        let status = st.unwrap_or_default();
        let kind = if status == "new_entity" { kind } else { None };
        // PC-1: an alias event of a `people:` answer records the answer itself on the clarification (as the live decision does)
        let people: Option<String> = ev
            .get("people")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("+"));
        match people.filter(|p| !p.is_empty()) {
            Some(p) if status == "alias" => {
                store.replay_clarification_answer(surface, "people", None, Some(&p))?;
            }
            _ => store.replay_clarification_answer(surface, status, eid, kind)?,
        }
    }
    if let (Some(e), Some(refs)) = (eid, ev.get("external_refs").filter(|r| truthy(r)))
        && matches!(st, Some("alias" | "new_entity"))
    {
        replay_refs(store, e, refs, ev)?;
    }
    Ok(())
}

/// `lookups.replay_refs`: record the references that are not there yet (never overwrites a later `refresh --accept`).
fn replay_refs(store: &dyn Store, entity_id: &str, refs: &Value, ev: &Value) -> Result<()> {
    let have = store.external_ref_keys(entity_id)?;
    let at = ev.get("decided_at").and_then(Value::as_str).unwrap_or("replayed");
    for r in refs.as_array().map_or(&[][..], Vec::as_slice) {
        let source = r.get("source").and_then(Value::as_str).filter(|s| !s.is_empty());
        let id = r.get("id").filter(|v| truthy(v)).map(tks_core::pyval::py_str);
        let (Some(source), Some(id)) = (source, id) else {
            continue;
        };
        if have.contains(&(source.to_string(), id.clone())) {
            continue;
        }
        let snapshot = {
            const WATCHED: [&str; 4] = ["level", "manager_id", "org_head", "team"];
            let attrs = r.get("attrs").and_then(Value::as_object);
            let m: serde_json::Map<String, Value> = WATCHED
                .iter()
                .filter_map(|k| {
                    attrs
                        .and_then(|a| a.get(*k))
                        .map(|v| ((*k).to_string(), v.clone()))
                })
                .collect();
            Some(py_json_dumps(&Value::Object(m)))
        };
        store.upsert_external_ref(
            entity_id,
            source,
            &id,
            r.get("url").and_then(Value::as_str),
            r.get("as_of").and_then(Value::as_str),
            at,
            r.get("name").and_then(Value::as_str),
            snapshot.as_deref(),
        )?;
    }
    Ok(())
}

fn members_of(ev: &Value) -> Vec<String> {
    match ev.get("members") {
        Some(Value::Array(a)) if !a.is_empty() => {
            a.iter().filter_map(|m| m.as_str().map(str::to_string)).collect()
        }
        _ => vec![
            ev.get("surface")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        ],
    }
}

fn decision_id(
    key: &str,
    state: &str,
    action: Option<&str>,
    entity: Option<&str>,
    at: &str,
    detail: Option<&str>,
) -> String {
    let show = |o: Option<&str>| o.unwrap_or("None").to_string();
    sha256_hex(
        format!(
            "{key}|{state}|{}|{}|{at}|{}",
            show(action),
            show(entity),
            show(detail)
        )
        .as_bytes(),
    )[..16]
        .to_string()
}

fn json_or(v: Option<&Value>, empty: Value) -> Value {
    v.filter(|x| truthy(x)).cloned().unwrap_or(empty)
}

/// `autopromote.replay_event`: recreate what an auto-promotion event recorded (the `auto_decisions` row, the `review_audit` row
/// that makes `undo` work after a rebuild, the clarification status).
#[allow(clippy::too_many_lines)] // one function per event kind in the reference, kept together here
fn replay_auto(store: &dyn Store, ev: &Value, raw: &str) -> Result<()> {
    let st = ev.get("status").and_then(Value::as_str).unwrap_or_default();
    let surface = ev.get("surface").and_then(Value::as_str).unwrap_or_default();
    let key = text(ev, "surface_key").map_or_else(|| match_key(surface), str::to_string);
    match st {
        "auto_decision" => {
            let did = need(ev, "decision_id")?;
            let members = members_of(ev);
            let action = need(ev, "action")?;
            let entity = need(ev, "entity_id")?;
            let decided_at = need(ev, "decided_at")?;
            let detail = py_json_dumps(
                &json!({"members": ev.get("members").cloned().unwrap_or_else(|| json!([surface]))}),
            );
            store.insert_auto_decision(&AutoDecisionRow {
                decision_id: did.to_string(),
                surface_key: key.clone(),
                surface: need(ev, "surface")?.to_string(),
                action: Some(action.to_string()),
                entity_id: Some(entity.to_string()),
                confidence: ev.get("confidence").and_then(Value::as_f64),
                evidence: json_or(ev.get("evidence"), json!([])),
                rule: json_or(ev.get("rule"), json!({})),
                created_at: decided_at.to_string(),
                state: "auto".into(),
                audit_id: text(ev, "audit_id").map(str::to_string),
                touched: json_or(ev.get("touched"), json!({})),
                detail: Some(detail),
            })?;
            if let Some(audit) = text(ev, "audit_id") {
                let is_alias = action == "alias";
                let before_clar: serde_json::Map<String, Value> =
                    members.iter().map(|m| (match_key(m), Value::Null)).collect();
                let refs: Vec<Value> =
                    ev.get("external_refs")
                        .and_then(Value::as_array)
                        .map_or_else(Vec::new, |a| {
                            a.iter()
                                .map(|x| {
                                    json!([entity, x.get("source"), x.get("id").map(tks_core::pyval::py_str)])
                                })
                                .collect()
                        });
                let mut log_lines: Vec<Value> = ev
                    .get("log_lines")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                log_lines.push(json!(raw));
                let before = json!({
                    "clarifications": before_clar,
                    "aliases_added": if is_alias { members.iter().map(|m| json!([entity, m])).collect::<Vec<_>>() } else { vec![] },
                    "entity_created": if action == "new_entity" { json!({"entity_id": entity}) } else { Value::Null },
                    "ignore_added": [], "auto_states": {}, "external_refs_added": refs, "log_lines": log_lines,
                });
                let word = if is_alias { "alias" } else { "new" };
                store.insert_review_audit(
                    audit,
                    decided_at,
                    word,
                    &py_json_dumps(&json!(members)),
                    &format!("{word}:{entity}"),
                    &py_json_dumps(&before),
                    &py_json_dumps(&json!({"promoted": [], "bound": []})),
                )?;
            }
            for m in &members {
                store.mark_clarification_auto(m, entity, text(ev, "type"), decided_at)?;
            }
        }
        "auto_confirmed" => {
            let did = need(ev, "decision_id")?;
            store.execute(
                "UPDATE auto_decisions SET state='confirmed' WHERE decision_id=?",
                &[json!(did)],
            )?;
            for r in store.query(
                "SELECT a.audit_id, a.before_json FROM review_audit a JOIN auto_decisions d ON d.audit_id=a.audit_id \
                 WHERE d.decision_id=?",
                &[json!(did)],
            )? {
                let mut before: Value = tks_core::json::parse_str(row_str(&r, "before_json").unwrap_or("{}")).unwrap_or_else(|_| json!({}));
                let lines = before.get("log_lines").and_then(Value::as_array).cloned().unwrap_or_default();
                if !lines.iter().any(|l| l.as_str() == Some(raw)) {
                    let mut lines = lines;
                    lines.push(json!(raw));
                    before["log_lines"] = Value::Array(lines);
                    store.execute(
                        "UPDATE review_audit SET before_json=? WHERE audit_id=?",
                        &[json!(py_json_dumps(&before)), r["audit_id"].clone()],
                    )?;
                }
            }
            let detail = store
                .query(
                    "SELECT detail FROM auto_decisions WHERE decision_id=?",
                    &[json!(did)],
                )?
                .first()
                .and_then(|r| row_str(r, "detail").map(str::to_string))
                .unwrap_or_else(|| "{}".into());
            let members: Vec<String> =
                tks_core::json::parse_str(if detail.is_empty() { "{}" } else { &detail })
                    .ok()
                    .and_then(|d| d.get("members").and_then(Value::as_array).cloned())
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|x| x.as_str().map(match_key))
                    .collect();
            let new_status = if ev.get("action").and_then(Value::as_str) == Some("new_entity") {
                "new_entity"
            } else {
                "alias"
            };
            for m in store.query(
                "SELECT id, surface FROM clarifications WHERE status='auto' AND entity_id=? ORDER BY id",
                &[ev.get("entity_id").cloned().unwrap_or(Value::Null)],
            )? {
                if members.contains(&match_key(row_str(&m, "surface").unwrap_or_default())) {
                    store.execute(
                        "UPDATE clarifications SET status=? WHERE id=?",
                        &[json!(new_status), m["id"].clone()],
                    )?;
                }
            }
        }
        "auto_reverted" => {
            let did = need(ev, "decision_id")?;
            if store
                .query("SELECT 1 FROM auto_decisions WHERE decision_id=?", &[json!(did)])?
                .is_empty()
            {
                let at = need(ev, "decided_at")?;
                store.insert_auto_decision(&AutoDecisionRow {
                    decision_id: did.to_string(),
                    surface_key: key,
                    surface: need(ev, "surface")?.to_string(),
                    created_at: at.to_string(),
                    state: "reverted".into(),
                    evidence: json!([]),
                    rule: json!({}),
                    touched: json!({}),
                    ..Default::default()
                })?;
            } else {
                store.execute(
                    "UPDATE auto_decisions SET state='reverted' WHERE decision_id=?",
                    &[json!(did)],
                )?;
            }
        }
        "auto_flag" => {
            let state = need(ev, "state")?;
            if state != "auto_contradicted" {
                let at = need(ev, "decided_at")?;
                let detail = ev.get("detail").and_then(Value::as_str);
                let did = text(ev, "decision_id").map_or_else(
                    || decision_id(&key, state, None, None, at, detail),
                    str::to_string,
                );
                store.insert_auto_decision(&AutoDecisionRow {
                    decision_id: did,
                    surface_key: key,
                    surface: need(ev, "surface")?.to_string(),
                    confidence: ev.get("confidence").and_then(Value::as_f64),
                    evidence: json_or(ev.get("evidence"), json!([])),
                    rule: json_or(ev.get("rule"), json!({})),
                    created_at: at.to_string(),
                    state: state.to_string(),
                    touched: json!({}),
                    detail: detail.map(str::to_string),
                    ..Default::default()
                })?;
            } else if let Some(target) = text(ev, "target_decision_id") {
                store.execute(
                    "UPDATE auto_decisions SET state='auto_contradicted', detail=? WHERE decision_id=? AND state='auto'",
                    &[ev.get("detail").cloned().unwrap_or(Value::Null), json!(target)],
                )?;
            }
        }
        _ => {}
    }
    let _ = row_i64; // (kept for symmetry with the reference helpers)
    Ok(())
}
