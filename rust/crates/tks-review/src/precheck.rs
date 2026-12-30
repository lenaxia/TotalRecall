//! The pack pre-check: before an item reaches the daily review pack, the evidence is prepared, two
//! independent model judges (an agent sub-step of the daily run, `docs/sop/daily.md`; each
//! judge follows `docs/sop/precheck-judge.md`) answer it with quotes, and this module
//! applies what they agree on. The binary only PREPARES (`prepare`) and APPLIES (`apply`); it never judges.
//!
//! Outcomes of [`apply`] per item, with every switch of `policies.poc.precheck` (`workspace.json`) OFF by default:
//! * `auto_resolve` (RA-3): both judges call the item already-answered or obsolete, give the SAME answer, each with a quote the binary
//!   finds in the cited document, both at `min_confidence` or above, the answer is one the pack can apply (an alias of a registry
//!   entity, noise, a new entity that passes the GQ-13 guard, a commitment apply / keep / hide), and the item is not a person's name
//!   turned into a new entity. Applied as an automatic decision (`actor` `auto-precheck`, `flagged`), undone by `precheck undo RUN`.
//! * `promote` (RA-6, Part C, the E4 verifier): both judges agree on an alias of a registry entity or a new entity with verified quotes
//!   and high confidence, the group is seen in at least `promote_min_docs` documents and is no task phrase; applied like `auto_resolve`.
//! * `prefill` (RA-4): both judges agree on the answer and neither calls it needs-human: the pack shows it as key `a` with the
//!   evidence (`prefill.json`, read by [`crate::pack`]), the person confirms with one key.
//! * everything else stays as it is today.

use crate::Result;
use crate::bound::{Assessment, assess};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use tks_core::CollectBTree;
use tks_core::SortDyn;
use tks_core::{Error, ErrorCode};
use tks_store::Store;
use tks_workspace::Workspace;

/// The actor of every pre-check decision.
pub const ACTOR: &str = "auto-precheck";
/// The classes a judge gives.
pub const CLASSES: [&str; 4] = [
    "already-answered",
    "answerable-from-evidence",
    "needs-human",
    "obsolete",
];

/// `policies.poc.precheck` of `workspace.json`; every switch OFF by default.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // one switch per outcome, as the policy file names them
pub struct Policy {
    pub enabled: bool,
    pub auto_resolve: bool,
    pub prefill: bool,
    pub promote: bool,
    /// blocking items prepared per run (the pack window plus what auto-resolving moves up)
    pub items: usize,
    pub min_confidence: f64,
    pub promote_min_docs: usize,
    pub promote_min_confidence: f64,
    /// the split and alias-of-another-entity choices in group questions (RA-2); independent of `enabled`
    pub choices: bool,
    /// the generic proposal fixes (RA-1); independent of `enabled`
    pub proposals: bool,
    /// a member that is an abbreviation shorter than this (`policies.poc.backlog.min_acronym_len`, CB-2) is never decided
    /// automatically: a short acronym has more than one meaning across documents (RA-5)
    pub min_acronym_len: usize,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_resolve: false,
            prefill: false,
            promote: false,
            items: 30,
            min_confidence: 0.8,
            promote_min_docs: 2,
            promote_min_confidence: 0.85,
            choices: false,
            proposals: false,
            min_acronym_len: 5,
        }
    }
}

/// The policy of a workspace (`policies.poc.precheck`, as `WorkspacePolicies` read and checked it when the workspace opened: D31,
/// a value of the wrong type refuses the workspace instead of taking the default here); a missing key keeps the default.
#[must_use]
pub fn policy(ws: &Workspace) -> Policy {
    let mut p = policy_of(&Value::Object(ws.policies.precheck.clone()));
    p.min_acronym_len = usize::try_from(ws.policies.backlog.min_acronym_len.max(0)).unwrap_or(5);
    p
}

/// Is `s` a short abbreviation (2 to `min_len - 1` capitals or digits, a plural `s` allowed)?
#[must_use]
pub fn short_acronym(s: &str, min_len: usize) -> bool {
    let t = s.trim();
    let t = t
        .strip_suffix('s')
        .filter(|x| x.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()))
        .unwrap_or(t);
    let n = t.chars().count();
    (2..min_len).contains(&n)
        && t.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        && t.chars().any(|c| c.is_ascii_uppercase())
}

/// [`policy`] from the `precheck` object itself.
#[must_use]
#[allow(clippy::many_single_char_names)]
pub fn policy_of(p: &Value) -> Policy {
    let d = Policy::default();
    let b = |k: &str, v: bool| p.get(k).and_then(Value::as_bool).unwrap_or(v);
    let f = |k: &str, v: f64| p.get(k).and_then(Value::as_f64).unwrap_or(v);
    let n = |k: &str, v: usize| {
        p.get(k)
            .and_then(Value::as_u64)
            .and_then(|x| usize::try_from(x).ok())
            .unwrap_or(v)
    };
    let enabled = b("enabled", d.enabled);
    Policy {
        enabled,
        auto_resolve: enabled && b("auto_resolve", d.auto_resolve),
        prefill: enabled && b("prefill", d.prefill),
        promote: enabled && b("promote", d.promote),
        items: n("items", d.items).clamp(1, 200),
        min_confidence: f("min_confidence", d.min_confidence),
        promote_min_docs: n("promote_min_docs", d.promote_min_docs).max(2),
        promote_min_confidence: f("promote_min_confidence", d.promote_min_confidence),
        choices: b("choices", d.choices),
        proposals: b("proposals", d.proposals),
        min_acronym_len: d.min_acronym_len,
    }
}

/// `<corpus>/precheck/`: prepared item files, `prefill.json`, `runs/<run>.json` (what one apply did, for undo).
#[must_use]
pub fn dir(ws: &Workspace) -> PathBuf {
    ws.corpus_dir.join("precheck")
}

fn ioe(what: &str, e: &std::io::Error) -> Error {
    Error::new(ErrorCode::Internal, format!("{what}: {e}"))
}

fn bad(msg: impl Into<String>) -> Error {
    Error::new(ErrorCode::InvalidRequest, msg)
}

fn write_json(p: &Path, v: &Value) -> Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| ioe("create precheck dir", &e))?;
    }
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, tks_core::pyjson::dumps_indent(v, 1)).map_err(|e| ioe("write precheck file", &e))?;
    std::fs::rename(&tmp, p).map_err(|e| ioe("rename precheck file", &e))
}

fn read_json(p: &Path) -> Option<Value> {
    std::fs::read_to_string(p)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
}

/// The fingerprint of an item: its key and everything an answer rests on (members, documents, the proposed fix). A judged item
/// whose fingerprint changed is judged again; a pre-fill whose fingerprint changed is not shown.
#[must_use]
pub fn fingerprint(key: &str, members: &[String], docs: &[String], extra: &str) -> String {
    let m = members.join("\u{1f}");
    let d = docs.join("\u{1f}");
    tks_core::ids::stable_hex(
        "precheck",
        &[
            tks_core::ids::Part::Str(key),
            tks_core::ids::Part::Str(&m),
            tks_core::ids::Part::Str(&d),
            tks_core::ids::Part::Str(extra),
        ],
        24,
    )
    .unwrap_or_default()
}

/// The fingerprint of one blocking item of an assessment.
#[must_use]
pub fn item_fingerprint(a: &Assessment<'_>, x: &crate::bound::Item) -> String {
    if let Some(gi) = x.group {
        let g = &a.st.groups[gi];
        let docs: Vec<String> = g.docs.iter().cloned().collect();
        fingerprint(&x.key, &g.members, &docs, "")
    } else {
        let corr = x.correction.as_ref().map(ToString::to_string).unwrap_or_default();
        fingerprint(&x.key, &x.members, &[], &corr)
    }
}

/// Per-judge verdicts keyed by item key; a later line for the same key replaces an earlier one.
#[allow(clippy::many_single_char_names)]
fn read_verdicts(p: &Path) -> Result<BTreeMap<String, Value>> {
    let t = std::fs::read_to_string(p).map_err(|e| ioe(&format!("read verdicts {}", p.display()), &e))?;
    let mut out = BTreeMap::new();
    for (n, l) in t.lines().enumerate() {
        let l = l.trim();
        if l.is_empty() {
            continue;
        }
        let v: Value = serde_json::from_str(l).map_err(|e| bad(format!("{}:{}: {e}", p.display(), n + 1)))?;
        let Some(k) = v.get("key").and_then(Value::as_str) else {
            return Err(bad(format!("{}:{}: a verdict needs \"key\"", p.display(), n + 1)));
        };
        out.insert(k.to_string(), v);
    }
    Ok(out)
}

/// Text as quotes are compared: case folded, markup and quote marks dropped, whitespace collapsed.
#[must_use]
pub fn norm_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = true;
    for c in s.chars().flat_map(char::to_lowercase) {
        let c = match c {
            '\u{2018}' | '\u{2019}' | '\u{91}' | '\u{92}' | '`' => '\'',
            '\u{201c}' | '\u{201d}' | '\u{93}' | '\u{94}' => '"',
            '\u{2013}' | '\u{2014}' => '-',
            '\u{a0}' => ' ',
            _ => c,
        };
        if matches!(c, '*' | '_' | '#' | '>' | '|' | '"' | '\'' | '\\') {
            continue;
        }
        if c.is_whitespace() {
            if !space {
                out.push(' ');
                space = true;
            }
        } else {
            out.push(c);
            space = false;
        }
    }
    out.trim_end().to_string()
}

/// Does `quote` stand in the text of document `doc` (normalised; a quote cut with `...` / `…` is matched piece by piece, in order)?
#[must_use]
pub fn quote_in(doc_text: &str, quote: &str) -> bool {
    let d = norm_text(doc_text);
    let pieces: Vec<String> = quote
        .split("...")
        .flat_map(|p| p.split('…'))
        .map(norm_text)
        .filter(|p| p.chars().count() >= 12)
        .collect();
    if pieces.is_empty() {
        return false;
    }
    let mut at = 0;
    for p in pieces {
        match d[at..].find(&p) {
            Some(i) => at += i + p.len(),
            None => return false,
        }
    }
    true
}

/// The verified quotes of one verdict: those found in the text of the document they cite.
fn verified(v: &Value, load: &dyn Fn(&str) -> Option<String>) -> Vec<Value> {
    v.get("quotes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|q| {
            let doc = q.get("doc_id").and_then(Value::as_str).unwrap_or("");
            let quote = q.get("quote").and_then(Value::as_str).unwrap_or("");
            !doc.is_empty() && load(doc).is_some_and(|t| quote_in(&t, quote))
        })
        .cloned()
        .collect()
}

/// An answer as the judges are compared on it: trimmed, lower-cased type names, `cfix:<act>` without the record id, split parts sorted.
#[must_use]
pub fn norm_answer(a: &str) -> String {
    let a = a.trim();
    let a = a.strip_prefix("other:").map_or(a, str::trim);
    if let Some(rest) = a.strip_prefix("cfix:") {
        let act = rest.split(':').next().unwrap_or("");
        return format!("cfix:{act}");
    }
    if let Some(rest) = a.strip_prefix(tks_triage::people::PREFIX) {
        // PC-1: the same people in any order
        let mut ids: Vec<String> = rest.split('+').map(|x| x.trim().to_string()).collect();
        ids.sort_dyn();
        ids.dedup();
        return format!("{}{}", tks_triage::people::PREFIX, ids.join("+"));
    }
    if let Some(rest) = a.strip_prefix("new:") {
        return format!("new:{}", rest.split(':').next().unwrap_or("").to_lowercase());
    }
    if let Some(rest) = a.strip_prefix("split:") {
        let mut parts: Vec<String> = rest
            .split(';')
            .map(|p| {
                let (m, x) = p.split_once('=').unwrap_or((p, ""));
                format!("{}={}", m.trim().to_lowercase(), norm_answer(x))
            })
            .filter(|p| p != "=")
            .collect();
        parts.sort_dyn();
        return format!("split:{}", parts.join(";"));
    }
    if let Some(rest) = a.strip_prefix("alias:") {
        return format!("alias:{}", rest.trim());
    }
    if let Some(rest) = a.strip_prefix("anchor:") {
        return format!("anchor:{}", rest.trim());
    }
    a.to_lowercase()
}

/// Prepare the first `items` blocking items in pack order: what the judges answer from (`precheck/prepared-<stamp>.json`).
/// Items already judged with the same fingerprint are left out (`skipped_judged`).
pub fn prepare(store: &dyn Store, ws: &Workspace, items: usize, offset: usize) -> Result<Value> {
    prepare_focus(store, ws, items, offset, 1)
}

/// [`prepare`] for a review focused on `min_docs` (SG-5): the items the focused daily pack offers.
///
/// # Errors
/// As [`prepare`].
pub fn prepare_focus(
    store: &dyn Store,
    ws: &Workspace,
    items: usize,
    offset: usize,
    min_docs: usize,
) -> Result<Value> {
    let prov = tks_engine::read::provenance_of(store)?;
    let rt = tks_engine::read::Retriever::new(store, Some(&ws.corpus_dir), &prov)?;
    let mut a = assess(store, ws, &rt)?;
    if min_docs > 1 {
        a.focus(min_docs)?;
    }
    prepare_of(&a, ws, items, offset)
}

/// [`prepare`] over an existing assessment.
#[allow(clippy::too_many_lines)]
pub fn prepare_of(a: &Assessment<'_>, ws: &Workspace, items: usize, offset: usize) -> Result<Value> {
    let store = a.answers.store;
    let judged = read_json(&dir(ws).join("judged.json")).unwrap_or_else(|| json!({}));
    let (qs, index) = crate::pack::page_of(a, ws, items, offset, false)?;
    let page: Vec<_> = a.blocking().into_iter().skip(offset).take(items).collect();
    let mut out = Vec::new();
    let mut skipped = 0usize;
    let pol = policy(ws);
    let prov = tks_anchors::load(&ws.corpus_dir);
    let known = if prov.is_empty() {
        Vec::new()
    } else {
        tks_anchors::load_known(store).map_err(|e| bad(e.message))?
    };
    for ((x, q), e) in page.into_iter().zip(qs).zip(index) {
        let fp = item_fingerprint(a, x);
        if judged.get(&x.key).and_then(Value::as_str) == Some(fp.as_str()) {
            skipped += 1;
            continue;
        }
        let mut it = Map::new();
        it.insert("key".into(), json!(x.key));
        it.insert("fingerprint".into(), json!(fp));
        it.insert("kind".into(), json!(x.kind));
        it.insert("qid".into(), q["id"].clone());
        it.insert("text".into(), q["text"].clone());
        it.insert("quote".into(), q["quote"].clone());
        it.insert("choices".into(), e["choices"].clone());
        let acc = q["keys"]["a"].as_str().unwrap_or("");
        let proposed = e["choices"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| c["label"].as_str() == Some(acc))
            .map_or(Value::Null, |c| c["answer"].clone());
        it.insert("proposal".into(), proposed);
        it.insert("effect".into(), q["effect"].clone());
        if let Some(gi) = x.group {
            let g = &a.st.groups[gi];
            it.insert("head".into(), json!(g.head));
            it.insert("members".into(), json!(g.members));
            it.insert("type_guess".into(), json!(g.type_guess));
            it.insert("docs".into(), json!(g.docs));
            it.insert("n_docs".into(), json!(g.docs.len()));
            it.insert("task_phrase".into(), json!(g.task_phrase));
            it.insert("person_like".into(), json!(g.person.like));
            let sugg: Vec<Value> = tks_triage::evidence::suggest(store, &a.st, g, 5)?
                .into_iter()
                .map(|s| {
                    json!({"entity_id": s.entity_id, "name": s.name, "type": s.ty, "score": s.score, "band": s.band,
                           "reasons": s.reasons, "via": s.via})
                })
                .collect();
            it.insert("suggestions".into(), Value::Array(sugg));
            let ev: Vec<Value> = tks_triage::evidence::pick_evidence(g, 6)
                .into_iter()
                .map(|e| json!({"doc_id": e.doc, "quote": e.quote}))
                .collect();
            it.insert("evidence".into(), Value::Array(ev));
            if let Some(an) = anchor_of(&prov, &known, g, pol.promote_min_docs) {
                // RA-7: a provisional entity with enough documents is a promotion candidate through the same judges
                let label = format!(
                    "Promote provisional {} {} ({} doc(s))",
                    an["type"].as_str().unwrap_or(""),
                    an["name"].as_str().unwrap_or(""),
                    an["docs"]
                );
                if let Some(c) = it.get_mut("choices").and_then(Value::as_array_mut) {
                    c.insert(0, json!({"label": label, "answer": format!("anchor:{}", an["entity_id"].as_str().unwrap_or(""))}));
                }
                it.insert("anchor".into(), an);
            }
        } else {
            let row = &a.answers.rows[&x.members[0]];
            let s = |k: &str| tks_store::row_str(row, k).map_or(Value::Null, |v| json!(v));
            it.insert("head".into(), e["head"].clone());
            it.insert("members".into(), json!(x.members));
            it.insert(
                "record".into(),
                json!({"rec_id": x.members[0], "doc_id": s("source_doc"), "kind": s("kind"), "text": s("text"), "quote": s("quote"),
                       "owner": s("owner_surface"), "status": s("status"), "due": s("due"), "correction": x.correction}),
            );
            let doc = tks_store::row_str(row, "source_doc").unwrap_or("").to_string();
            it.insert("docs".into(), json!([doc]));
            it.insert("n_docs".into(), json!(1));
        }
        out.push(Value::Object(it));
    }
    let now = ws.now_iso();
    let stamp: String = now.chars().filter(char::is_ascii_alphanumeric).collect();
    let path = dir(ws).join(format!("prepared-{stamp}.json"));
    let doc = json!({"version": 1, "prepared_at": now, "offset": offset, "window": items, "skipped_judged": skipped,
                     "items": out});
    write_json(&path, &doc)?;
    Ok(
        json!({"path": path.to_string_lossy(), "items": doc["items"].as_array().map_or(0, Vec::len),
              "skipped_judged": skipped}),
    )
}

/// The provisional entity (EA-1) a group's member is a form of, with at least `min_docs` documents; `None` for a first-name match.
fn anchor_of(
    prov: &tks_anchors::Provisional,
    known: &[tks_anchors::scan::Known],
    g: &tks_triage::Group,
    min_docs: usize,
) -> Option<Value> {
    if prov.is_empty() {
        return None;
    }
    for m in &g.members {
        for x in prov.matches(m, known) {
            let how = x["how"].as_str().unwrap_or("");
            let eid = x["entity"]["entity_id"].as_str().unwrap_or("");
            if !matches!(how, "provisional_name" | "provisional_alias") || !eid.starts_with("anchor:") {
                continue;
            }
            let docs = usize::try_from(x["docs"].as_u64().unwrap_or(0)).unwrap_or(0);
            if docs < min_docs {
                continue;
            }
            let b = prov.get(eid).map_or(Value::Null, |e| prov.block(e));
            return Some(
                json!({"entity_id": eid, "type": x["entity"]["type"], "name": x["entity"]["name"], "kind": x["kind"],
                               "docs": docs, "member": m, "aliases": b["aliases"], "evidence": b["evidence"]}),
            );
        }
    }
    None
}

/// What one item became in an apply.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Outcome {
    AutoResolved,
    Promoted,
    Prefilled,
    Human,
    Unjudged,
}

impl Outcome {
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::AutoResolved => "auto_resolved",
            Self::Promoted => "promoted",
            Self::Prefilled => "prefilled",
            Self::Human => "human",
            Self::Unjudged => "unjudged",
        }
    }
}

/// What the member-kind guards (RG-1, RG-2, [`crate::precheck_guard`]) read: the registered things and a person lookup.
pub struct Guard<'a> {
    pub reg: &'a crate::precheck_guard::Registry,
    pub person: &'a dyn Fn(&str) -> Option<String>,
}

impl std::fmt::Debug for Guard<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Guard")
            .field("reg", self.reg)
            .finish_non_exhaustive()
    }
}

/// The decision of the two verdicts on one prepared item, before anything is written: `(outcome, answer, why)`. The guards read only
/// the item itself (its anchor block and suggestions name the target; no person resolves); [`judge_pair_guarded`] reads the store.
pub fn judge_pair(
    item: &Value,
    va: Option<&Value>,
    vb: Option<&Value>,
    pol: &Policy,
    load: &dyn Fn(&str) -> Option<String>,
    entity_exists: &dyn Fn(&str) -> bool,
) -> (Outcome, Option<String>, String) {
    let reg = crate::precheck_guard::Registry::default();
    let none = |_: &str| -> Option<String> { None };
    judge_pair_guarded(
        item,
        va,
        vb,
        pol,
        load,
        entity_exists,
        &Guard {
            reg: &reg,
            person: &none,
        },
    )
}

/// [`judge_pair`] with the registry the guards look members up in.
#[allow(clippy::too_many_lines)]
pub fn judge_pair_guarded(
    item: &Value,
    va: Option<&Value>,
    vb: Option<&Value>,
    pol: &Policy,
    load: &dyn Fn(&str) -> Option<String>,
    entity_exists: &dyn Fn(&str) -> bool,
    guard: &Guard<'_>,
) -> (Outcome, Option<String>, String) {
    let (Some(a), Some(b)) = (va, vb) else {
        return (Outcome::Unjudged, None, "a verdict is missing".into());
    };
    let cls = |v: &Value| v.get("class").and_then(Value::as_str).unwrap_or("").to_string();
    let (ca, cb) = (cls(a), cls(b));
    let ans = |v: &Value| v.get("answer").and_then(Value::as_str).unwrap_or("").to_string();
    let (na, nb) = (norm_answer(&ans(a)), norm_answer(&ans(b)));
    let is_entity = item["kind"].as_str() == Some("entity");
    // RG-2: both judges split, and every member names registry Persons: the split is pre-filled whatever the class labels say
    if is_entity && na.starts_with("split") && nb.starts_with("split") {
        let members: Vec<String> = item["members"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        if let Some(p) = crate::precheck_guard::people_split(&members, guard.person) {
            if pol.prefill {
                return (
                    Outcome::Prefilled,
                    Some(p),
                    "both judges split; every member names a registry Person: pre-filled as that split, never automatic (RG-2)"
                        .into(),
                );
            }
            return (Outcome::Human, Some(p), "pre-fill is off".into());
        }
    }
    if na.is_empty() || na != nb {
        return (Outcome::Human, None, format!("the judges differ ({na} / {nb})"));
    }
    if ca == "needs-human"
        || cb == "needs-human"
        || !CLASSES.contains(&ca.as_str())
        || !CLASSES.contains(&cb.as_str())
    {
        return (Outcome::Human, None, format!("class {ca} / {cb}"));
    }
    let answer = ans(a);
    // RG-1: an alias / anchor answer that would fold a milestone, a code review or a package of the thing into it
    if is_entity
        && (na.starts_with("alias:") || na.starts_with("anchor:"))
        && let Some((kept, subs)) = crate::precheck_guard::guarded(item, &answer, &na, guard.reg)
    {
        let what: Vec<String> = subs
            .iter()
            .map(|s| format!("{} ({})", s.member, s.kind.as_str()))
            .collect();
        if pol.prefill {
            return (
                Outcome::Prefilled,
                Some(kept),
                format!(
                    "both judges agree; {} names a part of the thing, kept apart: pre-filled only, never automatic (RG-1)",
                    what.join(", ")
                ),
            );
        }
        return (Outcome::Human, Some(kept), "pre-fill is off".into());
    }
    // the answers the binary can apply without a person: an alias of a registry entity, noise, a new entity, a commitment act
    let anchor_ok = item["anchor"]["entity_id"]
        .as_str()
        .is_some_and(|e| na == format!("anchor:{e}"));
    let applicable = if is_entity {
        anchor_ok
            || na == "noise"
            || na
                .strip_prefix("alias:")
                .is_some_and(|e| !e.is_empty() && entity_exists(e))
            || ["new:service", "new:project", "new:team", "new:concept"].contains(&na.as_str())
    } else {
        ["cfix:apply", "cfix:keep", "cfix:hide"].contains(&na.as_str())
    };
    let conf = |v: &Value| v.get("confidence").and_then(Value::as_f64).unwrap_or(0.0);
    let (qa, qb) = (verified(a, load), verified(b, load));
    let n_docs = item["n_docs"].as_u64().unwrap_or(0);
    let task = item.get("task_phrase").is_some_and(|t| !t.is_null());
    let person = item.get("person_like").and_then(Value::as_bool).unwrap_or(false);
    // GQ-13: never an automatic new entity from one document or a task phrase (or a person's name: a person needs a login)
    let new_guard_ok = !na.starts_with("new:") || (n_docs >= 2 && !task && !person);
    let acronym = item["members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|m| short_acronym(m, pol.min_acronym_len));
    let new_guard_ok = new_guard_ok && !acronym;
    let stated = |c: &str| c == "already-answered" || c == "obsolete";
    if pol.auto_resolve
        && stated(&ca)
        && stated(&cb)
        && applicable
        && new_guard_ok
        && !qa.is_empty()
        && !qb.is_empty()
        && conf(a) >= pol.min_confidence
        && conf(b) >= pol.min_confidence
    {
        return (
            Outcome::AutoResolved,
            Some(answer),
            "stated; both judges; quotes verified".into(),
        );
    }
    let promotion = is_entity && (na.starts_with("alias:") || na.starts_with("new:") || anchor_ok);
    if pol.promote
        && promotion
        && applicable
        && new_guard_ok
        && usize::try_from(n_docs).unwrap_or(0) >= pol.promote_min_docs
        && !task
        && !qa.is_empty()
        && !qb.is_empty()
        && conf(a) >= pol.promote_min_confidence
        && conf(b) >= pol.promote_min_confidence
    {
        return (
            Outcome::Promoted,
            Some(answer),
            "verified promotion; both judges; quotes verified".into(),
        );
    }
    if pol.prefill {
        let mut why = String::from("both judges agree");
        if !applicable {
            why.push_str("; not applied automatically (answer outside the automatic set)");
        } else if !new_guard_ok {
            why.push_str(
                "; new entity from one document / a task phrase / a person: pre-filled only (GQ-13)",
            );
        }
        return (Outcome::Prefilled, Some(answer), why);
    }
    (Outcome::Human, Some(answer), "pre-fill is off".into())
}

/// PC-5: the lower of the two judges' confidences (a judge without a number counts as 0), rounded to 2 places; what a pre-filled
/// item shows before key `a` takes it.
#[must_use]
pub fn lower_confidence(a: Option<&Value>, b: Option<&Value>) -> Value {
    let c = |v: Option<&Value>| {
        v.and_then(|v| v.get("confidence"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
    };
    let m = c(a).min(c(b)).clamp(0.0, 1.0);
    json!((m * 100.0).round() / 100.0)
}

/// `Alias of <name>` / `New <Type>` / `Noise / ignore` / `Split: ...` / a commitment act: the label a pre-filled answer shows.
fn label_of(store: &dyn Store, item: &Value, answer: &str) -> Result<String> {
    let na = norm_answer(answer);
    if let Some(c) = item["choices"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|c| c["answer"].as_str().map(norm_answer).as_deref() == Some(na.as_str()))
    {
        return Ok(c["label"].as_str().unwrap_or("").to_string());
    }
    if let Some(e) = na.strip_prefix("alias:") {
        let name = store
            .entity_row(e)?
            .and_then(|r| tks_store::row_str(&r, "name").map(str::to_string))
            .unwrap_or_else(|| e.to_string());
        return Ok(format!("Alias of {name} [{e}] (pre-check)"));
    }
    if let Some(s) = na.strip_prefix("split:") {
        return Ok(format!("Split (pre-check): {s}"));
    }
    if let Some(ids) = na
        .strip_prefix(tks_triage::people::PREFIX)
        .and_then(tks_triage::people::parse_ids)
    {
        return Ok(format!("{} (pre-check)", tks_triage::people::label(store, &ids)?));
    }
    Ok(format!("{answer} (pre-check)"))
}

fn decision_of(store: &dyn Store, item: &Value, answer: &str) -> Result<Value> {
    let na = norm_answer(answer);
    if na == "noise" {
        return Ok(json!({"action": "noise"}));
    }
    if let Some(e) = na.strip_prefix("alias:") {
        return Ok(json!({"action": "alias", "entity_id": e}));
    }
    if let Some(id) = na.strip_prefix("anchor:") {
        // RG-1: a split part may name another member's own provisional anchor
        let an = if item["anchor"]["entity_id"].as_str() == Some(id) {
            &item["anchor"]
        } else {
            item[MEMBER_ANCHORS].get(id).unwrap_or(&item["anchor"])
        };
        let ty = an["type"].as_str().unwrap_or("Concept").to_string();
        let name = an["name"].as_str().unwrap_or("").to_string();
        let eid = match (
            an["kind"].as_str(),
            an["entity_id"]
                .as_str()
                .and_then(|e| e.strip_prefix("anchor:login:")),
        ) {
            (Some("login"), Some(login)) if store.entity_type(login)?.is_none() => login.to_string(),
            _ => tks_triage::unique_id(store, &name)?,
        };
        return Ok(json!({"action": "new", "type": ty, "entity_id": eid, "name": name}));
    }
    if let Some(t) = na.strip_prefix("new:") {
        let ty = tks_triage::canon_type(Some(t)).unwrap_or_else(|| t.to_string());
        let head = item["head"].as_str().unwrap_or("");
        return Ok(
            json!({"action": "new", "type": ty, "entity_id": tks_triage::unique_id(store, head)?, "name": head}),
        );
    }
    Err(bad(format!("not an automatic answer: {answer}")))
}

/// The key of the provisional anchors (`{entity id: block}`) an apply adds to an item whose answer names another member's own anchor
/// (RG-1); not in the prepared file.
pub const MEMBER_ANCHORS: &str = "member_anchors";

/// `item` with the blocks of the provisional anchors `answer` names other than the item's own anchor ([`MEMBER_ANCHORS`]).
#[must_use]
pub fn with_member_anchors(item: &Value, answer: &str, reg: &crate::precheck_guard::Registry) -> Value {
    let mut out = item.clone();
    let mut m = Map::new();
    let parts: Vec<&str> = match answer.trim().strip_prefix("split:") {
        Some(rest) => rest
            .split(';')
            .filter_map(|p| p.split_once('=').map(|(_, a)| a))
            .collect(),
        None => vec![answer],
    };
    for p in parts {
        let n = norm_answer(p);
        if let Some(id) = n.strip_prefix("anchor:")
            && item["anchor"]["entity_id"].as_str() != Some(id)
            && let Some(b) = reg.block_of(id)
        {
            m.insert(id.to_string(), b.clone());
        }
    }
    if !m.is_empty() && out.is_object() {
        out[MEMBER_ANCHORS] = Value::Object(m);
    }
    out
}

/// An answer as `clarifications.apply_pack` takes it: a provisional promotion `anchor:<id>` (whole, or one part of a split) becomes
/// `new:<Type>:<entity id>` (RA-7). In a split, only the FIRST member answered with an anchor creates it; every later member
/// answered with the same anchor becomes `alias:<entity id>` of it (PF-1), so the stored pre-fill is what runs: one entity.
pub fn pack_form(store: &dyn Store, item: &Value, ans: &str) -> Result<String> {
    let mut made: BTreeMap<String, String> = BTreeMap::new();
    let mut one = |a: &str| -> Result<String> {
        let na = norm_answer(a);
        if !na.starts_with("anchor:") {
            return Ok(a.to_string());
        }
        if let Some(eid) = made.get(&na) {
            return Ok(format!("alias:{eid}"));
        }
        let d = decision_of(store, item, a)?;
        let eid = d["entity_id"].as_str().unwrap_or("").to_string();
        made.insert(na, eid.clone());
        Ok(format!("new:{}:{eid}", d["type"].as_str().unwrap_or("")))
    };
    if let Some(rest) = ans.trim().strip_prefix("split:") {
        let mut parts = Vec::new();
        for p in rest.split(';') {
            match p.split_once('=') {
                Some((m, a)) => parts.push(format!("{}={}", m.trim(), one(a.trim())?)),
                None => parts.push(p.to_string()),
            }
        }
        return Ok(format!("split:{}", parts.join(";")));
    }
    one(ans)
}

/// Apply the two judges' verdicts to a prepared file. `dry_run` writes nothing; the report lists every item with its outcome.
#[allow(clippy::too_many_lines)]
pub fn apply(
    store: &dyn Store,
    ws: &Workspace,
    prepared: &Path,
    va: &Path,
    vb: &Path,
    dry_run: bool,
) -> Result<Value> {
    let pol = policy(ws);
    apply_with(store, ws, &pol, prepared, va, vb, dry_run)
}

/// [`apply`] under an explicit policy (tests, measurements on copies).
#[allow(clippy::too_many_lines)]
pub fn apply_with(
    store: &dyn Store,
    ws: &Workspace,
    pol: &Policy,
    prepared: &Path,
    va: &Path,
    vb: &Path,
    dry_run: bool,
) -> Result<Value> {
    let prep = read_json(prepared).ok_or_else(|| bad(format!("cannot read {}", prepared.display())))?;
    let (ja, jb) = (read_verdicts(va)?, read_verdicts(vb)?);
    let loader = tks_triage::docs::manifest_loader(ws);
    let load = |d: &str| loader.as_ref().and_then(|l| l.load(d));
    let exists = |e: &str| store.entity_type(e).ok().flatten().is_some();
    let reg = crate::precheck_guard::Registry::from_store(store, &ws.corpus_dir)?;
    let person = |p: &str| tks_triage::people::person_of(store, p).ok().flatten();
    let guard = Guard {
        reg: &reg,
        person: &person,
    };
    // the items as they are NOW: an item answered or changed since it was prepared is left alone
    let prov = tks_engine::read::provenance_of(store)?;
    let rt = tks_engine::read::Retriever::new(store, Some(&ws.corpus_dir), &prov)?;
    let a = assess(store, ws, &rt)?;
    let live: BTreeMap<String, String> = a
        .items
        .iter()
        .filter(|x| !x.dormant)
        .map(|x| (x.key.clone(), item_fingerprint(&a, x)))
        .collect_btree();
    // DN-V (D4F-7): a prepared item that is dormant now says why
    let dormant_now: BTreeMap<&str, &'static str> = a
        .items
        .iter()
        .filter_map(|x| x.dormant_reason.map(|r| (x.key.as_str(), r)))
        .collect_btree();
    let now = ws.now_iso();
    let run_id = format!(
        "pc-{}",
        now.chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
    );
    let mut prefill = read_json(&dir(ws).join("prefill.json")).unwrap_or_else(|| json!({}));
    let mut judged = read_json(&dir(ws).join("judged.json")).unwrap_or_else(|| json!({}));
    // Q3-7 (D5-5): the judged mark each item had before this run and the one it writes, kept in the run file for `undo --restore`
    let judged_before = judged.clone();
    let mut marks = Map::new();
    let mut rows = Vec::new();
    let mut tally: BTreeMap<&'static str, usize> = BTreeMap::new();
    let log_dir = ws.corpus_dir.clone();
    for item in prep["items"].as_array().into_iter().flatten() {
        let key = item["key"].as_str().unwrap_or("");
        let fp = item["fingerprint"].as_str().unwrap_or("");
        let (mut oc, answer, mut why) =
            judge_pair_guarded(item, ja.get(key), jb.get(key), pol, &load, &exists, &guard);
        let anchored = answer.as_deref().map(|ans| with_member_anchors(item, ans, &reg));
        let item = anchored.as_ref().unwrap_or(item);
        if live.get(key).map(String::as_str) != Some(fp) && oc != Outcome::Unjudged {
            oc = Outcome::Human;
            why = match dormant_now.get(key).copied() {
                Some(crate::bound::REFERENCE) => {
                    "the item is dormant now: only one design document uses the name (DN-1); a second document brings it back".into()
                }
                Some(_) => "the item is dormant now: its answer would change nothing you read".into(),
                None => "the item changed or was answered since it was prepared".into(),
            };
        }
        let mut row = json!({"key": key, "kind": item["kind"], "head": item["head"], "outcome": oc.as_str(), "answer": answer,
                             "why": why, "class": [ja.get(key).map(|v| v["class"].clone()), jb.get(key).map(|v| v["class"].clone())],
                             "quotes": ja.get(key).map(|v| v["quotes"].clone())});
        if !matches!(oc, Outcome::Unjudged) && !dry_run {
            marks.entry(key.to_string()).or_insert_with(
                || json!({"before": judged_before.get(key).cloned().unwrap_or(Value::Null)}),
            )["after"] = json!(fp);
            judged[key] = json!(fp);
        }
        match (&oc, &answer) {
            (Outcome::AutoResolved | Outcome::Promoted, Some(ans)) if !dry_run => {
                match apply_one(
                    store,
                    ws,
                    item,
                    ans,
                    &oc,
                    ja.get(key),
                    jb.get(key),
                    &log_dir,
                    &run_id,
                ) {
                    Ok(done) => row["applied"] = done,
                    Err(e) => {
                        row["outcome"] = json!("human");
                        row["why"] = json!(format!("apply failed: {}", e.message));
                        oc = Outcome::Human;
                    }
                }
            }
            (Outcome::Prefilled, Some(ans)) if !dry_run => {
                // the pack applies `new:<Type>:<id>`; a provisional promotion is written in that form (RA-7). A split's label
                // names what runs (PF-1), and the apply record keeps it beside the judges' answer.
                let run = pack_form(store, item, ans)?;
                let label = match run.strip_prefix("split:") {
                    Some(parts) => format!("Split (pre-check): {parts}"),
                    None => label_of(store, item, ans)?,
                };
                row["prefill"] = json!(run);
                let ans = &run;
                prefill[key] = json!({"fingerprint": fp, "answer": ans, "label": label, "why": why, "run": run_id,
                                      "class": row["class"], "quotes": verified(&ja[key], &load),
                                      "reason": ja[key].get("reason").cloned().unwrap_or(Value::Null),
                                      "confidence": lower_confidence(ja.get(key), jb.get(key))});
            }
            _ => {}
        }
        *tally.entry(oc.as_str()).or_insert(0) += 1;
        rows.push(row);
    }
    let report = json!({"run": run_id, "at": now, "dry_run": dry_run, "prepared": prepared.to_string_lossy(), "counts": tally,
                        "policy": {"auto_resolve": pol.auto_resolve, "prefill": pol.prefill, "promote": pol.promote,
                                   "min_confidence": pol.min_confidence}, "items": rows});
    if !dry_run {
        write_json(&dir(ws).join("prefill.json"), &prefill)?;
        write_json(&dir(ws).join("judged.json"), &judged)?;
        // the marks go to the run file only: the printed report is unchanged
        let mut stored = report.clone();
        stored[JUDGED_MARKS] = Value::Object(marks);
        write_json(&dir(ws).join("runs").join(format!("{run_id}.json")), &stored)?;
    }
    Ok(report)
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn apply_one(
    store: &dyn Store,
    ws: &Workspace,
    item: &Value,
    answer: &str,
    oc: &Outcome,
    va: Option<&Value>,
    vb: Option<&Value>,
    log_dir: &Path,
    run_id: &str,
) -> Result<Value> {
    let evidence: Vec<Value> = [va, vb]
        .into_iter()
        .flatten()
        .flat_map(|v| v["quotes"].as_array().cloned().unwrap_or_default())
        .take(4)
        .collect();
    if item["kind"].as_str() == Some("commitment") {
        let rid = item["members"][0].as_str().unwrap_or("");
        let na = norm_answer(answer);
        let act = na.strip_prefix("cfix:").unwrap_or("");
        let res = tks_commitment_fix::ops::answer_by(
            store,
            ws,
            rid,
            Some(&format!("cfix:{act}:{rid}")),
            None,
            false,
            false,
            ACTOR,
        )
        .map_err(|e| bad(e.message))?;
        return Ok(
            json!({"kind": "commitment", "rec_id": rid, "act": act, "undo_file": res["undo_file"], "evidence": evidence}),
        );
    }
    let members: Vec<String> = item["members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let d = decision_of(store, item, answer)?;
    let res = tks_triage::decide(
        store,
        &members,
        &d,
        &tks_triage::DecideOpts {
            source: ACTOR,
            actor: Some(ACTOR),
            log_dir: Some(log_dir),
            type_guess: item["type_guess"].as_str(),
            dry_run: false,
            auto: true,
        },
    )
    .map_err(|e| match e {
        tks_triage::TriageError::Decision(d) => bad(d.message),
        tks_triage::TriageError::Store(s) => s,
    })?;
    let aid = res["audit_id"].as_str().unwrap_or("").to_string();
    let action = res["action"].as_str().unwrap_or("").to_string();
    if action != "noise" {
        let key = tks_triage::key_of(item["head"].as_str().unwrap_or(""));
        let mut rule = Map::new();
        rule.insert("precheck".into(), json!(oc.as_str()));
        rule.insert("run".into(), json!(run_id));
        rule.insert("flagged".into(), json!(true));
        rule.insert("answer".into(), json!(answer));
        rule.insert(
            "classes".into(),
            json!([va.map(|v| v["class"].clone()), vb.map(|v| v["class"].clone())]),
        );
        let eff = &res["effects"];
        let promoted: Vec<Value> = eff["promoted"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| p.get("fact").cloned().unwrap_or(Value::Null))
            .collect();
        let bound_recs: BTreeSet<String> = eff["bound"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|b| b["rec"].as_str().map(str::to_string))
            .collect();
        let is_new = action != "alias";
        let mut touched = Map::new();
        touched.insert("facts".into(), Value::Array(promoted));
        touched.insert("records".into(), json!(bound_recs));
        touched.insert(
            "entity".into(),
            if is_new {
                res["entity_id"].clone()
            } else {
                Value::Null
            },
        );
        let at = ws.now_iso();
        let conf = [va, vb]
            .into_iter()
            .flatten()
            .filter_map(|v| v["confidence"].as_f64())
            .reduce(f64::min);
        let did = tks_autopromote::run::insert_decision(
            store,
            &tks_autopromote::run::NewDecision {
                surface_key: key.clone(),
                surface: item["head"].as_str().unwrap_or("").to_string(),
                state: "auto".into(),
                action: Some(if is_new { "new_entity" } else { "alias" }.into()),
                entity_id: res["entity_id"].as_str().map(str::to_string),
                confidence: conf,
                evidence: evidence.clone(),
                rule: rule.clone(),
                audit_id: Some(aid.clone()),
                touched: touched.clone(),
                detail: Some(tks_core::pyval::py_json_dumps(&json!({"members": res["forms"]}))),
                decided_at: Some(at.clone()),
                log_dir: Some(log_dir.to_path_buf()),
                ..tks_autopromote::run::NewDecision::default()
            },
        )?;
        // the decision's own registry line, as the backlog rules write it (RE-3: a rebuild replays it), stamped for the pre-check
        let line = json!({"status": "auto_decision", "surface": item["head"], "surface_key": key, "members": res["forms"],
                          "action": if is_new { "new_entity" } else { "alias" }, "entity_id": res["entity_id"],
                          "type": if is_new { d["type"].clone() } else { Value::Null }, "confidence": conf, "rule": rule,
                          "evidence": evidence, "decided_at": at, "decision_id": did, "audit_id": aid, "touched": touched,
                          "log_lines": res["log_lines"], "actor": ACTOR, "flagged": true});
        tks_triage::append_log_event(store, &aid, &line, Some(log_dir))?;
        return Ok(
            json!({"kind": "entity", "audit_id": aid, "decision_id": did, "action": action,
                         "entity_id": res["entity_id"], "evidence": evidence}),
        );
    }
    Ok(json!({"kind": "entity", "audit_id": aid, "action": action, "evidence": evidence}))
}

/// The key of a run file that records, per item whose judged mark the run wrote, `{before, after}`: the mark before the run (`null`
/// for none) and the one it wrote (Q3-7, D5-5). Run files written before debt5 have none.
pub const JUDGED_MARKS: &str = "judged_marks";

/// Undo every decision of one apply run (newest first); its pre-fills are dropped too, and the judged marks of every item of the run.
///
/// A commitment item whose undo keeps a row (a later write changed it: `skipped`; an old undo file cannot check it: `unchecked`,
/// WP04) is listed in the answer's `kept` (`[{key, undone, restored, skipped?, unchecked?, kept: true}]`) and the run file is NOT
/// marked undone; the run file's `undo.items` records every item's result, so a second undo does not undo a complete item twice.
pub fn undo(store: &dyn Store, ws: &Workspace, run_id: &str) -> Result<Value> {
    undo_with(store, ws, run_id, false)
}

/// `precheck undo RUN --restore` (Q3-7, D5-5): [`undo`], but the judged marks are RESTORED instead of dropped: an item whose mark the
/// run wrote gets back the mark it had before the run (none: removed); an item whose mark the run did not change keeps it. The answer
/// adds `restored` (`[{key, mark}]`, `mark` the mark put back or `null`) and `skipped` (`[{key, why}]`); see [`restore_judged`].
pub fn undo_restoring(store: &dyn Store, ws: &Workspace, run_id: &str) -> Result<Value> {
    undo_with(store, ws, run_id, true)
}

/// The run files of `ws` in run order, with the run ids.
fn run_files(ws: &Workspace) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir(ws).join("runs")) {
        let mut names: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        names.sort_dyn();
        for p in names {
            if let Some(v) = read_json(&p) {
                out.push((v["run"].as_str().unwrap_or("").to_string(), v));
            }
        }
    }
    out
}

/// The `key -> fingerprint` of a run's prepared file, looked up by its file name in this workspace's precheck directory (a run file
/// copied with its workspace names the original path); `None` when the file is not there.
fn prepared_fingerprints(ws: &Workspace, run: &Value) -> Option<BTreeMap<String, String>> {
    let name = Path::new(run["prepared"].as_str()?).file_name()?;
    let prep = read_json(&dir(ws).join(name))?;
    Some(
        prep["items"]
            .as_array()?
            .iter()
            .filter_map(|i| {
                Some((
                    i["key"].as_str()?.to_string(),
                    i["fingerprint"].as_str()?.to_string(),
                ))
            })
            .collect_btree(),
    )
}

/// Restore the judged marks of one run's items in `judged` (Q3-7, D5-5); returns `(restored, skipped)`.
///
/// Per item of `run`, in its order:
/// - the run wrote no mark (its outcome is `unjudged`, or it was a dry run): skipped, `not judged by this run`;
/// - the mark it wrote (`after`: its `judged_marks` record, else its prepared file's fingerprint) is no longer the item's mark, or,
///   when `after` is unknown, a later run that is not undone judged the item: skipped, `judged again since this run` (that mark stays);
///   otherwise an unknown `after` is the item's mark now;
/// - the mark before the run (`before`: its record, else the fingerprint the newest earlier run that is not undone and judged the item
///   wrote, from that run's prepared file; no such run: no mark) equals `after`: skipped, `this run did not change its mark`;
/// - otherwise the mark becomes `before` (removed when `null`): restored. When `before` cannot be known (an earlier run judged the item
///   and neither a record nor its prepared file is left), the mark is removed as plain `undo` does, and the entry says so (`why`).
///
/// `earlier` / `later`: the other runs of the workspace before / after this one, `fingerprints` reads a run's prepared file.
pub fn restore_judged(
    run: &Value,
    earlier: &[Value],
    later: &[Value],
    fingerprints: &dyn Fn(&Value) -> Option<BTreeMap<String, String>>,
    judged: &mut Map<String, Value>,
) -> (Vec<Value>, Vec<Value>) {
    let judged_by = |r: &Value, key: &str| {
        r["undone"].as_bool() != Some(true)
            && r["dry_run"].as_bool() != Some(true)
            && r["items"].as_array().into_iter().flatten().any(|i| {
                i["key"].as_str() == Some(key) && i["outcome"].as_str() != Some(Outcome::Unjudged.as_str())
            })
    };
    let record = run.get(JUDGED_MARKS).and_then(Value::as_object);
    let own_fps = std::cell::OnceCell::new();
    let (mut restored, mut skipped) = (Vec::new(), Vec::new());
    let mut seen = BTreeSet::new();
    for it in run["items"].as_array().into_iter().flatten() {
        let Some(key) = it["key"].as_str() else {
            continue;
        };
        if !seen.insert(key) {
            continue;
        }
        let skip = |why: &str| json!({"key": key, "why": why});
        let wrote = run["dry_run"].as_bool() != Some(true)
            && it["outcome"].as_str() != Some(Outcome::Unjudged.as_str());
        let rec = record.and_then(|m| m.get(key));
        if !wrote || (record.is_some() && rec.is_none()) {
            skipped.push(skip("not judged by this run"));
            continue;
        }
        let after: Option<String> = rec.map_or_else(
            || {
                own_fps
                    .get_or_init(|| fingerprints(run))
                    .as_ref()
                    .and_then(|f| f.get(key).cloned())
            },
            |r| r["after"].as_str().map(str::to_string),
        );
        let cur = judged.get(key).and_then(Value::as_str);
        let again = match &after {
            Some(a) => cur != Some(a.as_str()),
            None => later.iter().any(|r| judged_by(r, key)),
        };
        if again {
            skipped.push(skip("judged again since this run"));
            continue;
        }
        // not judged again: the mark now is the one this run wrote
        let after = after.or_else(|| cur.map(str::to_string));
        // Some(Some(fp)) / Some(None): the mark before is known (a mark / none); None: unknown
        let before: Option<Option<String>> = match rec {
            Some(r) => Some(r["before"].as_str().map(str::to_string)),
            None => match earlier.iter().rev().find(|r| judged_by(r, key)) {
                None => Some(None),
                Some(r) => fingerprints(r).and_then(|f| f.get(key).cloned()).map(Some),
            },
        };
        match before {
            Some(b) if after.is_some() && b == after => {
                skipped.push(skip("this run did not change its mark"));
            }
            Some(Some(b)) => {
                judged.insert(key.to_string(), json!(b));
                restored.push(json!({"key": key, "mark": b}));
            }
            Some(None) => {
                judged.remove(key);
                restored.push(json!({"key": key, "mark": null}));
            }
            None => {
                judged.remove(key);
                restored.push(json!({"key": key, "mark": null,
                                     "why": "the mark before this run is not recorded: removed, as plain undo does"}));
            }
        }
    }
    (restored, skipped)
}

/// The record of one commitment item's undo: its result (`restored`, and `skipped` / `unchecked` when not empty), `kept: true`
/// when the undo kept a row.
fn undo_entry(key: &Value, file: &str, res: &Value) -> Value {
    let mut e = json!({"key": key, "undone": file, "restored": res["restored"]});
    let mut partial = false;
    for k in ["skipped", "unchecked"] {
        if res[k].as_array().is_some_and(|a| !a.is_empty()) {
            e[k] = res[k].clone();
            partial = true;
        }
    }
    if partial {
        e["kept"] = json!(true);
    }
    e
}

fn undo_with(store: &dyn Store, ws: &Workspace, run_id: &str, restore: bool) -> Result<Value> {
    let p = dir(ws).join("runs").join(format!("{run_id}.json"));
    let mut rep = read_json(&p).ok_or_else(|| bad(format!("no precheck run {run_id}")))?;
    if rep["undone"].as_bool() == Some(true) {
        return Err(bad(format!("precheck run {run_id} is already undone")));
    }
    let mut undone = Vec::new();
    let mut errors = Vec::new();
    // WP05 (WP04 note): a commitment undo keeps a row a later write changed (`skipped`) or one an old undo file cannot check
    // (`unchecked`); such an item is reported in `kept`, and the run stays not undone. An earlier partial undo's complete items
    // (`undo.items` of the run file) are not undone twice.
    let mut kept = Vec::new();
    let done_before: BTreeSet<String> = rep["undo"]["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| e.get("kept").is_none())
        .filter_map(|e| e["key"].as_str().map(str::to_string))
        .collect();
    let mut records: Vec<Value> = rep["undo"]["items"].as_array().cloned().unwrap_or_default();
    records.retain(|e| e.get("kept").is_none());
    let items: Vec<Value> = rep["items"].as_array().cloned().unwrap_or_default();
    for it in items.iter().rev() {
        let Some(ap) = it.get("applied").filter(|v| !v.is_null()) else {
            continue;
        };
        if it["key"].as_str().is_some_and(|k| done_before.contains(k)) {
            continue;
        }
        let r = if ap["kind"].as_str() == Some("commitment") {
            let f = ap["undo_file"].as_str().unwrap_or("");
            tks_commitment_fix::ops::undo(store, ws, Path::new(f), false)
                .map(|res| {
                    let e = undo_entry(&it["key"], f, &res);
                    if e.get("kept").is_some() {
                        kept.push(e.clone());
                    }
                    records.push(e);
                    json!(f)
                })
                .map_err(|e| e.message)
        } else {
            let aid = ap["audit_id"].as_str().unwrap_or("");
            tks_triage::undo_audit(store, aid, Some(&ws.corpus_dir))
                .map(|m| json!(m))
                .map_err(|e| e.to_string())
        };
        match r {
            Ok(m) => {
                if !records.iter().any(|e| e["key"] == it["key"]) {
                    records.push(json!({"key": it["key"], "undone": m}));
                }
                undone.push(json!({"key": it["key"], "undone": m}));
            }
            Err(e) => errors.push(json!({"key": it["key"], "error": e})),
        }
    }
    let pf = dir(ws).join("prefill.json");
    if let Some(mut prefill) = read_json(&pf) {
        if let Some(o) = prefill.as_object_mut() {
            o.retain(|_, v| v["run"].as_str() != Some(run_id));
        }
        write_json(&pf, &prefill)?;
    }
    let jf = dir(ws).join("judged.json");
    let mut marks = None;
    if restore {
        let all = run_files(ws);
        let at = all.iter().position(|(r, _)| r == run_id).unwrap_or(all.len());
        let others = |rs: &[(String, Value)]| rs.iter().map(|(_, v)| v.clone()).collect::<Vec<_>>();
        let (earlier, later) = (others(&all[..at]), others(all.get(at + 1..).unwrap_or(&[])));
        let mut judged = read_json(&jf)
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        let fps = |r: &Value| prepared_fingerprints(ws, r);
        let (restored, skipped) = restore_judged(&rep, &earlier, &later, &fps, &mut judged);
        if jf.exists() || !restored.is_empty() {
            write_json(&jf, &Value::Object(judged))?;
        }
        marks = Some((restored, skipped));
    } else if let Some(mut judged) = read_json(&jf) {
        let keys: BTreeSet<&str> = items.iter().filter_map(|i| i["key"].as_str()).collect();
        if let Some(o) = judged.as_object_mut() {
            o.retain(|k, _| !keys.contains(k.as_str()));
        }
        write_json(&jf, &judged)?;
    }
    rep["undone"] = json!(errors.is_empty() && kept.is_empty());
    if !records.is_empty() {
        rep["undo"] = json!({"items": records});
    }
    write_json(&p, &rep)?;
    let mut out = json!({"run": run_id, "undone": undone.len(), "errors": errors});
    if !kept.is_empty() {
        out["kept"] = json!(kept);
    }
    if let Some((restored, skipped)) = marks {
        out["restored"] = json!(restored);
        out["skipped"] = json!(skipped);
    }
    Ok(out)
}

/// The pre-fill of an item when its fingerprint still matches (read by the pack).
#[must_use]
pub fn prefill_for(ws: &Workspace) -> Option<Map<String, Value>> {
    if !policy(ws).prefill {
        return None;
    }
    read_json(&dir(ws).join("prefill.json")).and_then(|v| v.as_object().cloned())
}

/// The runs, newest last, with their counts.
#[must_use]
pub fn runs(ws: &Workspace) -> Vec<Value> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir(ws).join("runs")) {
        let mut names: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        names.sort_dyn();
        for p in names {
            if let Some(v) = read_json(&p) {
                out.push(
                    json!({"run": v["run"], "at": v["at"], "counts": v["counts"], "undone": v["undone"]}),
                );
            }
        }
    }
    out
}
