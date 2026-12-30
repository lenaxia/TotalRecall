//! `run`: evaluate the groups that documents define and apply the ones over threshold, flag contradictions,
//! re-open auto decisions that later evidence contradicts, and keep the ledger. Port of `autopromote.run` and its helpers.

use crate::deps::{Hit, digest, key_of, nkey, scan_text};
use crate::evaluate::{GroupFacts, evaluate_group, fmt2, pair_score_of};
use crate::evidence::{hit_to_ev, load_scan, persist_scan, term_evidence_rows};
use crate::model::{Applied, Cfg, DocEntry, Docs, Ev, HELD_REASON, Report, Res, Result, RunOpts, internal};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap};
use std::io::Write;
use std::path::Path;
use tks_candidates::{LIKELY, POSSIBLE, make_form, most_frequent_counts, score_forms};
use tks_core::SortDyn;
use tks_core::ids::Part;
use tks_core::pyval::{py_json_dumps, py_repr_str};
use tks_matcher::Index;
use tks_store::{AutoDecisionRow, Row, Store, row_str, sha256_hex};
use tks_triage::{
    AnalyzeOpts, DecideOpts, TriageError, analyze, append_log_event, decide, log_lines, unique_id,
};
use tks_workspace::Workspace;

// ------------------------------------------------------------------------------------------------ decisions in the store

/// What `_insert_decision` takes (`None` / empty = absent).
#[derive(Debug, Clone, Default)]
pub struct NewDecision {
    pub decision_id: Option<String>,
    pub surface_key: String,
    pub surface: String,
    pub state: String,
    pub action: Option<String>,
    pub entity_id: Option<String>,
    pub confidence: Option<f64>,
    pub evidence: Vec<Value>,
    pub rule: Map<String, Value>,
    pub audit_id: Option<String>,
    pub touched: Map<String, Value>,
    pub detail: Option<String>,
    pub decided_at: Option<String>,
    /// the registry-log directory the sequence of a generated id is read from (the workspace's `corpus_dir`)
    pub log_dir: Option<std::path::PathBuf>,
}

fn opt(o: Option<&str>) -> Part<'_> {
    o.map_or(Part::Null, Part::Str)
}

/// The registry-log line number the next appended event gets (`registry_next_seq`).
fn next_seq(log_dir: Option<&Path>) -> Result<u64> {
    let dir = log_dir.ok_or_else(|| {
        tks_core::Error::new(
            tks_core::ErrorCode::InvalidRequest,
            "no registry log directory: pass log_dir (the workspace's corpus_dir)",
        )
    })?;
    Ok(tks_workspace::registry::next_seq(dir)? as u64)
}

/// `decision_id_for`: `d2-<sequence, 8 digits>-<24 hex>` (D90). The sequence is the registry-log line number of the decision's
/// event, the hash covers the canonical content of the decision (no clock, no pid). Ids written before D90 (16 hex characters)
/// are read and replayed as they are. Orders by sequence ([`Dialect::decision_order`]).
#[allow(clippy::too_many_arguments)] // the reference's signature: one positional argument per hashed field
pub fn decision_id_for(
    seq: u64,
    surface_key: &str,
    state: &str,
    action: Option<&str>,
    entity_id: Option<&str>,
    detail: Option<&str>,
    confidence: Option<f64>,
    evidence: &Value,
) -> Result<String> {
    use tks_core::ids::stable_hex;
    let body = tks_core::pyval::py_json_dumps_sorted(evidence);
    let conf = confidence.map(fmt2);
    let hex = stable_hex(
        "d2",
        &[
            Part::Str(surface_key),
            Part::Str(state),
            opt(action),
            opt(entity_id),
            opt(detail),
            conf.as_deref().map_or(Part::Null, Part::Str),
            Part::Str(&body),
        ],
        24,
    )
    .map_err(|f| tks_core::Error::new(tks_core::ErrorCode::Internal, f.message))?;
    Ok(format!("d2-{seq:08}-{hex}"))
}

/// `_insert_decision`: insert one `auto_decisions` row. A given `decision_id` (a replayed event, a held row) is kept; otherwise
/// the id comes from the content and the sequence of the event about to be appended (`decision_id_for`). `decided_at` is
/// metadata only. A registry-log replay recreates the SAME row (`INSERT OR IGNORE`: idempotent).
pub fn insert_decision(store: &dyn Store, d: &NewDecision) -> Result<String> {
    let decided_at = d
        .decided_at
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| store.now_iso());
    let did = match d.decision_id.clone().filter(|s| !s.is_empty()) {
        Some(x) => x,
        None => decision_id_for(
            next_seq(d.log_dir.as_deref())?,
            &d.surface_key,
            &d.state,
            d.action.as_deref(),
            d.entity_id.as_deref(),
            d.detail.as_deref(),
            d.confidence,
            &Value::Array(d.evidence.clone()),
        )?,
    };
    store.insert_auto_decision(&AutoDecisionRow {
        decision_id: did.clone(),
        surface_key: d.surface_key.clone(),
        surface: d.surface.clone(),
        action: d.action.clone(),
        entity_id: d.entity_id.clone(),
        confidence: d.confidence,
        evidence: Value::Array(d.evidence.clone()),
        rule: Value::Object(d.rule.clone()),
        created_at: decided_at,
        state: d.state.clone(),
        audit_id: d.audit_id.clone(),
        touched: Value::Object(d.touched.clone()),
        detail: d.detail.clone(),
    })?;
    Ok(did)
}

/// `_drop_held`.
pub fn drop_held(store: &dyn Store, keys: &[String]) -> Result<()> {
    for k in keys {
        store.execute(
            "DELETE FROM auto_decisions WHERE surface_key=? AND state='held'",
            &[json!(k)],
        )?;
    }
    Ok(())
}

/// `_record_held`: one `held` row per group and evidence set (idempotent). Derived data: no log event, nothing replayed.
pub fn record_held(
    store: &dyn Store,
    keys: &[String],
    head: &str,
    members: &[String],
    r: &Res,
) -> Result<()> {
    drop_held(store, keys)?;
    let ev = tks_core::pyval::py_json_dumps_sorted(&Value::Array(r.evidence.clone()));
    let first = keys.first().cloned().unwrap_or_default();
    let did = sha256_hex(format!("{first}|held|{HELD_REASON}|{ev}").as_bytes())[..16].to_string();
    let mut rule = r.rule.clone();
    rule.insert("held".into(), json!(HELD_REASON));
    rule.insert("sources".into(), json!(r.held_sources));
    rule.insert("trust".into(), json!(r.held_trust));
    rule.insert("members".into(), json!(members));
    insert_decision(
        store,
        &NewDecision {
            decision_id: Some(did),
            surface_key: first,
            surface: head.to_string(),
            state: "held".into(),
            action: Some("new_entity".into()),
            confidence: Some(r.confidence),
            evidence: r.evidence.clone(),
            rule,
            detail: Some(HELD_REASON.into()),
            ..NewDecision::default()
        },
    )?;
    Ok(())
}

/// `_flag_event`: the registry event of a flag (`contradicted` / `auto_contradicted`).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn flag_event(
    did: &str,
    key: &str,
    surface: &str,
    state: &str,
    conf: Option<f64>,
    evidence: &Value,
    rule: &Value,
    detail: &str,
    decided_at: &str,
    target: Option<&str>,
) -> Value {
    json!({"status": "auto_flag", "state": state, "surface": surface, "surface_key": key, "decision_id": did,
           "target_decision_id": target, "confidence": conf, "evidence": evidence, "rule": rule, "detail": detail,
           "decided_at": decided_at})
}

fn parse_json(text: Option<&str>, default: Value) -> Value {
    match text.filter(|t| !t.is_empty()) {
        Some(t) => tks_core::json::parse_str(t).unwrap_or(default),
        None => default,
    }
}

fn safe_query(store: &dyn Store, table: &str, sql: &str, params: &[Value]) -> Result<Vec<Row>> {
    if store.has_table(table)? {
        store.query(sql, params)
    } else {
        Ok(Vec::new())
    }
}

fn auto_states(store: &dyn Store, key: &str) -> Result<BTreeSet<String>> {
    Ok(safe_query(
        store,
        "auto_decisions",
        "SELECT state FROM auto_decisions WHERE surface_key=?",
        &[json!(key)],
    )?
    .iter()
    .filter_map(|r| row_str(r, "state").map(str::to_string))
    .collect())
}

// ------------------------------------------------------------------------------------------------ documents

/// A JSON object read in FILE order (`serde_json::Map` sorts its keys): Python's `json.loads` keeps the order of the manifest, and
/// the order of the documents decides which of several equally strong evidence rows comes first.
struct Ordered(Vec<(String, Value)>);

impl<'de> serde::Deserialize<'de> for Ordered {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = Ordered;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON object")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut m: A,
            ) -> std::result::Result<Ordered, A::Error> {
                let mut out: Vec<(String, Value)> = Vec::new();
                while let Some((k, v)) = m.next_entry::<String, Value>()? {
                    // a repeated key keeps its first position and takes the last value (a Python dict)
                    match out.iter_mut().find(|(have, _)| *have == k) {
                        Some(slot) => slot.1 = v,
                        None => out.push((k, v)),
                    }
                }
                Ok(Ordered(out))
            }
        }
        d.deserialize_map(V)
    }
}

/// `docs_from_manifest(only, ws)`: `{doc_id: (text, meta)}` from the corpus manifest of the workspace, in manifest file order
/// (empty when there is no readable manifest; a document whose file cannot be read is left out).
#[must_use]
pub fn docs_from_manifest(ws: &Workspace, only: Option<&[String]>) -> Docs {
    let Ok(text) = std::fs::read_to_string(ws.manifest_path()) else {
        return Vec::new();
    };
    let Ok(Ordered(man)) = serde_json::from_str::<Ordered>(&text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (d, meta) in man {
        if only.is_some_and(|o| !o.is_empty() && !o.contains(&d)) {
            continue;
        }
        if let Ok(body) = tks_engine::extract::doc_text(ws, &meta) {
            out.push((d, DocEntry { text: body, meta }));
        }
    }
    out
}

// ------------------------------------------------------------------------------------------------ the run

struct Scanned {
    doc: String,
    hits: Vec<Hit>,
    digest: String,
    ftype: Option<String>,
}

/// `T.analyze(store)` of the reference, with the default options.
fn analyze_default(store: &dyn Store) -> Result<tks_triage::State> {
    analyze(store, &AnalyzeOpts::default())
}

fn at_time(store: &dyn Store) -> String {
    store.now_iso()
}

/// `run(store, ...)`: evaluate affected groups and (unless `dry_run`) apply the ones over threshold. A real run is ONE
/// transaction (D90): the decisions, their registry-log lines, the scan evidence and the ledger are written together or, when
/// anything fails, not at all (the log is restored too), and the next run evaluates the same documents again.
pub fn run(store: &dyn Store, ws: &Workspace, o: &RunOpts<'_>, out: &mut dyn Write) -> Result<Report> {
    if o.dry_run {
        return run_unit(store, ws, o, out);
    }
    tks_store::in_transaction(store, || run_unit(store, ws, o, out))
}

#[allow(clippy::too_many_lines, clippy::many_single_char_names)]
fn run_unit(store: &dyn Store, ws: &Workspace, o: &RunOpts<'_>, out: &mut dyn Write) -> Result<Report> {
    let log_dir: Option<&Path> = o.log_dir.or(Some(ws.corpus_dir.as_path()));
    let docs = &o.docs;
    let pol = &ws.policies.auto_promotion;
    let mc = o.min_confidence.unwrap_or(0.0);
    let cfg = Cfg {
        alias_threshold: o.alias_threshold.unwrap_or(pol.min_confidence_alias).max(mc),
        new_threshold: o.new_threshold.unwrap_or(pol.min_confidence_entity).max(mc),
        min_docs_new: pol.min_agreeing_documents,
    };
    let doc_map: HashMap<&str, &DocEntry> = docs.iter().map(|(d, e)| (d.as_str(), e)).collect();
    let meta_type = |doc: &str| -> Option<String> { doc_map.get(doc).and_then(|d| d.doc_type()) };

    // ---- 1. evidence: scan changed docs, reuse persisted rows for the others
    let ledger: HashMap<(String, String), String> = safe_query(
        store,
        "auto_ledger",
        "SELECT doc, source, digest FROM auto_ledger ORDER BY doc, source",
        &[],
    )?
    .iter()
    .map(|r| {
        (
            (
                row_str(r, "doc").unwrap_or_default().to_string(),
                row_str(r, "source").unwrap_or_default().to_string(),
            ),
            row_str(r, "digest").unwrap_or_default().to_string(),
        )
    })
    .collect();
    let mut changed: BTreeSet<String> = BTreeSet::new();
    let mut scanned: Vec<Scanned> = Vec::new();
    for (doc, de) in docs {
        let dg = digest(&de.text);
        if ledger.get(&(doc.clone(), "scan".to_string())) != Some(&dg) {
            changed.insert(doc.clone());
            scanned.push(Scanned {
                doc: doc.clone(),
                hits: scan_text(&de.text),
                digest: dg,
                ftype: de.doc_type(),
            });
        }
    }
    let te = term_evidence_rows(store)?;
    let mut te_docs: Vec<(String, Vec<&Ev>)> = Vec::new();
    for e in &te {
        match te_docs.iter_mut().find(|(d, _)| *d == e.doc) {
            Some((_, v)) => v.push(e),
            None => te_docs.push((e.doc.clone(), vec![e])),
        }
    }
    let mut te_digests: Vec<(String, String)> = Vec::new();
    for (d, es) in &te_docs {
        let mut rows: Vec<(String, String, String)> = es
            .iter()
            .map(|x| {
                (
                    x.term_norm.clone(),
                    x.definition.clone().unwrap_or_default(),
                    x.quote.clone(),
                )
            })
            .collect();
        rows.sort_dyn();
        let v: Vec<Value> = rows.iter().map(|(a, b, c)| json!([a, b, c])).collect();
        let dg = digest(&py_json_dumps(&Value::Array(v)));
        if ledger.get(&(d.clone(), "term_evidence".to_string())) != Some(&dg) {
            changed.insert(d.clone());
        }
        te_digests.push((d.clone(), dg));
    }
    let scanned_names: BTreeSet<&str> = scanned.iter().map(|s| s.doc.as_str()).collect();
    let persisted = if store.has_table("scan_evidence")? {
        load_scan(store)?
    } else {
        Vec::new()
    };
    let mut evidence: Vec<Ev> = persisted
        .into_iter()
        .filter(|e| !scanned_names.contains(e.doc.as_str()))
        .collect();
    for s in &scanned {
        for h in &s.hits {
            evidence.push(hit_to_ev(h, &s.doc, s.ftype.as_deref()));
        }
    }
    evidence.extend(te.iter().cloned());
    let affected_docs: Option<BTreeSet<String>> = match &o.only_docs {
        Some(only) if !only.is_empty() => Some(only.iter().cloned().collect()),
        _ if o.full => None,
        _ => Some(changed.clone()),
    };
    let mut by_norm: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, e) in evidence.iter().enumerate() {
        by_norm.entry(e.term_norm.as_str()).or_default().push(i);
    }
    // ---- 2. groups with evidence
    let mut report = Report {
        dry_run: o.dry_run,
        scanned_docs: {
            let mut v: Vec<String> = scanned.iter().map(|s| s.doc.clone()).collect();
            v.sort_dyn();
            v
        },
        changed_docs: changed.iter().cloned().collect(),
        ..Report::default()
    };
    let mut st = if !by_norm.is_empty()
        || !safe_query(
            store,
            "auto_decisions",
            "SELECT 1 FROM auto_decisions WHERE state='auto' LIMIT 1",
            &[],
        )?
        .is_empty()
    {
        Some(analyze_default(store)?)
    } else {
        None
    };
    if let Some(st) = st.as_mut() {
        for gi in 0..st.groups.len() {
            let group = st.groups[gi].clone();
            let g = &group;
            let mut gev: Vec<Ev> = Vec::new();
            for k in &g.keys {
                let entry = st.pool.get(k).ok_or_else(|| internal(format!("KeyError: {k}")))?;
                let head = most_frequent_counts(entry.forms.iter().map(|(f, n)| (f.as_str(), *n)))
                    .unwrap_or_default();
                let fk = nkey(&head);
                if let Some(ix) = by_norm.get(fk.as_str()) {
                    gev.extend(ix.iter().map(|i| evidence[*i].clone()));
                }
            }
            if let Some(aff) = &affected_docs {
                let touched: BTreeSet<&str> = gev
                    .iter()
                    .map(|e| e.doc.as_str())
                    .chain(g.docs.iter().map(String::as_str))
                    .collect();
                if !touched.iter().any(|d| aff.contains(*d)) {
                    continue;
                }
            }
            if gev.is_empty() {
                continue;
            }
            report.evaluated.push(g.head.clone());
            let mut states: BTreeSet<String> = BTreeSet::new();
            for k in &g.keys {
                states.extend(auto_states(store, k)?);
            }
            if states.contains("reverted") || states.contains("confirmed") {
                report
                    .skipped
                    .push((g.head.clone(), "previously reverted/confirmed by a human".into()));
                continue;
            }
            let facts = GroupFacts {
                keys: &g.keys,
                type_guess: &g.type_guess,
                head: &g.head,
                members: &g.members,
            };
            tks_core::failpoint::hit("autopromote.evaluate_group")?;
            let mut r = evaluate_group(store, &st.idx, &facts, &gev, &meta_type, &cfg)?;
            r.surface.clone_from(&g.head);
            r.group.clone_from(&g.members);
            let first_key = g.keys.first().cloned().unwrap_or_default();
            if r.status == "contradicted" {
                report.flagged.push(r.clone());
                let detail = r.reason.clone();
                if !o.dry_run {
                    let seen = store.query(
                        "SELECT detail FROM auto_decisions WHERE surface_key=? AND state='contradicted' ORDER BY decision_id",
                        &[json!(first_key)],
                    )?;
                    if !seen.iter().any(|s| row_str(s, "detail") == Some(detail.as_str())) {
                        let at = at_time(store);
                        let did = insert_decision(
                            store,
                            &NewDecision {
                                surface_key: first_key.clone(),
                                surface: g.head.clone(),
                                state: "contradicted".into(),
                                confidence: Some(r.confidence),
                                evidence: r.evidence.clone(),
                                rule: r.rule.clone(),
                                detail: Some(detail.clone()),
                                decided_at: Some(at.clone()),
                                log_dir: log_dir.map(Path::to_path_buf),
                                ..NewDecision::default()
                            },
                        )?;
                        log_lines(
                            log_dir,
                            &[flag_event(
                                &did,
                                &first_key,
                                &g.head,
                                "contradicted",
                                Some(r.confidence),
                                &Value::Array(r.evidence.clone()),
                                &Value::Object(r.rule.clone()),
                                &detail,
                                &at,
                                None,
                            )],
                            Some(store),
                        )?;
                    }
                }
                continue;
            }
            if r.status != "held" && !o.dry_run {
                drop_held(store, &g.keys)?; // stale: the evidence changed, or the group is decided below
            }
            if r.status == "held" {
                report.held.push(r.clone());
                report.skipped.push((g.head.clone(), r.reason.clone()));
                if !o.dry_run {
                    record_held(store, &g.keys, &g.head, &g.members, &r)?;
                }
                continue;
            }
            if r.status == "blocked" || r.status == "below" {
                report.skipped.push((g.head.clone(), r.reason.clone()));
                if r.status == "below" && r.confidence != 0.0 {
                    let mut c = r.clone();
                    c.applied = Some(false);
                    report.candidates.push(c);
                }
                continue;
            }
            let mut cand = r.clone();
            cand.applied = Some(false);
            report.candidates.push(cand);
            if o.dry_run {
                continue;
            }
            let etype = r.etype.clone().unwrap_or_default();
            let is_alias = r.action.as_deref() == Some("alias");
            let mut d = if is_alias {
                json!({"action": "alias", "entity_id": r.entity_id})
            } else {
                let base = r
                    .slug
                    .clone()
                    .filter(|s| !s.is_empty())
                    .or_else(|| r.expansion.clone().filter(|s| !s.is_empty()))
                    .unwrap_or_else(|| g.head.clone());
                json!({"action": "new", "type": etype, "entity_id": unique_id(store, &base)?,
                       "definition": r.definition, "name": r.name,
                       "extra_aliases": r.expansion.iter().filter(|s| !s.is_empty()).collect::<Vec<_>>()})
            };
            if let Some(ext) = r.external.first() {
                d["external_ref"] = ext.clone();
            }
            let res = match decide(
                store,
                &g.members,
                &d,
                &DecideOpts {
                    source: "auto",
                    actor: Some("auto"),
                    log_dir,
                    type_guess: Some(&etype),
                    dry_run: false,
                    auto: true,
                },
            ) {
                Ok(v) => v,
                Err(TriageError::Decision(e)) => {
                    report.skipped.push((g.head.clone(), format!("conflict: {e}")));
                    continue;
                }
                Err(TriageError::Store(e)) => return Err(e),
            };
            // the decision made an entity / aliases: later groups must see them (row 26, D90)
            st.idx = Index::new(&tks_engine::registry::matcher_registry(store)?);
            let eff = res.get("effects").cloned().unwrap_or(Value::Null);
            let list = |k: &str, f: &str| -> Vec<Value> {
                eff.get(k)
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .map(|x| x.get(f).cloned().unwrap_or(Value::Null))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let res_eid = res
                .get("entity_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let audit_id = res
                .get("audit_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let mut touched = Map::new();
            touched.insert("facts".into(), Value::Array(list("promoted", "fact")));
            touched.insert("records".into(), Value::Array(list("bound", "rec")));
            touched.insert(
                "entity".into(),
                if is_alias { Value::Null } else { json!(res_eid) },
            );
            let at = at_time(store);
            let members: Vec<String> = res
                .get("forms")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let act = if is_alias { "alias" } else { "new_entity" };
            let did = insert_decision(
                store,
                &NewDecision {
                    surface_key: first_key.clone(),
                    surface: g.head.clone(),
                    state: "auto".into(),
                    action: Some(act.into()),
                    entity_id: Some(res_eid.clone()),
                    confidence: Some(r.confidence),
                    evidence: r.evidence.clone(),
                    rule: r.rule.clone(),
                    audit_id: Some(audit_id.clone()),
                    touched: touched.clone(),
                    detail: Some(py_json_dumps(&json!({"members": members}))),
                    decided_at: Some(at.clone()),
                    log_dir: log_dir.map(Path::to_path_buf),
                    ..NewDecision::default()
                },
            )?;
            // the log line that lets a rebuilt database recreate provenance, evidence and the undo trail
            let mut ev = json!({
                "status": "auto_decision", "surface": g.head, "surface_key": first_key, "members": members,
                "action": act, "entity_id": res_eid, "type": if is_alias { Value::Null } else { json!(etype) },
                "confidence": r.confidence, "rule": r.rule, "evidence": r.evidence, "decided_at": at,
                "decision_id": did, "audit_id": audit_id, "touched": touched,
                "log_lines": res.get("log_lines").cloned().unwrap_or_else(|| json!([]))});
            if r.sources.as_ref().is_some_and(|s| !s.is_empty()) {
                ev["sources"] = json!(r.sources);
                ev["external_refs"] =
                    Value::Array(r.external.iter().map(tks_triage::decide::ref_event).collect());
            }
            append_log_event(store, &audit_id, &ev, log_dir)?;
            if let Some(c) = report.candidates.last_mut() {
                c.applied = Some(true);
            }
            let promoted = res.get("promoted").and_then(Value::as_i64).unwrap_or(0);
            let owners = res.get("owners").and_then(Value::as_i64).unwrap_or(0);
            report.applied.push(Applied {
                res: r,
                decision_id: did,
                audit_id,
                promoted,
                owners,
                entity_id: res_eid,
            });
        }
        // ---- 3. re-evaluate existing auto decisions against (new) evidence
        let live = safe_query(
            store,
            "auto_decisions",
            &format!(
                "SELECT * FROM auto_decisions WHERE state='auto' ORDER BY {}",
                store.dialect().decision_order(false)
            ),
            &[],
        )?;
        for dec in &live {
            let surface = row_str(dec, "surface").unwrap_or_default();
            let fk = nkey(surface);
            let evs: Vec<&Ev> = by_norm
                .get(fk.as_str())
                .map(|ix| ix.iter().map(|i| &evidence[*i]).collect())
                .unwrap_or_default();
            if let Some(aff) = &affected_docs
                && !evs.iter().any(|e| aff.contains(&e.doc))
            {
                continue;
            }
            if let Some(why) = contradicts_decision(store, &st.idx, dec, &evs)? {
                report.reevaluated.push((surface.to_string(), why.clone()));
                if !o.dry_run {
                    let did0 = row_str(dec, "decision_id").unwrap_or_default();
                    store.execute(
                        "UPDATE auto_decisions SET state='auto_contradicted', detail=? WHERE decision_id=?",
                        &[json!(why), json!(did0)],
                    )?;
                    let at = at_time(store);
                    let fid = sha256_hex(format!("{did0}|{why}").as_bytes())[..16].to_string();
                    log_lines(
                        log_dir,
                        &[flag_event(
                            &fid,
                            row_str(dec, "surface_key").unwrap_or_default(),
                            surface,
                            "auto_contradicted",
                            dec.get("confidence").and_then(Value::as_f64),
                            &parse_json(row_str(dec, "evidence_json"), json!([])),
                            &parse_json(row_str(dec, "rule_json"), json!({})),
                            &why,
                            &at,
                            Some(did0),
                        )],
                        Some(store),
                    )?;
                }
            }
        }
    }
    // ---- 4. ledger
    if !o.dry_run {
        let upsert = store.dialect().upsert(
            "auto_ledger",
            &["doc", "source", "digest", "evaluated_at"],
            &["doc", "source"],
        );
        for s in &scanned {
            persist_scan(store, &s.doc, &s.hits, s.ftype.as_deref())?;
            store.execute(
                &upsert,
                &[
                    json!(s.doc),
                    json!("scan"),
                    json!(s.digest),
                    json!(at_time(store)),
                ],
            )?;
        }
        for (d, dg) in &te_digests {
            store.execute(
                &upsert,
                &[json!(d), json!("term_evidence"), json!(dg), json!(at_time(store))],
            )?;
        }
    }
    if !o.quiet
        && (!report.applied.is_empty()
            || !report.flagged.is_empty()
            || !report.reevaluated.is_empty()
            || !report.held.is_empty()
            || o.dry_run)
    {
        print_run(&report, out).map_err(|e| internal(format!("write report: {}", e.kind())))?;
    }
    Ok(report)
}

/// `_idx_entity`: `(name, type_id)` of `eid` as the matcher index sees it; never fails (row 26, D90): an id the index does not
/// know is read from the store, and an id the store does not know either is a `Concept` named like its id.
pub(crate) fn idx_entity(store: &dyn Store, idx: &Index, eid: &str) -> Result<(String, String)> {
    if let Some(pos) = idx.position(eid) {
        return Ok((idx.entities[pos].name.clone(), idx.entities[pos].type_id.clone()));
    }
    if let Some(row) = store.entity_row(eid)? {
        return Ok((
            row_str(&row, "name").unwrap_or(eid).to_string(),
            row_str(&row, "type_id").unwrap_or("Concept").to_string(),
        ));
    }
    Ok((eid.to_string(), "Concept".to_string()))
}

/// `_score_vs_entity`: matcher score of `phrase` against the entity an auto decision bound to, WITHOUT the aliases that the
/// decision itself added (otherwise an acronym alias would vouch for any phrase with those initials).
fn score_vs_entity(store: &dyn Store, idx: &Index, dec: &Row, phrase: &str) -> Result<f64> {
    let detail = parse_json(row_str(dec, "detail"), json!({}));
    let own: BTreeSet<String> = match detail.get("members").and_then(Value::as_array) {
        Some(m) => m.iter().filter_map(Value::as_str).map(key_of).collect(),
        None => std::iter::once(key_of(row_str(dec, "surface").unwrap_or_default())).collect(),
    };
    let eid = row_str(dec, "entity_id").unwrap_or_default();
    let (ent_name, ent_type) = idx_entity(store, idx, eid)?;
    let mut forms: BTreeSet<String> = BTreeSet::new();
    forms.insert(eid.to_string());
    forms.insert(ent_name);
    for r in store.query(
        "SELECT alias FROM entity_aliases WHERE entity_id=? ORDER BY alias",
        &[json!(eid)],
    )? {
        forms.insert(row_str(&r, "alias").unwrap_or_default().to_string());
    }
    let sf = make_form(phrase);
    let person = ent_type == "Person";
    let mut best = 0.0_f64;
    for f in &forms {
        if own.contains(&key_of(f)) {
            continue;
        }
        best = best.max(score_forms(&sf, &make_form(f), &idx.weights, person, person).0);
    }
    Ok(best)
}

/// `_contradicts_decision`: later evidence that disagrees with an existing auto decision (never changes it silently).
fn contradicts_decision(store: &dyn Store, idx: &Index, dec: &Row, evs: &[&Ev]) -> Result<Option<String>> {
    let action = row_str(dec, "action").unwrap_or_default();
    let entity_id = row_str(dec, "entity_id").filter(|s| !s.is_empty());
    for e in evs {
        if let Some(exp) = e.exp() {
            if action == "alias" {
                let sc = score_vs_entity(store, idx, dec, exp)?;
                if sc < POSSIBLE {
                    return Ok(Some(format!(
                        "{} says {} stands for {}, which does not match {} (auto bound it there)",
                        e.doc,
                        py_repr_str(&e.term),
                        py_repr_str(exp),
                        entity_id.unwrap_or("None")
                    )));
                }
            }
            if action == "new_entity" {
                let prior = parse_json(row_str(dec, "evidence_json"), json!([]));
                let exps: BTreeSet<String> = prior
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|p| p.get("expansion").and_then(Value::as_str))
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                if !exps.is_empty()
                    && exps.iter().all(|x| {
                        pair_score_of(exp, x) < LIKELY && !crate::deps::expansions_equivalent(exp, x)
                    })
                {
                    return Ok(Some(format!(
                        "{} expands {} as {}, auto created it from {}",
                        e.doc,
                        py_repr_str(&e.term),
                        py_repr_str(exp),
                        tks_core::pyval::py_repr(&json!(exps.iter().collect::<Vec<_>>()))
                    )));
                }
            }
        }
        let et = match entity_id {
            Some(id) => store.entity_type(id)?,
            None => None,
        };
        if let (Some(k), Some(et)) = (e.kind(), et)
            && k != "Concept"
            && k != et
            && action == "new_entity"
        {
            return Ok(Some(format!(
                "{} describes {} as a {k}, auto created a {et}",
                e.doc,
                py_repr_str(&e.term)
            )));
        }
    }
    Ok(None)
}

/// `_print_run`.
pub fn print_run(report: &Report, out: &mut dyn Write) -> std::io::Result<()> {
    let tag = if report.dry_run { "DRY-RUN " } else { "" };
    writeln!(
        out,
        "{tag}auto: evaluated {} group(s); {} candidate(s), {} applied, {} contradicted, {} auto decision(s) re-opened",
        report.evaluated.len(),
        report.candidates.len(),
        report.applied.len(),
        report.flagged.len(),
        report.reevaluated.len()
    )?;
    for c in &report.candidates {
        if c.status == "promote" {
            let who = if c.action.as_deref() == Some("alias") {
                format!("alias -> {}", c.entity_id.as_deref().unwrap_or("None"))
            } else {
                format!("new {}", c.etype.as_deref().unwrap_or("None"))
            };
            writeln!(
                out,
                "  {tag}{} {} {who} confidence {}: {}",
                if c.applied == Some(true) {
                    "applied"
                } else {
                    "would apply"
                },
                py_repr_str(&c.surface),
                fmt2(c.confidence),
                c.reason
            )?;
        }
    }
    for h in &report.held {
        writeln!(
            out,
            "  {tag}held {}: {HELD_REASON} ({}, {})",
            py_repr_str(&h.surface),
            h.held_sources.join(", "),
            h.held_trust.join("/")
        )?;
    }
    for f in &report.flagged {
        writeln!(out, "  contradicted {}: {}", py_repr_str(&f.surface), f.reason)?;
    }
    for (s, why) in &report.reevaluated {
        writeln!(out, "  auto_contradicted {}: {why}", py_repr_str(s))?;
    }
    for a in &report.applied {
        writeln!(
            out,
            "    -> promoted {} fact(s), bound {} owner(s)",
            a.promoted, a.owners
        )?;
    }
    Ok(())
}

/// `after_ingest(store, doc_ids, log_dir)`: the hook for the end of `extract apply` / `commitments apply` / `passes reconcile`:
/// incremental, idempotent, never fails (a failure is reported on stderr and gives `None`). `ws.policies.auto_promotion.enabled`
/// = false (`TKS_AUTO=0`) switches it off.
pub fn after_ingest(
    store: &dyn Store,
    ws: &Workspace,
    doc_ids: Option<&[String]>,
    log_dir: Option<&Path>,
) -> Result<Option<Report>> {
    if !ws.policies.auto_promotion.enabled {
        return Ok(None);
    }
    let only: Option<Vec<String>> = doc_ids.filter(|d| !d.is_empty()).map(<[String]>::to_vec);
    let opts = RunOpts {
        docs: docs_from_manifest(ws, None),
        only_docs: only,
        log_dir,
        ..RunOpts::default()
    };
    let mut out = std::io::stdout();
    match run(store, ws, &opts, &mut out) {
        Ok(r) => Ok(Some(r)),
        Err(e) => {
            eprintln!("auto-promotion skipped: {}: {}", e.code, e.message);
            Ok(None)
        }
    }
}
