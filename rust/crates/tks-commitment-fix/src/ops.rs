//! plan / apply / undo / reapply, the review data (import-review, the review queue, its pack and answers) and the row digest of
//! `tks/commitment_fix.py`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use tks_core::CollectBTree;
use tks_core::SortDyn;

use serde_json::{Map, Value, json};
use tks_core::{Error, ErrorCode};
use tks_store::{Row, Store, in_transaction};
use tks_workspace::Workspace;

use crate::rules::{self, Change, DocCtx, doc_key, s, set_flag, st};
use crate::{
    ALL_RULES, COLUMNS, HEAD_PREFIX, HIDE_FLAGS, OPEN, RULE_FLAGS, UNDO_VERSION, VERSION, flags_of,
    hidden_reason, load_sidecar, sidecar_path,
};

type Res<T> = Result<T, Error>;

fn rule_flag(r: &str) -> Option<&'static str> {
    RULE_FLAGS.iter().find(|(k, _)| *k == r).map(|(_, v)| *v)
}

fn hide_flag(r: &str) -> &'static str {
    HIDE_FLAGS
        .iter()
        .find(|(k, _)| *k == r)
        .map_or("noise", |(_, v)| *v)
}

/// `_rows(store)`.
pub fn rows(store: &dyn Store) -> Res<Vec<Row>> {
    store.query("SELECT * FROM commitments ORDER BY rec_id", &[])
}

fn write_json(p: &Path, v: &Value) -> Res<()> {
    tks_tasks::json::write_json(p, v, &[]).map_err(|e| Error::new(ErrorCode::Internal, e.to_string()))
}

fn read_json(p: &Path) -> Option<Value> {
    std::fs::read_to_string(p)
        .ok()
        .and_then(|t| tks_core::json::parse_str(&t).ok())
}

/// The workspace owner of `ws` as the addressee rules see it.
fn owner_policy(ws: &Workspace) -> tks_asks::OwnerPolicy {
    tks_asks::OwnerPolicy {
        owner: ws.policies.owner.clone(),
        owner_roles: ws.policies.owner_roles.clone(),
    }
}

/// Every document of the manifest as the template rule reads it (RX-2; A9F-4 reads the same).
fn manifest_texts(ws: &Workspace, man: &Map<String, Value>) -> Vec<crate::template::DocText> {
    let mut texts: Vec<crate::template::DocText> = Vec::new();
    for (d, meta) in man {
        let Some(file) = meta.get("file").and_then(Value::as_str) else {
            continue;
        };
        let Ok(b) = std::fs::read(ws.corpus_dir.join("docs").join(file)) else {
            continue;
        };
        let text = tks_textnorm::decode_bytes(&b);
        let title = crate::template::title_of(d, meta.get("title").and_then(Value::as_str), &text);
        texts.push(crate::template::DocText {
            doc: d.clone(),
            title,
            text,
        });
    }
    texts
}

/// DP-3: rounds a plan runs at most (each round plans against the rows and sidecar the earlier rounds leave).
pub const PLAN_ROUNDS: usize = 6;

// --------------------------------------------------------------------------------------------- D58: a person's undo sticks

/// D58: the key of the corrections sidecar (`commitment_fixes.json`) that holds the rule corrections a person undid:
/// `{rec_id: [{rule, canonical?, evidence, at, undo_file}]}`. A plan leaves such a correction out while the row's evidence is
/// still `evidence` (the evidence the correction was planned on, as SG3-1's `before_json.evidence`); an apply of the correction
/// (a person re-applying it by hand, or a plan after the evidence changed) drops the mark. An older binary loads the sidecar by
/// its `corrections` and rewrites it from the loaded object, so it keeps this key (and plans the undone corrections again).
pub const UNDONE: &str = "undone";

/// D58: the key of an undo file that records, per corrected row, the rules of the correction and the evidence it was planned on.
pub const PLANNED_ON: &str = "planned_on";

/// D58: a rule of the planner (a correction the daily's post-pass or `fix plan` would plan again), not a review answer.
fn planner_rule(r: &str) -> bool {
    ALL_RULES.contains(&r) || r == "owner_name"
}

/// D58: the evidence a rule correction of a row is planned on: each document its rules read (the row's own document and, for a
/// copy, its canonical's), as `[doc, current revision or null, sha256 of the document file (16 hex) or null]`, and the row's
/// extracted words (`kind`, `text`, `quote`, `source_doc`). A new revision, an edited document file or a re-extracted row
/// changes it; the day a plan runs does not.
struct Evidence<'a> {
    store: &'a dyn Store,
    ws: &'a Workspace,
    man: Map<String, Value>,
    revisions: bool,
    docs: HashMap<String, Value>,
}

impl<'a> Evidence<'a> {
    fn new(store: &'a dyn Store, ws: &'a Workspace) -> Self {
        let man = read_json(&ws.corpus_dir.join("manifest.json"))
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        let revisions = store.has_table("documents").unwrap_or(false);
        Evidence {
            store,
            ws,
            man,
            revisions,
            docs: HashMap::new(),
        }
    }

    fn doc(&mut self, d: &str) -> Value {
        if let Some(v) = self.docs.get(d) {
            return v.clone();
        }
        let rev = if self.revisions {
            self.store
                .query(
                    "SELECT current_revision FROM documents WHERE doc_id=?",
                    &[json!(d)],
                )
                .ok()
                .and_then(|r| r.into_iter().next())
                .and_then(|r| r.get("current_revision").cloned())
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        let sha = self
            .man
            .get(d)
            .and_then(|m| m.get("file"))
            .and_then(Value::as_str)
            .and_then(|f| std::fs::read(self.ws.corpus_dir.join("docs").join(f)).ok())
            .map_or(Value::Null, |b| {
                json!(tks_store::sha256_hex(&b).chars().take(16).collect::<String>())
            });
        let v = json!([d, rev, sha]);
        self.docs.insert(d.to_string(), v.clone());
        v
    }

    fn of(&mut self, row: &Row, canonical: Option<&str>) -> Value {
        let d = doc_key(s(row, "source_doc").unwrap_or(""));
        let mut texts = vec![self.doc(&d)];
        if let Some(c) = canonical.filter(|c| !c.is_empty()) {
            let cd = self
                .store
                .query("SELECT source_doc FROM commitments WHERE rec_id=?", &[json!(c)])
                .ok()
                .and_then(|r| r.into_iter().next())
                .and_then(|r| s(&r, "source_doc").map(doc_key));
            if let Some(cd) = cd.filter(|cd| *cd != d) {
                texts.push(self.doc(&cd));
            }
        }
        let col = |k: &str| row.get(k).cloned().unwrap_or(Value::Null);
        json!({"texts": texts, "row": {"kind": col("kind"), "text": col("text"), "quote": col("quote"),
                                       "source_doc": col("source_doc")}})
    }
}

/// D58: the canonical a mark of `rule` is kept for: a copy's hide is undone for the row it was a copy of (a hide under another
/// canonical is another correction); other rules have none.
fn mark_canonical(rule: &str, canonical: Option<&str>) -> Value {
    match canonical.filter(|c| rule == "duplicate" && !c.is_empty()) {
        Some(c) => json!(c),
        None => Value::Null,
    }
}

/// D58: the corrections a person undid whose row's evidence is unchanged: `{rec_id: {rule: [canonical]}}`.
type Held = BTreeMap<String, BTreeMap<String, Vec<Value>>>;

fn held_marks(store: &dyn Store, ws: &Workspace, side: &Value) -> Res<Held> {
    let mut held = Held::new();
    let Some(marks) = side.get(UNDONE).and_then(Value::as_object) else {
        return Ok(held);
    };
    if marks.is_empty() {
        return Ok(held);
    }
    let mut ev = Evidence::new(store, ws);
    for (rid, ms) in marks {
        let Some(row) = store
            .query("SELECT * FROM commitments WHERE rec_id=?", &[json!(rid)])?
            .into_iter()
            .next()
        else {
            continue;
        };
        for m in ms.as_array().into_iter().flatten() {
            let Some(rule) = m.get("rule").and_then(Value::as_str) else {
                continue;
            };
            let canon = m.get("canonical").and_then(Value::as_str);
            if m.get("evidence") == Some(&ev.of(&row, canon)) {
                held.entry(rid.clone())
                    .or_default()
                    .entry(rule.to_string())
                    .or_default()
                    .push(m.get("canonical").cloned().unwrap_or(Value::Null));
            }
        }
    }
    Ok(held)
}

/// D58: the undo file's [`PLANNED_ON`]: per rule correction of `corr` whose row is stored (`rows`, before the apply), its planner
/// rules, its canonical and the evidence they were planned on (the row before the apply).
fn planned_on(
    store: &dyn Store,
    ws: &Workspace,
    corr: &Map<String, Value>,
    rows: &BTreeMap<String, Row>,
) -> Map<String, Value> {
    let mut out = Map::new();
    let mut ev = Evidence::new(store, ws);
    for (rid, e) in corr {
        let rl: Vec<Value> = e["rules"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r.as_str().is_some_and(planner_rule))
            .cloned()
            .collect();
        let Some(row) = rows.get(rid).filter(|_| !rl.is_empty()) else {
            continue;
        };
        let canon = e.get("canonical").and_then(Value::as_str);
        let mut p = json!({"rules": rl, "evidence": ev.of(row, canon)});
        if let Some(c) = canon {
            p["canonical"] = json!(c);
        }
        out.insert(rid.clone(), p);
    }
    out
}

/// D58: drop the marks of `side` for the rules of the corrections `corr` applies (an apply re-does what a person undid).
fn clear_marks(side: &mut Value, corr: &Map<String, Value>) {
    let Some(marks) = side.get_mut(UNDONE).and_then(Value::as_object_mut) else {
        return;
    };
    for (rid, e) in corr {
        let rules: Vec<&str> = e["rules"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if let Some(a) = marks.get_mut(rid).and_then(Value::as_array_mut) {
            a.retain(|m| {
                !m.get("rule")
                    .and_then(Value::as_str)
                    .is_some_and(|r| rules.contains(&r))
            });
        }
        if marks
            .get(rid)
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        {
            marks.shift_remove(rid);
        }
    }
    if marks.is_empty()
        && let Some(o) = side.as_object_mut()
    {
        o.shift_remove(UNDONE);
    }
}

/// `plan(store, ws, rules, docs, today)`: `{corrections: {rec_id: correction}, counts, rows, today}`; nothing is written.
///
/// DP-3 (rederive-drift D1): the plan is a fixed point. A rule's answer depends on the other rows (a copy hidden by rule
/// `duplicate` leaves the cross-document index, a correction moves a row into or out of another rule's reach), so one pass of the
/// rules can plan a correction whose effect makes the next pass plan another. The plan therefore runs round after round, each on
/// the rows and sidecar the earlier rounds leave (as `apply` would write them), until a round plans nothing ([`PLAN_ROUNDS`] at
/// most), and returns every round's corrections merged as `apply` merges a correction into the sidecar. Planning again after
/// applying it plans nothing.
pub fn plan(
    store: &dyn Store,
    ws: &Workspace,
    rules_on: &[&str],
    docs: Option<&[String]>,
    today: Option<chrono::NaiveDate>,
) -> Res<Value> {
    plan_scoped(store, ws, rules_on, docs, today, false)
}

/// DP-5 (the daily's fix scope): [`plan`] with `cross_all`: rule `duplicate` across documents compares every visible row of the
/// workspace, not only the rows of `docs`, and keeps a correction when the row or its canonical is a row of `docs` (an earlier
/// document restated by a run document, or a run document's row restated later; a hide an earlier run planned is split the same
/// way). The rules of one document still run on `docs` only. `cross_all` is false or `docs` is None: [`plan`].
pub fn plan_scoped(
    store: &dyn Store,
    ws: &Workspace,
    rules_on: &[&str],
    docs: Option<&[String]>,
    today: Option<chrono::NaiveDate>,
    cross_all: bool,
) -> Res<Value> {
    plan_opts(store, ws, rules_on, docs, today, cross_all, false)
}

/// [`plan_scoped`]; D58: a rule correction a person undid (`commitments fix undo`, the sidecar's [`UNDONE`] marks) is left out while
/// its row's evidence is the evidence it was planned on, and listed in `undone_kept` (`[{rec_id, rule}]`, only when not empty); a
/// different correction of the same row is planned as usual. `include_undone`: plan them anyway (a person re-applying by hand; the
/// apply drops their marks).
pub fn plan_opts(
    store: &dyn Store,
    ws: &Workspace,
    rules_on: &[&str],
    docs: Option<&[String]>,
    today: Option<chrono::NaiveDate>,
    cross_all: bool,
    include_undone: bool,
) -> Res<Value> {
    crate::check_sidecar(store, ws)?;
    let mut all = rows(store)?;
    let mut side = load_sidecar(&ws.corpus_out());
    let held = if include_undone {
        Held::new()
    } else {
        held_marks(store, ws, &side)?
    };
    let mut kept: BTreeSet<(String, String)> = BTreeSet::new();
    let mut total = Map::new();
    let mut last = Value::Null;
    for _ in 0..PLAN_ROUNDS {
        let p = plan_round(
            store,
            ws,
            rules_on,
            docs,
            today,
            all.clone(),
            &side,
            cross_all,
            &held,
            &mut kept,
        )?;
        let corr = p["corrections"].as_object().cloned().unwrap_or_default();
        last = p;
        if corr.is_empty() {
            break;
        }
        for r in &mut all {
            if let Some(e) = s(r, "rec_id").and_then(|id| corr.get(id)) {
                for (k, v) in e["set"].as_object().into_iter().flatten() {
                    r.insert(k.clone(), v.clone());
                }
            }
        }
        merge_corrections(&mut side, &corr);
        let mut t = json!({"corrections": total});
        merge_corrections(&mut t, &corr);
        total = t["corrections"].as_object().cloned().unwrap_or_default();
    }
    // a correction whose rounds cancel out is dropped (FR-2), unless it moves what the sidecar says the row is a copy of (a copy
    // shown again as another object's and hidden again as a restatement in its own document: `canonical` changes)
    let before = load_sidecar(&ws.corpus_out());
    total.retain(|rid, e| {
        let was = &before["corrections"][rid.as_str()];
        !is_no_op(e) || (e.get("canonical").is_some() && was.get("canonical") != e.get("canonical"))
    });
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for e in total.values() {
        for r in e["rules"].as_array().into_iter().flatten() {
            *counts.entry(r.as_str().unwrap_or("").to_string()).or_default() += 1;
        }
    }
    let mut out =
        json!({"corrections": total, "counts": counts, "rows": last["rows"], "today": last["today"]});
    if !kept.is_empty() {
        out["undone_kept"] = kept
            .iter()
            .map(|(rid, rule)| json!({"rec_id": rid, "rule": rule}))
            .collect();
    }
    Ok(out)
}

/// `apply`'s sidecar merge: each correction of `corr` into `side["corrections"]`; a later correction of the same row keeps the
/// first `old`, extends `set`, and accumulates rules and evidence; its other keys (`hide`, `canonical`) replace the earlier ones.
pub fn merge_corrections(side: &mut Value, corr: &Map<String, Value>) {
    for (rid, e) in corr {
        let mut e = e.clone();
        if let Some(prev) = side["corrections"].get(rid).filter(|p| p.is_object()).cloned() {
            let mut m = prev.as_object().cloned().unwrap_or_default();
            for (k, v) in e.as_object().cloned().unwrap_or_default() {
                m.insert(k, v);
            }
            let mut old = e["old"].as_object().cloned().unwrap_or_default();
            old.extend(prev["old"].as_object().cloned().unwrap_or_default());
            let mut set = prev["set"].as_object().cloned().unwrap_or_default();
            set.extend(e["set"].as_object().cloned().unwrap_or_default());
            let mut rl: Vec<Value> = prev["rules"].as_array().cloned().unwrap_or_default();
            for r in e["rules"].as_array().cloned().unwrap_or_default() {
                if !rl.contains(&r) {
                    rl.push(r);
                }
            }
            let mut ev: Vec<Value> = prev["evidence"].as_array().cloned().unwrap_or_default();
            for x in e["evidence"].as_array().cloned().unwrap_or_default() {
                if !ev.contains(&x) {
                    ev.push(x);
                }
            }
            m.insert("old".into(), Value::Object(old));
            m.insert("set".into(), Value::Object(set));
            m.insert("rules".into(), Value::Array(rl));
            m.insert("evidence".into(), Value::Array(ev));
            e = Value::Object(m);
        }
        side["corrections"][rid] = e;
    }
}

/// One round of [`plan`] on the rows `all` and the sidecar `side`.
#[allow(
    clippy::too_many_lines,
    clippy::needless_pass_by_value,
    clippy::too_many_arguments
)]
fn plan_round(
    store: &dyn Store,
    ws: &Workspace,
    rules_on: &[&str],
    docs: Option<&[String]>,
    today: Option<chrono::NaiveDate>,
    all: Vec<Row>,
    side: &Value,
    cross_all: bool,
    held: &Held,
    kept: &mut BTreeSet<(String, String)>,
) -> Res<Value> {
    let today = today
        .unwrap_or_else(|| tks_dates::parse_date_value(&json!(ws.today())).unwrap_or(chrono::NaiveDate::MIN));
    let man: Map<String, Value> = read_json(&ws.corpus_dir.join("manifest.json"))
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let mut cur: BTreeMap<String, Row> = all
        .iter()
        .map(|r| (s(r, "rec_id").unwrap_or("").to_string(), r.clone()))
        .collect_btree();
    let mut corr: Map<String, Value> = Map::new();
    let mut take = |rule: &str, got: Vec<(String, Change)>, cur: &mut BTreeMap<String, Row>| {
        for (rid, c) in got {
            let Some(row) = cur.get_mut(&rid) else { continue };
            if c.set.iter().all(|(k, v)| row.get(k).unwrap_or(&Value::Null) == v) {
                continue;
            }
            // D58: a person undid this correction and the row's evidence is unchanged
            if held
                .get(&rid)
                .and_then(|m| m.get(rule))
                .is_some_and(|canon| canon.contains(&mark_canonical(rule, c.canonical.as_deref())))
            {
                kept.insert((rid.clone(), rule.to_string()));
                continue;
            }
            let e = corr.entry(rid.clone()).or_insert_with(|| {
                json!({"rec_id": rid, "doc": doc_key(s(row, "source_doc").unwrap_or("")), "rules": [], "set": {}, "old": {},
                       "evidence": [], "source": "rule"})
            });
            for (k, v) in &c.set {
                if e["old"].get(k).is_none() {
                    e["old"][k] = row.get(k).cloned().unwrap_or(Value::Null);
                }
                e["set"][k] = v.clone();
                row.insert(k.clone(), v.clone());
            }
            if let Some(a) = e["rules"].as_array_mut() {
                a.push(json!(rule));
            }
            if let Some(a) = e["evidence"].as_array_mut() {
                a.push(json!(format!("{rule}: {}", c.evidence)));
            }
            if let Some(h) = c.hide {
                e["hide"] = json!(h);
            }
            if let Some(cn) = &c.canonical {
                e["canonical"] = json!(cn);
            }
        }
    };
    let mut by_doc: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut doc_order: Vec<String> = Vec::new();
    let mut dup_canon: BTreeSet<String> = BTreeSet::new(); // RX-2: rows that stand for hidden copies of themselves
    let mut split_ids: Vec<String> = Vec::new(); // A9F-4: hidden copies shown again
    for r in &all {
        let d = doc_key(s(r, "source_doc").unwrap_or(""));
        if !by_doc.contains_key(&d) {
            doc_order.push(d.clone());
        }
        by_doc
            .entry(d)
            .or_default()
            .push(s(r, "rec_id").unwrap_or("").to_string());
    }
    let me = tks_asks::view::owner_of_workspace(store, &owner_policy(ws))?;
    let same_owner = |x: &str, y: &str| -> bool {
        me.as_ref().is_some_and(|m| {
            (m.holds_role(Some(x)) || m.names_in(x)) && (m.holds_role(Some(y)) || m.names_in(y))
        })
    };
    // RX-13: the reader of the workspace for the owner-role repair of rule `thread`
    let names = |x: &str| me.as_ref().is_some_and(|m| m.names(Some(x)));
    let mentioned = |x: &str| {
        me.as_ref()
            .is_some_and(|m| m.named_in(Some(x)) || m.mentioned(Some(x)))
    };
    let reader: Option<(tks_threads::Reader<'_>, String)> = me.as_ref().and_then(|m| {
        let p = [json!(m.entity_id)];
        let display = store
            .query("SELECT name FROM entities WHERE entity_id=?", &p)
            .ok()?
            .first()
            .and_then(|x| x.get("name").and_then(Value::as_str).map(str::to_string))?;
        Some((
            tks_threads::Reader {
                names: &names,
                mentioned_in: &mentioned,
                roles: m.roles.clone(),
                display,
            },
            m.entity_id.clone(),
        ))
    });
    let on = |r: &str| rules_on.contains(&r);
    let pick = |ids: &[String], cur: &BTreeMap<String, Row>| -> Vec<Row> {
        ids.iter().filter_map(|x| cur.get(x).cloned()).collect()
    };
    // D47-b: a row a later revision of its document withdrew is no canonical copy: the duplicate rules never hide the revision's
    // re-extracted record under it (the ask vanished from every view when its ticket got a comment)
    let withdrawn: BTreeSet<String> = if store.has_table("row_revisions")? {
        store
            .query(
                "SELECT row_id FROM row_revisions WHERE row_kind='commitment' AND withdrawn_in_revision IS NOT NULL",
                &[],
            )?
            .iter()
            .filter_map(|r| s(r, "row_id").map(str::to_string))
            .collect()
    } else {
        BTreeSet::new()
    };
    let pick_live = |ids: &[String], cur: &BTreeMap<String, Row>| -> Vec<Row> {
        ids.iter()
            .filter(|x| !withdrawn.contains(x.as_str()))
            .filter_map(|x| cur.get(x).cloned())
            .collect()
    };
    for d in by_doc.keys() {
        if docs.is_some_and(|o| !o.contains(d)) {
            continue;
        }
        let Some(meta) = man.get(d) else { continue };
        let Some(file) = meta.get("file").and_then(Value::as_str) else {
            continue;
        };
        let p = ws.corpus_dir.join("docs").join(file);
        if !p.is_file() {
            continue;
        }
        let text = std::fs::read(&p)
            .map(|b| tks_textnorm::decode_bytes(&b))
            .unwrap_or_default();
        let ctx = DocCtx::new(ws, store, d, meta.clone(), text);
        let ids = &by_doc[d];
        if on("layout") {
            let got = rules::rule_layout(&ctx, &pick(ids, &cur))?;
            take("layout", got, &mut cur);
        }
        if on("due") {
            let got = rules::rule_due(&ctx, &pick(ids, &cur))?;
            take("due", got, &mut cur);
        }
        if on("stated_by") {
            let got = rules::rule_stated_by(&ctx, &pick(ids, &cur))?;
            take("stated_by", got, &mut cur);
        }
        if on("status") {
            let got = rules::rule_status(&ctx, &pick(ids, &cur));
            take("status", got, &mut cur);
        }
        if on("thread") {
            let got = rules::rule_thread(
                &ctx,
                &pick(ids, &cur),
                reader.as_ref().map(|(r, e)| (r, e.as_str())),
            );
            take("thread", got, &mut cur);
        }
        if on("addressee") {
            let got = rules::rule_addressee(
                &ctx,
                &pick(ids, &cur),
                me.as_ref()
                    .zip(reader.as_ref())
                    .map(|(m, (r, _))| (m, r.display.as_str())),
            );
            take("addressee", got, &mut cur);
        }
        if on("owner_name") {
            let got = rules::rule_owner_name(&ctx, &pick(ids, &cur));
            take("owner_name", got, &mut cur);
        }
        if on("stale") {
            let got = rules::rule_stale(&ctx, &pick(ids, &cur), today);
            take("stale", got, &mut cur);
        }
        if on("duplicate") {
            let so: Option<rules::SameOwner<'_>> = if me.is_some() { Some(&same_owner) } else { None };
            let got = rules::rule_duplicate_doc(&pick_live(ids, &cur), so);
            dup_canon.extend(got.iter().filter_map(|(_, c)| c.canonical.clone()));
            take("duplicate", got, &mut cur);
        }
    }
    if on("duplicate") {
        let touches = |d: &str| docs.is_none_or(|o| o.iter().any(|x| x == d));
        let scope: Vec<Row> = doc_order
            .iter()
            .filter(|d| cross_all || touches(d))
            .flat_map(|d| pick_live(&by_doc[d], &cur))
            .collect();
        let prov = tks_engine::read::Provenance::default();
        let rt = tks_engine::read::Retriever::new(store, Some(&ws.corpus_dir), &prov)?;
        let ad = tks_asks::Addressees::new(&rt, &owner_policy(ws))?;
        let f = |r: &Row| ad.of(r);
        let a: Option<rules::AddresseeOf<'_>> = if ad.active() { Some(&f) } else { None };
        // A9F-4: an event reported by a broadcast line of its own document (a line repeated in many documents) is that document's
        // own event
        let texts = manifest_texts(ws, &man);
        let lines = crate::template::template_lines(&texts);
        // every line with the author of the message block it is in (`--- <author> @ <time>`), None outside a block
        let doc_lines: HashMap<&str, Vec<(String, Option<String>)>> = texts
            .iter()
            .map(|d| {
                let mut who: Option<String> = None;
                let mut v = Vec::new();
                for l in d.text.lines() {
                    if let Some(a) = tks_threads::authors::block_author(l) {
                        who = Some(a.to_string());
                    }
                    v.push((crate::template::line_key(l), who.clone()));
                }
                (d.doc.as_str(), v)
            })
            .collect();
        // the people of the registry (ids, names, aliases): a line a person wrote is that person's message, not a broadcast
        // (`tks_threads::authors`, shared with XP-1's xlink, XP-M)
        // debt7-fix PEOPLE-1: one query of the registry's people for both readers (XP-M here, DP-1's slots below)
        let people_rows = store
            .query(tks_threads::authors::PEOPLE_SQL, &[])
            .unwrap_or_default();
        let people = tks_threads::authors::people_of(&people_rows);
        let is_person = |author: &str| tks_threads::authors::is_person(&people, author);
        // DP-2: a row of templated boilerplate is about its own document: its quote stands in a template line (RX-2: the line
        // repeats in many documents of many threads) that no person of the registry wrote (a bot's or a role's message, or the
        // document's own body: the text a ticket or a notice is generated from). An event (A9F-4) is always its document's own; any
        // other row only when its quote names nothing specific (no digit: no date, number or id, as RX-2), since a templated line
        // with its own date (`escalates on 12/15`) is one rule shared by every document that carries it.
        let per_doc = |r: &Row| -> bool {
            let q = crate::template::line_key(s(r, "quote").unwrap_or(""));
            if q.split(' ').count() < crate::template::TEMPLATE_MIN_WORDS
                || (s(r, "kind") != Some("event") && q.chars().any(|c| c.is_ascii_digit()))
            {
                return false;
            }
            // every line of the document that holds the quote: one of them a template line, none written by a person (a person's
            // message quoted by a bot or by someone outside the registry is still that person's)
            doc_lines
                .get(doc_key(s(r, "source_doc").unwrap_or("")).as_str())
                .is_some_and(|ls| {
                    let mut at = ls.iter().filter(|(l, _)| l.contains(q.as_str())).peekable();
                    at.peek().is_some()
                        && ls
                            .iter()
                            .any(|(l, _)| l.contains(q.as_str()) && lines.contains_key(l))
                        && at.all(|(_, who)| who.as_deref().is_none_or(|w| w.is_empty() || !is_person(w)))
                })
        };
        // DP-1: the object slots (people, ids, accounts, regions) of a row; two rows that name different ones are two items
        let objects = tks_asks::objects::People::from_rows(&people_rows);
        let slots = |r: &Row| tks_asks::objects::row_slots(r, &objects);
        // the subject of a document: a ticket is its own (its `Id:`; AppSec tickets share one title), any other document its thread
        let thread: HashMap<&str, String> = texts
            .iter()
            .map(|d| {
                let subject = tks_threads::authors::ticket_thread(&d.text)
                    .unwrap_or_else(|| crate::template::thread_of(&d.title));
                (d.doc.as_str(), subject)
            })
            .collect();
        let apart = |x: &Row, y: &Row| -> bool {
            let (dx, dy) = (
                doc_key(s(x, "source_doc").unwrap_or("")),
                doc_key(s(y, "source_doc").unwrap_or("")),
            );
            dx != dy
                && ((thread.get(dx.as_str()) != thread.get(dy.as_str()) && per_doc(x) && per_doc(y))
                    || tks_asks::objects::differ(&slots(x), &slots(y)))
        };
        let doc_by_id: HashMap<&str, &str> = by_doc
            .iter()
            .flat_map(|(d, ids)| ids.iter().map(move |i| (i.as_str(), d.as_str())))
            .collect();
        let doc_of = |rid: &str| doc_by_id.get(rid).map(|d| (*d).to_string());
        let mut got = rules::rule_duplicate_cross_with(&scope, a, Some(&apart));
        // DP-5: a pair with a row of the run's documents
        got.retain(|(rid, c)| {
            doc_of(rid).is_some_and(|d| touches(&d))
                || c.canonical
                    .as_deref()
                    .and_then(doc_of)
                    .is_some_and(|d| touches(&d))
        });
        dup_canon.extend(got.iter().filter_map(|(_, c)| c.canonical.clone()));
        take("duplicate", got, &mut cur);
        // A9F-4: a row an earlier run hid as a cross-document copy, when it and its canonical are broadcast events of their own
        // documents, is shown again (the sidecar entry keeps its history; `hide` and `canonical` are cleared on apply)
        let in_scope: BTreeSet<String> = scope
            .iter()
            .filter_map(|r| s(r, "rec_id").map(str::to_string))
            .collect();
        let mut split: Vec<(String, Change)> = Vec::new();
        for (rid, e) in side["corrections"].as_object().into_iter().flatten() {
            let cross = e["evidence"].as_array().into_iter().flatten().any(|x| {
                x.as_str()
                    .is_some_and(|t| t.starts_with("duplicate: the same item again in"))
            });
            let Some(canon) = e.get("canonical").and_then(Value::as_str) else {
                continue;
            };
            let pair_in = in_scope.contains(rid)
                && (!cross_all
                    || doc_of(rid).is_some_and(|d| touches(&d))
                    || doc_of(canon).is_some_and(|d| touches(&d)));
            if e.get("hide").and_then(Value::as_str) != Some("duplicate") || !cross || !pair_in {
                continue;
            }
            let (Some(r), Some(c)) = (cur.get(rid), cur.get(canon)) else {
                continue;
            };
            let fl = flags_of(s(r, "flags"));
            if !fl.iter().any(|f| f == "duplicate") || !apart(r, c) {
                continue;
            }
            let mut set = Map::new();
            set.insert("flags".into(), set_flag(&fl, &[], &["duplicate"]));
            let evidence = if tks_asks::objects::differ(&slots(r), &slots(c)) {
                format!("names another object than {canon}") // DP-1
            } else if s(r, "kind") == Some("event") {
                format!("a broadcast event of its own document, not a copy of {canon}")
            } else {
                format!("templated text of its own document, not a copy of {canon}") // DP-2
            };
            split.push((
                rid.clone(),
                Change {
                    set,
                    evidence,
                    hide: None,
                    canonical: None,
                },
            ));
        }
        split_ids.extend(split.iter().map(|(r, _)| r.clone()));
        take("duplicate_split", split, &mut cur);
    }
    if on("template") {
        // RX-2: lines repeated across documents of different threads (every document of the manifest counts, not only the scope)
        let texts = manifest_texts(ws, &man);
        let scope: Vec<Row> = doc_order
            .iter()
            .filter(|d| docs.is_none_or(|o| o.contains(d)))
            .flat_map(|d| pick(&by_doc[d], &cur))
            .collect();
        let mut canonical: BTreeSet<String> = BTreeSet::new();
        for e in side["corrections"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(_, e)| e)
        {
            if e.get("hide").and_then(Value::as_str) == Some("duplicate")
                && let Some(c) = e.get("canonical").and_then(Value::as_str)
            {
                canonical.insert(c.to_string());
            }
        }
        canonical.extend(dup_canon.iter().cloned());
        let got = crate::template::rule_template(&texts, &scope, &canonical, &rules::doc_key);
        take("template", got, &mut cur);
    }
    for rid in &split_ids {
        if let Some(e) = corr.get_mut(rid) {
            e["hide"] = Value::Null;
            e["canonical"] = Value::Null;
        }
    }
    let orig: HashMap<String, Value> = all
        .iter()
        .map(|r| {
            (
                s(r, "rec_id").unwrap_or("").to_string(),
                r.get("flags").cloned().unwrap_or(Value::Null),
            )
        })
        .collect();
    for (rid, e) in &mut corr {
        let rl: Vec<String> = e["rules"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect();
        let marks: Vec<&str> = rl.iter().filter_map(|r| rule_flag(r)).collect();
        if marks.is_empty() {
            continue;
        }
        let base = e["set"].get("flags").cloned().unwrap_or_else(|| {
            cur.get(rid)
                .and_then(|r| r.get("flags").cloned())
                .unwrap_or(Value::Null)
        });
        let fl = flags_of(base.as_str());
        e["set"]["flags"] = set_flag(&fl, &marks, &[]);
        if e["old"].get("flags").is_none() {
            e["old"]["flags"] = orig.get(rid).cloned().unwrap_or(Value::Null);
        }
    }
    // FR-2: a correction whose rules cancel out (one rule sets a value, a later one sets it back) changes no stored value; listing it
    // would repeat it on every run (it never converges), so it is dropped from the plan
    corr.retain(|_, e| !is_no_op(e));
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for e in corr.values() {
        for r in e["rules"].as_array().into_iter().flatten() {
            *counts.entry(r.as_str().unwrap_or("").to_string()).or_default() += 1;
        }
    }
    Ok(json!({"corrections": corr, "counts": counts, "rows": all.len(), "today": today.to_string()}))
}

/// FR-2: every column a correction sets already holds that value (`set == old`, NULL and a missing key alike).
#[must_use]
pub fn is_no_op(e: &Value) -> bool {
    let set = e["set"].as_object();
    let flag_set = |v: &Value| -> BTreeSet<String> { flags_of(v.as_str()).into_iter().collect() };
    set.is_none_or(|m| {
        m.iter().all(|(k, v)| {
            let was = e["old"].get(k).unwrap_or(&Value::Null);
            was == v || (k == "flags" && flag_set(was) == flag_set(v))
        })
    })
}

fn write_rows(store: &dyn Store, changes: &[(String, Map<String, Value>)]) -> Res<usize> {
    let mut n = 0;
    for (rid, vals) in changes {
        let cols: Vec<&str> = COLUMNS
            .iter()
            .copied()
            .filter(|c| vals.contains_key(*c))
            .collect();
        if cols.is_empty() {
            continue;
        }
        let mut params: Vec<Value> = cols.iter().map(|c| vals[*c].clone()).collect();
        params.push(json!(rid));
        let sets: Vec<String> = cols.iter().map(|c| format!("{c}=?")).collect();
        store.execute(
            &format!("UPDATE commitments SET {} WHERE rec_id=?", sets.join(", ")),
            &params,
        )?;
        n += 1;
    }
    Ok(n)
}

/// `apply(store, ws, plan, undo_file)`: the undo file first, then the sidecar, then the rows in one transaction. `take_lock`: hold
/// the workspace lock (`false` inside an operation that already holds it, `clarifications.apply_pack`: RB-6).
pub fn apply(
    store: &dyn Store,
    ws: &Workspace,
    the_plan: &Value,
    undo_file: &Path,
    take_lock: bool,
) -> Res<Value> {
    let corr = the_plan["corrections"].as_object().cloned().unwrap_or_default();
    crate::check_sidecar(store, ws)?;
    if undo_file.exists() {
        return Err(Error::new(
            ErrorCode::InvalidRequest,
            format!("refusing to overwrite the undo file {}", undo_file.display()),
        ));
    }
    let _guard = if take_lock {
        Some(ws.lock(60.0, 0.05)?)
    } else {
        None
    };
    let rows: BTreeMap<String, Row> = rows(store)?
        .into_iter()
        .map(|r| (s(&r, "rec_id").unwrap_or("").to_string(), r))
        .collect_btree();
    let mut pre = Map::new();
    for rid in corr.keys() {
        if let Some(r) = rows.get(rid) {
            pre.insert(
                rid.clone(),
                Value::Object(
                    COLUMNS
                        .iter()
                        .map(|c| ((*c).to_string(), r.get(*c).cloned().unwrap_or(Value::Null)))
                        .collect(),
                ),
            );
        }
    }
    let out = ws.corpus_out();
    let mut side = load_sidecar(&out);
    if let Some(p) = undo_file.parent() {
        std::fs::create_dir_all(p).map_err(|e| Error::new(ErrorCode::Internal, e.to_string()))?;
    }
    let root = ws
        .root
        .as_ref()
        .map_or(Value::Null, |r| json!(r.display().to_string()));
    let changes: Vec<(String, Map<String, Value>)> = corr
        .iter()
        .filter(|(rid, _)| rows.contains_key(*rid))
        .map(|(rid, e)| (rid.clone(), e["set"].as_object().cloned().unwrap_or_default()))
        .collect();
    // D06: what the apply sets, per row (the columns `write_rows` writes; `null` for a correction whose row is not stored), and
    // each row's sidecar entry as this apply leaves it: the undo restores only what still holds them
    let mut after: Map<String, Value> = corr.keys().map(|k| (k.clone(), Value::Null)).collect();
    for (rid, vals) in &changes {
        after.insert(
            rid.clone(),
            Value::Object(
                COLUMNS
                    .iter()
                    .filter_map(|c| vals.get(*c).map(|v| ((*c).to_string(), v.clone())))
                    .collect(),
            ),
        );
    }
    let before = side["corrections"].clone();
    // a later correction of the same row: the first `old` is kept, rules accumulate
    merge_corrections(&mut side, &corr);
    // D58: what each rule correction was planned on, for the undo; this apply re-does what a person undid, so those marks go
    let planned_on = planned_on(store, ws, &corr, &rows);
    clear_marks(&mut side, &corr);
    let side_after: Map<String, Value> = corr
        .keys()
        .map(|k| {
            (
                k.clone(),
                side["corrections"].get(k).cloned().unwrap_or(Value::Null),
            )
        })
        .collect();
    let mut undo_doc = json!({"version": UNDO_VERSION, "workspace": root, "rows": pre, "after": after, "sidecar_before": before,
                              "sidecar_after": side_after});
    if !planned_on.is_empty() {
        undo_doc[PLANNED_ON] = Value::Object(planned_on);
    }
    write_json(undo_file, &undo_doc)?;
    side["version"] = json!(VERSION);
    write_json(&sidecar_path(&out), &side)?;
    let n = in_transaction(store, || write_rows(store, &changes))?;
    Ok(
        json!({"applied": n, "undo_file": undo_file.display().to_string(), "sidecar": sidecar_path(&out).display().to_string()}),
    )
}

/// D06: does the stored value `now` still equal `set`, the value an apply wrote? Numbers compare by value (a REAL column reads an
/// integer back as a float); `flags` compare as sets (the order of a flag list is not a change).
#[must_use]
pub fn same_value(col: &str, now: &Value, set: &Value) -> bool {
    if now == set {
        return true;
    }
    if let (Some(a), Some(b)) = (now.as_f64(), set.as_f64()) {
        return (a - b).abs() < f64::EPSILON;
    }
    if col == "flags" {
        let fs = |v: &Value| -> BTreeSet<String> { flags_of(v.as_str()).into_iter().collect() };
        return (now.is_null() || now.is_string())
            && (set.is_null() || set.is_string())
            && fs(now) == fs(set);
    }
    false
}

/// D06: the columns of `after` the stored row `now` no longer holds, as `{rec_id, column, now, set_by_apply}` (a row that is gone:
/// one entry with `column` null).
#[must_use]
pub fn changed_since(rid: &str, now: Option<&Row>, after: &Map<String, Value>) -> Vec<Value> {
    let Some(now) = now else {
        return vec![json!({"rec_id": rid, "column": null, "now": null, "set_by_apply": after})];
    };
    after
        .iter()
        .filter_map(|(c, v)| {
            let cur = now.get(c).cloned().unwrap_or(Value::Null);
            (!same_value(c, &cur, v))
                .then(|| json!({"rec_id": rid, "column": c, "now": cur, "set_by_apply": v}))
        })
        .collect()
}

/// `undo(store, ws, undo_file)`: the rows of an undo file back, its corrections out of the sidecar. D06: a row is restored only when
/// every column the apply set (`after`) still holds the value it set, and then only those columns; a row a later reconcile, review
/// answer or person changed is kept and reported (`skipped: [{rec_id, column, now, set_by_apply}]`), and its sidecar entry stays. A
/// restored row's sidecar entry goes back to the one before the apply when it is still the one the apply left (`sidecar_after`);
/// the other corrections of the sidecar are not touched. An undo file without `after` (written before D06, version 1) cannot be
/// checked: nothing is written and its rows are reported `unchecked`. `{restored}` plus `skipped` / `unchecked` / `sidecar_kept`
/// when not empty.
pub fn undo(store: &dyn Store, ws: &Workspace, undo_file: &Path, take_lock: bool) -> Res<Value> {
    let data = read_json(undo_file).filter(|d| d.get("rows").is_some_and(Value::is_object));
    let Some(data) = data else {
        return Err(Error::new(
            ErrorCode::InvalidRequest,
            format!("not an undo file: {}", undo_file.display()),
        ));
    };
    let _guard = if take_lock {
        Some(ws.lock(60.0, 0.05)?)
    } else {
        None
    };
    let pre = data["rows"].as_object().cloned().unwrap_or_default();
    let Some(after) = data.get("after").and_then(Value::as_object).cloned() else {
        let mut ids: Vec<String> = pre.keys().cloned().collect();
        ids.sort_dyn();
        return Ok(json!({"restored": 0, "unchecked": ids}));
    };
    let mut skipped: Vec<Value> = Vec::new();
    let mut kept: BTreeSet<String> = BTreeSet::new();
    let mut restored: Vec<String> = Vec::new();
    let n = in_transaction(store, || {
        restored.clear();
        let mut changes: Vec<(String, Map<String, Value>)> = Vec::new();
        for (rid, set) in &after {
            let Some(set) = set.as_object() else { continue };
            let Some(old) = pre.get(rid).and_then(Value::as_object) else {
                continue;
            };
            let now = store
                .query("SELECT * FROM commitments WHERE rec_id=?", &[json!(rid)])?
                .into_iter()
                .next();
            let diff = changed_since(rid, now.as_ref(), set);
            if diff.is_empty() {
                let back: Map<String, Value> = set
                    .keys()
                    .map(|c| (c.clone(), old.get(c).cloned().unwrap_or(Value::Null)))
                    .collect();
                changes.push((rid.clone(), back));
                restored.push(rid.clone());
            } else {
                kept.insert(rid.clone());
                skipped.extend(diff);
            }
        }
        write_rows(store, &changes)
    })?;
    let out = ws.corpus_out();
    let mut side = load_sidecar(&out);
    let before = data["sidecar_before"].as_object().cloned().unwrap_or_default();
    let left = data["sidecar_after"].as_object().cloned().unwrap_or_default();
    let mut sidecar_kept: Vec<String> = Vec::new();
    if let Some(cur) = side["corrections"].as_object_mut() {
        for rid in after.keys().filter(|r| !kept.contains(*r)) {
            if cur.get(rid) != left.get(rid) {
                // a later correction of the row merged into its entry (or a prune removed it): it stays
                sidecar_kept.push(rid.clone());
                continue;
            }
            match before.get(rid) {
                Some(b) => {
                    cur.insert(rid.clone(), b.clone());
                }
                None => {
                    cur.shift_remove(rid);
                }
            }
        }
    }
    mark_undone(store, ws, &data, undo_file, &restored, &mut side);
    write_json(&sidecar_path(&out), &side)?;
    let mut res = json!({"restored": n});
    if !skipped.is_empty() {
        res["skipped"] = Value::Array(skipped);
    }
    if !sidecar_kept.is_empty() {
        res["sidecar_kept"] = json!(sidecar_kept);
    }
    Ok(res)
}

/// D58: record in `side` each rule correction of `data` (an undo file) whose row [`undo`] restored: `side[UNDONE][rec_id]` gets
/// `{rule, canonical?, evidence, at, undo_file}` per rule (a mark of the same rule, canonical and evidence is replaced). The rules and the evidence are the
/// undo file's [`PLANNED_ON`] entry; an undo file written before D58 has none, so its rules are those the apply added to the row's
/// sidecar entry (`sidecar_after` less `sidecar_before`, else all of `sidecar_after`) and its evidence is the restored row's now.
fn mark_undone(
    store: &dyn Store,
    ws: &Workspace,
    data: &Value,
    undo_file: &Path,
    restored: &[String],
    side: &mut Value,
) {
    if restored.is_empty() {
        return;
    }
    let mut ev = Evidence::new(store, ws);
    let at = store.now_iso();
    let strs = |v: &Value| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect()
    };
    for rid in restored {
        let (rules, canon, evidence) = if let Some(p) = data.get(PLANNED_ON).and_then(|p| p.get(rid)) {
            (
                strs(&p["rules"]),
                p.get("canonical").and_then(Value::as_str).map(str::to_string),
                p.get("evidence").cloned().unwrap_or(Value::Null),
            )
        } else {
            let left = &data["sidecar_after"][rid.as_str()];
            let was = strs(&data["sidecar_before"][rid.as_str()]["rules"]);
            let mut rl: Vec<String> = strs(&left["rules"])
                .into_iter()
                .filter(|r| !was.contains(r))
                .collect();
            if rl.is_empty() {
                rl = strs(&left["rules"]);
            }
            let canon = left.get("canonical").and_then(Value::as_str).map(str::to_string);
            let Some(row) = store
                .query("SELECT * FROM commitments WHERE rec_id=?", &[json!(rid)])
                .ok()
                .and_then(|r| r.into_iter().next())
            else {
                continue;
            };
            let e = ev.of(&row, canon.as_deref());
            (rl, canon, e)
        };
        let rules: Vec<String> = rules.into_iter().filter(|r| planner_rule(r)).collect();
        if rules.is_empty() || evidence.is_null() {
            continue;
        }
        if !side.get(UNDONE).is_some_and(Value::is_object) {
            side[UNDONE] = json!({});
        }
        let list = &mut side[UNDONE][rid.as_str()];
        if !list.is_array() {
            *list = json!([]);
        }
        let Some(a) = list.as_array_mut() else { continue };
        // one mark per rule, canonical and evidence: undoing a run newest first can undo the same rule of a row twice, each
        // planned on its own evidence, and either is the one a later plan would plan again
        for rule in rules {
            let c = mark_canonical(&rule, canon.as_deref());
            a.retain(|m| {
                m.get("rule").and_then(Value::as_str) != Some(rule.as_str())
                    || m.get("canonical").unwrap_or(&Value::Null) != &c
                    || m.get("evidence") != Some(&evidence)
            });
            let mut m = json!({"rule": rule, "evidence": evidence, "at": at, "undo_file": undo_file.display().to_string()});
            if !c.is_null() {
                m["canonical"] = c;
            }
            a.push(m);
        }
    }
}

/// debt7-fix UNDO-1: is `f` a prune undo file of a run (`prune-undo[-N].json`)?
#[must_use]
pub fn is_prune_undo(f: &Path) -> bool {
    f.file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("prune-undo"))
}

/// debt7-fix UNDO-1: the undo files of a run's post-pass directory, newest first: the fix files (`cfix-undo-N.json` ...
/// `cfix-undo.json`, one per fix pass of the daily, DP-5), then the prune files (`prune-undo-N.json` ... `prune-undo.json`, RP-2: the
/// daily prunes before it fixes). Undoing them in this order brings the rows and the sidecar back to before the post-pass: each fix
/// file's `sidecar_before` is the sidecar after the files before it.
#[must_use]
pub fn run_undo_files(post: &Path) -> Vec<std::path::PathBuf> {
    let numbered = |stem: &str| -> Vec<std::path::PathBuf> {
        let mut v: Vec<(usize, std::path::PathBuf)> = std::fs::read_dir(post)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let rest = name.strip_prefix(stem)?.strip_suffix(".json")?;
                let n = if rest.is_empty() {
                    1
                } else {
                    rest.strip_prefix('-')?.parse().ok()?
                };
                Some((n, e.path()))
            })
            .collect();
        v.sort_by_key_dyn(|x| std::cmp::Reverse(x.0));
        v.into_iter().map(|x| x.1).collect()
    };
    let mut files = numbered("cfix-undo");
    files.extend(numbered("prune-undo"));
    files
}

/// debt7-fix UNDO-1: undo `files` in their order under one lock: a fix file with [`undo`], a prune file (its parsed document in
/// `prunes`) with [`crate::prune::restore`]. `{undone: [{file, result}]}`.
pub fn undo_run(
    store: &dyn Store,
    ws: &Workspace,
    files: &[std::path::PathBuf],
    prunes: &BTreeMap<std::path::PathBuf, Value>,
    take_lock: bool,
) -> Res<Value> {
    let _guard = if take_lock {
        Some(ws.lock(60.0, 0.05)?)
    } else {
        None
    };
    let mut done = Vec::new();
    for f in files {
        let r = match prunes.get(f) {
            Some(doc) => crate::prune::restore(store, ws, doc)?,
            None if is_prune_undo(f) => {
                return Err(Error::new(
                    ErrorCode::InvalidRequest,
                    format!("{}: a prune undo file not read", f.display()),
                ));
            }
            None => undo(store, ws, f, false)?,
        };
        done.push(json!({"file": f.display().to_string(), "result": r}));
    }
    Ok(json!({"undone": done}))
}

/// `reapply(store, ws)` -> `{reapplied, changed, missing}`.
pub fn reapply(store: &dyn Store, ws: &Workspace) -> Res<Value> {
    let (a, b, c) = tks_engine::commitments::reapply_corrections(store, &ws.corpus_out())?;
    Ok(json!({"reapplied": a, "changed": b, "missing": c}))
}

// --------------------------------------------------------------------------------------------- review data

fn fix_pats() -> &'static [tks_dates::pyre::Regex; 3] {
    static P: std::sync::OnceLock<[tks_dates::pyre::Regex; 3]> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        let c = |p: &str, i: bool| tks_dates::pyre::Regex::new_py(p, i).unwrap_or_else(|_| tks_dates::pyre::Regex::never());
        [
            c(
                r"(?:^|[;,]\s*)(owner|due|due_end|status|stated_by|kind|addressee)\s*:\s*([^;,]+?)(?=\s*(?:[;,]\s*(?:owner|due|due_end|status|stated_by|kind|addressee|text|duplicate)\b|$))",
                true,
            ),
            c(r"duplicate of ([0-9a-f]{16})", false),
            c(r"^(.*?)\s*\((\d{4}-\d{2}-\d{2})\)\s*$", false),
        ]
    })
}

/// `parse_fix(fix)`: `due: 2026-11-26, due_end: null; status: done` -> `{field: value or null}`.
#[must_use]
pub fn parse_fix(fix: Option<&str>) -> Map<String, Value> {
    let mut out = Map::new();
    let text = rules::chars(fix.unwrap_or(""));
    let pats = fix_pats();
    for m in pats[0].find_all(&text) {
        let k = m.text(&text, 1).unwrap_or_default().to_lowercase();
        let v0 = m.text(&text, 2).unwrap_or_default();
        let v = v0.trim_matches(tks_textnorm::is_py_space).to_string();
        let head = v
            .split(tks_textnorm::is_py_space)
            .find(|x| !x.is_empty())
            .unwrap_or("")
            .to_string();
        let hl = head.to_lowercase();
        if hl == "null" || hl == "none" {
            out.insert(k, Value::Null);
        } else if k == "due" || k == "due_end" {
            if tks_dates::is_iso_date_str(&head) {
                out.insert(k, json!(head));
            }
        } else if k == "status" {
            if ["open", "done", "blocked", "planned", "hedged"].contains(&hl.as_str()) {
                out.insert(k, json!(hl));
            }
        } else if k == "kind" {
            let h = hl.trim_end_matches(',');
            if ["action", "decision", "blocker", "milestone", "event", "risk"].contains(&h) {
                out.insert(k, json!(h));
            }
        } else if k == "stated_by" {
            let vc = rules::chars(&v);
            if let Some(mm) = pats[2].match_start(&vc) {
                out.insert(
                    k,
                    json!(
                        mm.text(&vc, 1)
                            .unwrap_or_default()
                            .trim_matches(tks_textnorm::is_py_space)
                    ),
                );
                out.insert("stated_at".into(), json!(mm.text(&vc, 2).unwrap_or_default()));
            } else {
                out.insert(k, json!(v));
            }
        } else {
            out.insert(k, json!(v));
        }
    }
    out
}

const SAFE_HIDE: [(&str, &str); 4] = [
    ("duplicate", "duplicate"),
    ("stale", "stale"),
    ("trivia", "noise"),
    ("boilerplate", "noise"),
];

/// `import_review(store, ws, path, source, skip_covered)`: a review file (JSON lines) -> `{plan, queue, covered, unknown}`.
#[allow(clippy::too_many_lines)]
pub fn import_review(
    store: &dyn Store,
    ws: &Workspace,
    path: &Path,
    source: &str,
    skip_covered: bool,
) -> Res<Value> {
    let side = load_sidecar(&ws.corpus_out())["corrections"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let rows: BTreeMap<String, Row> = rows(store)?
        .into_iter()
        .map(|r| (s(&r, "rec_id").unwrap_or("").to_string(), r))
        .collect_btree();
    let text =
        std::fs::read_to_string(path).map_err(|e| Error::new(ErrorCode::InvalidRequest, e.to_string()))?;
    let (mut corr, mut queue, mut covered, mut unknown) = (Map::new(), Vec::new(), 0usize, 0usize);
    let p = fix_pats();
    for ln in text.lines() {
        if ln.trim().is_empty() {
            continue;
        }
        let it: Value = tks_core::json::parse_str(ln)
            .map_err(|e| Error::new(ErrorCode::InvalidRequest, e.to_string()))?;
        let rid = it.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let Some(r) = rows.get(&rid) else {
            unknown += 1;
            continue;
        };
        let codes: Vec<String> = it
            .get("codes")
            .and_then(Value::as_str)
            .unwrap_or("")
            .split(',')
            .filter(|c| !c.is_empty())
            .map(str::to_string)
            .collect();
        let fix = it.get("fix").and_then(Value::as_str);
        if it.get("class").and_then(Value::as_str) == Some("needs_human") {
            queue.push(json!({"rec_id": rid, "doc": doc_key(s(r, "source_doc").unwrap_or("")), "codes": codes, "fix": it.get("fix").cloned().unwrap_or(Value::Null),
                              "proposed": parse_fix(fix), "source": source}));
            continue;
        }
        let prev = side.get(&rid).cloned().unwrap_or_else(|| json!({}));
        let mut new = Map::new();
        let mut hide = codes
            .iter()
            .find_map(|c| SAFE_HIDE.iter().find(|(k, _)| k == c).map(|(_, v)| *v));
        let fixc = rules::chars(fix.unwrap_or(""));
        let dup_of = p[1].search(&fixc).and_then(|m| m.text(&fixc, 1));
        let canon0 = it
            .get("canonical")
            .and_then(Value::as_str)
            .filter(|x| !x.is_empty())
            .map(str::to_string)
            .or(dup_of.clone());
        if hide == Some("duplicate")
            && let Some(c0) = &canon0
            && (side.get(c0).and_then(|x| x.get("hide")).and_then(Value::as_str) == Some("duplicate")
                || rows
                    .get(c0)
                    .is_some_and(|x| hidden_reason(s(x, "flags")).is_some()))
        {
            hide = None; // its canonical is itself hidden: never hide both
        }
        if let Some(h) = hide
            && !(skip_covered && prev.get("hide").is_some_and(tks_core::pyval::truthy))
        {
            new.insert(
                "flags".into(),
                set_flag(&flags_of(s(r, "flags")), &[hide_flag(h), "fix_review"], &[]),
            );
        }
        let pf = parse_fix(fix);
        if codes.iter().any(|c| c == "wrong_stated_by")
            && pf.get("stated_by").is_some_and(tks_core::pyval::truthy)
            && !(skip_covered && st(r, "stated_by").is_some())
        {
            new.insert("stated_by".into(), pf["stated_by"].clone());
            if let Some(sa) = pf.get("stated_at").filter(|v| tks_core::pyval::truthy(v)) {
                new.insert("stated_at".into(), sa.clone());
            }
            if !new.contains_key("flags") {
                new.insert(
                    "flags".into(),
                    set_flag(&flags_of(s(r, "flags")), &["fix_review"], &[]),
                );
            }
        }
        if new.is_empty() {
            covered += 1;
            continue;
        }
        let old: Map<String, Value> = new
            .keys()
            .map(|k| (k.clone(), r.get(k).cloned().unwrap_or(Value::Null)))
            .collect();
        let codes_s = it
            .get("codes")
            .map_or_else(|| "None".into(), tks_core::pyval::py_str);
        let ev = format!("{source}: {codes_s} {}", fix.unwrap_or(""))
            .trim_matches(tks_textnorm::is_py_space)
            .to_string();
        let mut e = json!({"rec_id": rid, "doc": doc_key(s(r, "source_doc").unwrap_or("")), "rules": [source], "set": new, "old": old,
                           "evidence": [ev], "source": source});
        if let Some(h) = hide {
            e["hide"] = json!(h);
            if h == "duplicate"
                && let Some(c) = it
                    .get("canonical")
                    .and_then(Value::as_str)
                    .filter(|x| !x.is_empty())
                    .map(str::to_string)
                    .or(dup_of)
            {
                e["canonical"] = json!(c);
            }
        }
        corr.insert(rid, e);
    }
    let n = corr.len();
    Ok(
        json!({"plan": {"corrections": corr, "counts": {source: n}}, "queue": queue, "covered": covered, "unknown": unknown}),
    )
}

fn severity(code: &str) -> i64 {
    match code {
        "wrong_status" | "wrong_owner" | "missed_addressee" | "wrong_addressee" => 5,
        "wrong_due" | "wrong_due_year" | "not_in_source" => 4,
        "unfaithful_text" | "merged_items" => 3,
        "wrong_type" => 2,
        _ => 1,
    }
}

/// The payoff order of a review item.
type QueueKey = (u8, u8, i64, String, String);

/// `rank_queue(store, ws, queue)`: open rows first, the reader's own asks first, the worst error class, the soonest due.
pub fn rank_queue(rt: &tks_engine::read::Retriever<'_>, queue: Vec<Value>) -> Res<Vec<Value>> {
    let adr = rt.addressees();
    let owner = if adr.active() {
        adr.owner_id().map(str::to_string)
    } else {
        None
    };
    let rows: BTreeMap<String, Row> = rows(rt.store)?
        .into_iter()
        .map(|r| (s(&r, "rec_id").unwrap_or("").to_string(), r))
        .collect_btree();
    let empty = Row::new();
    let mut keyed: Vec<(QueueKey, Value)> = queue
        .into_iter()
        .map(|q| {
            let rid = q["rec_id"].as_str().unwrap_or("").to_string();
            let r = rows.get(&rid).unwrap_or(&empty);
            let mine = owner.as_ref().is_some_and(|o| {
                s(r, "owner_entity_id") == Some(o.as_str())
                    || (adr.active() && adr.of(r).as_deref() == Some(o.as_str()))
            });
            let sev = q["codes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(severity)
                .max()
                .unwrap_or(0);
            let open = OPEN.contains(&s(r, "status").unwrap_or("")) && hidden_reason(s(r, "flags")).is_none();
            let due = st(r, "due").unwrap_or("9999").to_string();
            ((u8::from(!open), u8::from(!mine), -sev, due, rid), q)
        })
        .collect();
    keyed.sort_by_dyn(|a, b| a.0.cmp(&b.0));
    Ok(keyed
        .into_iter()
        .enumerate()
        .map(|(i, (_, mut q))| {
            q["rank"] = json!(i + 1);
            q
        })
        .collect())
}

/// `<corpus_out>/commitment_review.json`.
#[must_use]
pub fn review_path(ws: &Workspace) -> PathBuf {
    ws.corpus_out().join(crate::REVIEW_QUEUE)
}

/// `write_queue(ws, queue)`: answered items keep their answer.
pub fn write_queue(ws: &Workspace, queue: &[Value]) -> Res<PathBuf> {
    let p = review_path(ws);
    let old = read_json(&p).unwrap_or_else(|| json!({"items": []}));
    let keep: HashMap<String, Value> = old["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|q| q.get("state").and_then(Value::as_str) == Some("answered"))
        .map(|q| (q["rec_id"].as_str().unwrap_or("").to_string(), q.clone()))
        .collect();
    let items: Vec<Value> = queue
        .iter()
        .map(|q| {
            keep.get(q["rec_id"].as_str().unwrap_or(""))
                .cloned()
                .unwrap_or_else(|| {
                    let mut m = q.clone();
                    m["state"] = json!("open");
                    m
                })
        })
        .collect();
    write_json(&p, &json!({"version": VERSION, "items": items}))?;
    Ok(p)
}

fn cut(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// `pack_one(r, q, qid)`: (question, index entry) of one open item.
#[must_use]
pub fn pack_one(r: &Row, q: &Value, qid: &str) -> (Value, Value) {
    let proposed = q
        .get("proposed")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let prop = if proposed.is_empty() {
        q.get("fix").and_then(Value::as_str).unwrap_or("").to_string()
    } else {
        proposed
            .iter()
            .map(|(k, v)| format!("{k}={}", tks_core::pyval::py_str(v)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let codes: Vec<&str> = q["codes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let text = format!(
        "Commitment ({}, {}, {}): {} | quote: \"{}\" | now: owner={}, due={}. Reported: {}. Proposed: {}",
        s(r, "kind").unwrap_or(""),
        s(r, "status").unwrap_or(""),
        q["doc"].as_str().unwrap_or(""),
        cut(s(r, "text").unwrap_or(""), 160),
        cut(s(r, "quote").unwrap_or(""), 160),
        st(r, "owner_surface").unwrap_or("-"),
        st(r, "due").unwrap_or("-"),
        codes.join(", "),
        cut(&prop, 200)
    );
    let text = cut(&text, 700);
    let rid = q["rec_id"].as_str().unwrap_or("");
    let mut ch: Vec<(String, String)> = Vec::new();
    if !proposed.is_empty() {
        ch.push((
            "Apply the proposed correction".into(),
            format!("cfix:apply:{rid}"),
        ));
    }
    ch.push(("Keep the record as it is".into(), format!("cfix:keep:{rid}")));
    ch.push(("Hide it (noise)".into(), format!("cfix:hide:{rid}")));
    ch.push(("Skip".into(), "skip".into()));
    (
        json!({"id": qid, "text": text, "choices": ch.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>()}),
        json!({"id": qid, "members": [rid], "head": format!("{HEAD_PREFIX}{rid}"), "type_guess": null,
               "choices": ch.iter().map(|(k, v)| json!({"label": k, "answer": v})).collect::<Vec<_>>()}),
    )
}

/// `pack(store, ws, limit, offset)`: the `clarifications.pack` questions of the open items -> (questions, index entries).
pub fn pack(store: &dyn Store, ws: &Workspace, limit: usize, offset: usize) -> Res<(Vec<Value>, Vec<Value>)> {
    let data = read_json(&review_path(ws)).unwrap_or_else(|| json!({"items": []}));
    let rows: BTreeMap<String, Row> = rows(store)?
        .into_iter()
        .map(|r| (s(&r, "rec_id").unwrap_or("").to_string(), r))
        .collect_btree();
    let items: Vec<&Value> = data["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|q| {
            q.get("state").and_then(Value::as_str) == Some("open")
                && rows.contains_key(q["rec_id"].as_str().unwrap_or(""))
        })
        .skip(offset)
        .take(limit)
        .collect();
    let (mut qs, mut index) = (Vec::new(), Vec::new());
    for (i, q) in items.into_iter().enumerate() {
        let (a, b) = pack_one(
            &rows[q["rec_id"].as_str().unwrap_or("")],
            q,
            &format!("m{}", offset + i),
        );
        qs.push(a);
        index.push(b);
    }
    Ok((qs, index))
}

/// `answer(store, ws, rec_id, choice, other, dry_run)`: one answer as a HUMAN data correction.
#[allow(clippy::too_many_lines)]
pub fn answer(
    store: &dyn Store,
    ws: &Workspace,
    rec_id: &str,
    choice: Option<&str>,
    other: Option<&str>,
    dry_run: bool,
    take_lock: bool,
) -> Res<Value> {
    answer_by(store, ws, rec_id, choice, other, dry_run, take_lock, "human")
}

/// [`answer`] recorded for `by` (`human`, or `auto-precheck` for a pre-check decision, DECISIONS RA-3): the rule, source and
/// evidence of the correction name it; the row keeps `fix_human` so no rule overrides the answer.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub fn answer_by(
    store: &dyn Store,
    ws: &Workspace,
    rec_id: &str,
    choice: Option<&str>,
    other: Option<&str>,
    dry_run: bool,
    take_lock: bool,
    by: &str,
) -> Res<Value> {
    let qp = review_path(ws);
    let mut data = read_json(&qp).unwrap_or_else(|| json!({"items": []}));
    let item_i = data["items"]
        .as_array()
        .and_then(|a| a.iter().position(|q| q["rec_id"].as_str() == Some(rec_id)));
    let rows: BTreeMap<String, Row> = rows(store)?
        .into_iter()
        .map(|r| (s(&r, "rec_id").unwrap_or("").to_string(), r))
        .collect_btree();
    let Some(r) = rows.get(rec_id) else {
        return Err(Error::new(
            ErrorCode::InvalidRequest,
            format!("unknown commitment {rec_id}"),
        ));
    };
    let ch = choice.unwrap_or("");
    let act = if ch.starts_with("cfix:") {
        ch.split(':').nth(1).unwrap_or("").to_string()
    } else if other.is_some_and(|o| !o.is_empty()) {
        "other".into()
    } else {
        "skip".into()
    };
    let mut new: Map<String, Value> = Map::new();
    if act == "apply"
        && let Some(i) = item_i
    {
        new = data["items"][i]
            .get("proposed")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
    } else if act == "other" {
        new = parse_fix(other);
    } else if act == "hide" {
        new.insert(
            "flags".into(),
            set_flag(&flags_of(s(r, "flags")), &["noise"], &[]),
        );
    }
    if let Some(o) = new.shift_remove("owner") {
        let eid = match o.as_str().filter(|x| !x.is_empty()) {
            Some(x) => store.resolve_entity(x)?,
            None => None,
        };
        new.insert("owner_surface".into(), o);
        new.insert("owner_entity_id".into(), eid.map_or(Value::Null, |e| json!(e)));
    }
    new.shift_remove("addressee"); // computed at read time, never stored
    if act == "keep" || act == "skip" || new.is_empty() {
        if !dry_run
            && act == "keep"
            && let Some(i) = item_i
        {
            data["items"][i]["state"] = json!("answered");
            data["items"][i]["answer"] = json!("keep");
            write_json(&qp, &data)?;
        }
        return Ok(json!({"action": act, "changed": 0}));
    }
    let base = new
        .get("flags")
        .cloned()
        .unwrap_or_else(|| r.get("flags").cloned().unwrap_or(Value::Null));
    new.insert(
        "flags".into(),
        set_flag(&flags_of(base.as_str()), &["fix_human"], &[]),
    );
    let old: Map<String, Value> = new
        .keys()
        .map(|k| (k.clone(), r.get(k).cloned().unwrap_or(Value::Null)))
        .collect();
    let mut e = json!({"rec_id": rec_id, "doc": doc_key(s(r, "source_doc").unwrap_or("")), "rules": [by], "set": new, "old": old,
                       "evidence": [format!("{by}: {}", choice.filter(|c| !c.is_empty()).or(other).unwrap_or("None"))], "source": by});
    if act == "hide" {
        e["hide"] = json!("noise");
    }
    if dry_run {
        return Ok(json!({"action": act, "changed": 1, "set": e["set"]}));
    }
    let now = ws.now_iso();
    let stamp: String = now.chars().filter(char::is_ascii_digit).take(14).collect();
    let stamp = format!(
        "{}T{}000000Z",
        &stamp[..8.min(stamp.len())],
        stamp.get(8..).unwrap_or("")
    );
    let undo = ws
        .corpus_out()
        .join("undo")
        .join(format!("commitment-{by}-{stamp}-{rec_id}.json"));
    let mut corr = Map::new();
    corr.insert(rec_id.to_string(), e);
    let res = apply(store, ws, &json!({"corrections": corr}), &undo, take_lock)?;
    if let Some(i) = item_i {
        data["items"][i]["state"] = json!("answered");
        data["items"][i]["answer"] = json!(act);
        write_json(&qp, &data)?;
    }
    Ok(json!({"action": act, "changed": res["applied"], "undo_file": res["undo_file"]}))
}

/// `digest(store)`: sha256 of every commitment row (`rec_id` order), each `json.dumps(row, sort_keys=True, default=str)`: the
/// before / after / undo check (byte-identical to the reference).
pub fn digest(store: &dyn Store) -> Res<String> {
    use sha2::Digest as _;
    let mut h = sha2::Sha256::new();
    for r in rows(store)? {
        h.update(tks_core::pyval::py_json_dumps_sorted(&Value::Object(r)).as_bytes());
    }
    Ok(h.finalize().iter().fold(String::new(), |mut s, b| {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
        s
    }))
}

fn plan_out(p: &Value) -> Value {
    let corr = p["corrections"].as_object().cloned().unwrap_or_default();
    let mut keys: Vec<&String> = corr.keys().collect();
    keys.sort_dyn();
    json!({"corrections": keys.iter().map(|k| corr[*k].clone()).collect::<Vec<_>>(), "counts": p["counts"], "rows": p.get("rows").cloned().unwrap_or(Value::Null)})
}

/// The harness operations of the Level-1 writer CLI (`tks.cli.commitments fix`, conformance `_harness`): `fix.plan`, `fix.apply`,
/// `fix.undo`, `fix.reapply`, `fix.import_review`, `fix.status`, `commitments.rebuild`. `tmp` is the harness scratch directory, `n` the call number.
/// `None`: not one of these operations.
#[allow(clippy::too_many_lines)]
pub fn harness(
    store: &dyn Store,
    ws: &Workspace,
    op: &str,
    args: &Value,
    tmp: &Path,
    n: usize,
) -> Option<Res<Value>> {
    let rules_of = |a: &Value| -> Vec<String> {
        a.get("rules")
            .and_then(Value::as_array)
            .filter(|r| !r.is_empty())
            .map_or_else(
                || ALL_RULES.iter().map(|s| (*s).to_string()).collect(),
                |r| r.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
            )
    };
    let docs_of = |a: &Value| -> Option<Vec<String>> {
        a.get("docs")
            .and_then(Value::as_array)
            .filter(|d| !d.is_empty())
            .map(|d| {
                d.iter()
                    .filter_map(Value::as_str)
                    .map(tks_engine::revisions::new_doc_id)
                    .collect()
            })
    };
    let run = || -> Res<Value> {
        match op {
            "fix.plan" => {
                let rl = rules_of(args);
                let rr: Vec<&str> = rl.iter().map(String::as_str).collect();
                Ok(plan_out(&plan(store, ws, &rr, docs_of(args).as_deref(), None)?))
            }
            "fix.apply" => {
                let rl = rules_of(args);
                let rr: Vec<&str> = rl.iter().map(String::as_str).collect();
                let p = plan(store, ws, &rr, docs_of(args).as_deref(), None)?;
                let r = apply(
                    store,
                    ws,
                    &p,
                    &tmp.join("undo").join(format!("fix-{n:04}.json")),
                    true,
                )?;
                Ok(json!({"applied": r["applied"], "undo_file": r["undo_file"], "plan": plan_out(&p)}))
            }
            "fix.undo" => undo(
                store,
                ws,
                Path::new(args["undo_file"].as_str().unwrap_or("")),
                true,
            ),
            "fix.reapply" => reapply(store, ws),
            "fix.import_review" => {
                let f = tmp.join(format!("review-{n:04}.jsonl"));
                let body: String =
                    args["items"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .fold(String::new(), |mut b, x| {
                            b.push_str(&tks_core::pyval::py_json_dumps(x));
                            b.push('\n');
                            b
                        });
                std::fs::write(&f, body).map_err(|e| Error::new(ErrorCode::Internal, e.to_string()))?;
                let source = args.get("source").and_then(Value::as_str).unwrap_or("review");
                let res = import_review(store, ws, &f, source, true)?;
                let prov = tks_engine::read::Provenance::default();
                let rt = tks_engine::read::Retriever::new(store, Some(&ws.corpus_dir), &prov)?;
                let ranked = rank_queue(&rt, res["queue"].as_array().cloned().unwrap_or_default())?;
                let mut out = json!({"plan": plan_out(&res["plan"]), "queue": ranked, "covered": res["covered"], "unknown": res["unknown"]});
                if !args.get("dry_run").is_some_and(tks_core::pyval::truthy) {
                    let a = apply(
                        store,
                        ws,
                        &res["plan"],
                        &tmp.join("undo").join(format!("review-{n:04}.json")),
                        true,
                    )?;
                    write_queue(ws, &ranked)?;
                    out["applied"] = a["applied"].clone();
                }
                Ok(out)
            }
            "fix.status" => {
                let side = load_sidecar(&ws.corpus_out())["corrections"]
                    .as_object()
                    .cloned()
                    .unwrap_or_default();
                let q = read_json(&review_path(ws)).unwrap_or_else(|| json!({"items": []}));
                let mut hid: BTreeMap<String, usize> = BTreeMap::new();
                for r in store.query("SELECT flags FROM commitments ORDER BY rec_id", &[])? {
                    if let Some(h) = hidden_reason(s(&r, "flags")) {
                        *hid.entry(h.to_string()).or_default() += 1;
                    }
                }
                let mut by_rule: BTreeMap<String, usize> = BTreeMap::new();
                for e in side.values() {
                    for x in e["rules"].as_array().into_iter().flatten() {
                        *by_rule.entry(tks_core::pyval::py_str(x)).or_default() += 1;
                    }
                }
                let mut queue: BTreeMap<String, usize> = BTreeMap::new();
                for i in q["items"].as_array().into_iter().flatten() {
                    *queue
                        .entry(
                            i.get("state")
                                .map_or_else(|| "None".into(), tks_core::pyval::py_str),
                        )
                        .or_default() += 1;
                }
                Ok(
                    json!({"corrections": side.len(), "by_rule": by_rule, "hidden": hid, "queue": queue, "digest": digest(store)?}),
                )
            }
            "commitments.rebuild" => {
                // `commitments apply` from the saved answers (it re-applies the stored corrections), then the corrections again
                store.execute("DELETE FROM commitments", &[])?;
                tks_engine::commitments::apply(ws, store)?;
                reapply(store, ws)
            }
            _ => Err(Error::new(ErrorCode::InvalidRequest, op.to_string())),
        }
    };
    matches!(
        op,
        "fix.plan"
            | "fix.apply"
            | "fix.undo"
            | "fix.reapply"
            | "fix.import_review"
            | "fix.status"
            | "commitments.rebuild"
    )
    .then(run)
}
