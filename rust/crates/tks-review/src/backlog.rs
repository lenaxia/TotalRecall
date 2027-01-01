//! The backlog rules (port of `tks/backlog.py` `classify` / `plan` / `run`; CB-1..CB-8, GQ-1..GQ-13): generic, flagged, reversible
//! automatic decisions about the groups of the clarification queue. On by default: CB-4 `form_variant_alias` (a plural / possessive
//! / hyphen / handle / leading-"the" form of ONE known entity) and CB-6 `near_duplicate_alias`; the four entity-creating rules are
//! off by default (GQ-13). The payoff ranking is `tks_triage::backlog`.

use crate::Result;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::OnceLock;
use tks_core::CollectBTree;
use tks_core::SortDyn;
use tks_store::{Store, row_str};
use tks_triage::backlog::{commitment_texts, lexicon, task_reason};
use tks_triage::{Group, State, key_of};
use tks_workspace::{BacklogPolicy, Workspace};

/// Every rule.
pub const RULES: [&str; 6] = [
    "descriptive_concept",
    "work_item_concept",
    "typed_name",
    "identifier_concept",
    "form_variant_alias",
    "near_duplicate_alias",
];
/// The rules that create an entity.
pub const CREATING_RULES: [&str; 4] = [
    "descriptive_concept",
    "work_item_concept",
    "typed_name",
    "identifier_concept",
];
const WORK_VERBS: &str = "add adopt align analyze audit automate build clean close complete configure confirm create debug define
deliver deploy deprecate design document drive enable evaluate explore finalize finish fix follow implement improve integrate
investigate launch merge migrate monitor move onboard plan prepare provide publish reduce refactor release remove replace request
resolve review roll run schedule set setup share ship start submit support sync test track update upgrade validate verify write";
const WORK_NOUNS: &str = "approval approvals backlog change changes complete completion cutover decommission deployment deployments
deprecation design done effort estimate estimates failure failures fix fixes handoff implementation integration issue issues kickoff
launch migration milestone onboarding phase plan plans proposal readiness ready release review rollout signoff start support test
testing tests update updates upgrade work";
const WORK_ITEM_PREDICATES: [&str; 2] = ["status", "target_date"];
const TYPE_HEADS: [&str; 8] = [
    "platform",
    "service",
    "system",
    "tool",
    "runtime",
    "framework",
    "application",
    "app",
];
/// At most this many rounds of [`run`] (a decision re-forms the groups that are left).
pub const MAX_ROUNDS: usize = 5;

fn tok_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"[A-Za-z][A-Za-z'’-]*|\d[\w.-]*").unwrap_or_else(|_| unreachable!()))
}

fn toks(s: &str) -> Vec<&str> {
    tok_rx().find_iter(s).map(|m| m.as_str()).collect()
}

/// Python `str.islower()`: at least one cased character and no upper-case one.
fn islower(s: &str) -> bool {
    s.chars().any(char::is_lowercase) && !s.chars().any(char::is_uppercase)
}

/// Python `str.isupper()`.
fn isupper(s: &str) -> bool {
    s.chars().any(char::is_uppercase) && !s.chars().any(char::is_lowercase)
}

fn isalpha(s: &str) -> bool {
    !s.is_empty() && s.chars().all(char::is_alphabetic)
}

fn strip_chars<'a>(s: &'a str, cs: &[char]) -> &'a str {
    s.trim_matches(|c| cs.contains(&c))
}

fn word_set(pol_list: &[String], default: &str) -> BTreeSet<String> {
    if pol_list.is_empty() {
        default.split_whitespace().map(str::to_string).collect()
    } else {
        pol_list.iter().map(|w| w.to_lowercase()).collect()
    }
}

/// A phrase that DESCRIBES something rather than naming it.
#[must_use]
pub fn descriptive(surface: &str, pol: &BacklogPolicy) -> bool {
    let t = toks(surface);
    if t.len() < 2 {
        return false;
    }
    if t.iter()
        .any(|x| x.chars().next().is_some_and(char::is_alphabetic) && islower(x) && x.chars().count() >= 2)
    {
        return true;
    }
    word_set(&pol.work_verbs, WORK_VERBS).contains(&t[0].to_lowercase())
        || word_set(&pol.work_nouns, WORK_NOUNS)
            .contains(strip_chars(&t[t.len() - 1].to_lowercase(), &['\'', '’']))
}

/// A descriptive phrase that carries a NAME token (all capitals, a digit, or a capital inside the word).
#[must_use]
pub fn named_phrase(surface: &str) -> bool {
    toks(surface).iter().any(|t| {
        let core = strip_chars(t, &['\'', '’', '-']);
        core.chars().count() >= 2
            && (core.chars().any(char::is_numeric)
                || (isupper(core) && isalpha(core))
                || core.chars().skip(1).any(char::is_uppercase))
    })
}

/// Several names written as one surface (`SQM, Wiki, Corvus`, `ALB/NLB`).
#[must_use]
pub fn name_list(surface: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = R.get_or_init(|| Regex::new(r"[A-Za-z0-9]\s*/\s*[A-Z]").unwrap_or_else(|_| unreachable!()));
    surface.contains(',') || surface.contains(';') || r.is_match(surface)
}

/// One lower-case word: an ordinary noun, not a name.
#[must_use]
pub fn common_word(surface: &str) -> bool {
    let t = toks(surface);
    t.len() == 1 && isalpha(t[0]) && islower(t[0]) && surface.trim_matches(tks_textnorm::is_py_space) == t[0]
}

/// Every form matches the policy's identifier pattern (`RV-881204517`).
#[must_use]
pub fn identifier(surface: &str, pol: &BacklogPolicy) -> bool {
    Regex::new(&pol.identifier_regex)
        .is_ok_and(|r| r.is_match(surface.trim_matches(tks_textnorm::is_py_space)))
}

/// A bare all-capitals name shorter than `min_acronym_len`.
#[must_use]
pub fn short_acronym(surface: &str, pol: &BacklogPolicy) -> bool {
    let s: String = surface.chars().filter(char::is_ascii_alphanumeric).collect();
    !s.is_empty()
        && s.to_uppercase() == s
        && s.chars().any(|c| c.is_ascii_alphabetic())
        && i64::try_from(s.chars().count()).unwrap_or(i64::MAX) < pol.min_acronym_len
}

fn stem(t: &str) -> String {
    let n = t.chars().count();
    if let Some(b) = t.strip_suffix("ies").filter(|_| n > 4) {
        return format!("{b}y");
    }
    if t.ends_with('s') && !t.ends_with("ss") && !t.ends_with("us") && !t.ends_with("is") && n > 3 {
        return t[..t.len() - 1].to_string();
    }
    t.to_string()
}

/// The key two spellings of ONE name share (case, punctuation, hyphens, a leading `@` or "the", a plural / possessive `s`).
#[must_use]
pub fn variant_key(surface: &str) -> String {
    let k = tks_textnorm::loose_key(surface.trim_start_matches('@'), false);
    let mut t: Vec<&str> = k.split_whitespace().collect();
    if t.len() > 1 && t[0] == "the" {
        t.remove(0);
    }
    t.iter().map(|x| stem(x)).collect::<Vec<_>>().join(" ")
}

pub(crate) type Uses = BTreeMap<(String, String), usize>;

/// `{surface key: {(side, predicate): n}}` over the open staged facts (unresolved endpoints only).
pub fn usage_map(store: &dyn Store) -> Result<BTreeMap<String, Uses>> {
    let mut out: BTreeMap<String, Uses> = BTreeMap::new();
    for r in store.staged_facts(Some("open"))? {
        let p = row_str(&r, "predicate").unwrap_or("").to_string();
        let sbound = row_str(&r, "subject_entity_id").is_some_and(|x| !x.is_empty());
        let ss = row_str(&r, "subject_surface")
            .filter(|x| !x.is_empty())
            .or(if sbound { None } else { row_str(&r, "subject") });
        if let Some(ss) = ss.filter(|x| !x.is_empty() && !sbound) {
            *out.entry(key_of(ss))
                .or_default()
                .entry(("subject".into(), p.clone()))
                .or_insert(0) += 1;
        }
        if let Some(os) = row_str(&r, "object_surface").filter(|x| !x.is_empty())
            && row_str(&r, "object_entity_id").is_none_or(str::is_empty)
        {
            *out.entry(key_of(os))
                .or_default()
                .entry(("object".into(), p))
                .or_insert(0) += 1;
        }
    }
    Ok(out)
}

/// `None` when `etype` is admissible in every use, else the first reason it is not.
#[must_use]
pub fn admits(uses: &Uses, etype: &str) -> Option<String> {
    for (side, pred) in uses.keys() {
        let Some(p) = tks_ontology::predicate(pred) else {
            continue;
        };
        let allowed = if side == "subject" {
            p.subject_types
        } else {
            p.object_types
        };
        if !allowed.is_empty() && !allowed.contains(&etype) {
            return Some(format!(
                "{side} of {pred} expects {}, not {etype}",
                allowed.join("/")
            ));
        }
    }
    None
}

fn choose_type(uses: &Uses, type_guess: Option<&str>) -> (Option<String>, Option<String>) {
    let why = admits(uses, "Concept");
    if why.is_none() {
        return (Some("Concept".into()), None);
    }
    let tg = type_guess
        .filter(|t| !t.is_empty() && t.to_lowercase() != "unknown")
        .and_then(|t| tks_triage::canon_type(Some(t)));
    if let Some(t) = tg.filter(|t| (t == "Service" || t == "Project") && admits(uses, t).is_none()) {
        return (Some(t), None);
    }
    (None, why)
}

fn entity_forms(store: &dyn Store) -> Result<BTreeMap<String, BTreeSet<String>>> {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for r in store.query("SELECT entity_id, name FROM entities ORDER BY entity_id", &[])? {
        let e = row_str(&r, "entity_id").unwrap_or("").to_string();
        for f in [row_str(&r, "entity_id"), row_str(&r, "name")]
            .into_iter()
            .flatten()
        {
            out.entry(variant_key(f)).or_default().insert(e.clone());
        }
    }
    for r in store.query(
        "SELECT entity_id, alias FROM entity_aliases ORDER BY entity_id, alias",
        &[],
    )? {
        out.entry(variant_key(row_str(&r, "alias").unwrap_or("")))
            .or_default()
            .insert(row_str(&r, "entity_id").unwrap_or("").to_string());
    }
    out.remove("");
    Ok(out)
}

pub(crate) fn tok_forms(store: &dyn Store) -> Result<Vec<(String, String)>> {
    let mut out: Vec<(String, String)> = store
        .query("SELECT entity_id, name FROM entities ORDER BY entity_id", &[])?
        .iter()
        .map(|r| {
            (
                row_str(r, "entity_id").unwrap_or("").to_string(),
                row_str(r, "name").unwrap_or("").to_string(),
            )
        })
        .collect();
    out.extend(
        store
            .query(
                "SELECT entity_id, alias FROM entity_aliases ORDER BY entity_id, alias",
                &[],
            )?
            .iter()
            .map(|r| {
                (
                    row_str(r, "entity_id").unwrap_or("").to_string(),
                    row_str(r, "alias").unwrap_or("").to_string(),
                )
            }),
    );
    Ok(out)
}

pub(crate) fn types(store: &dyn Store) -> Result<BTreeMap<String, String>> {
    Ok(store
        .query("SELECT entity_id, type_id FROM entities ORDER BY entity_id", &[])?
        .iter()
        .map(|r| {
            (
                row_str(r, "entity_id").unwrap_or("").to_string(),
                row_str(r, "type_id").unwrap_or("").to_string(),
            )
        })
        .collect_btree())
}

fn agentive(t: &str) -> String {
    for suf in ["ing", "er"] {
        if let Some(b) = t.strip_suffix(suf).filter(|_| t.chars().count() > suf.len() + 3) {
            return b.to_string();
        }
    }
    t.to_string()
}

/// `(spacing key, core key)` of a form (`near_keys`).
#[must_use]
pub fn near_keys(form: &str) -> (String, Option<String>) {
    let vk = variant_key(form);
    let t: Vec<&str> = vk.split_whitespace().collect();
    let spacing = t.concat();
    let mut core: Vec<String> = t.iter().map(|x| agentive(x)).collect();
    while core.len() > 1 && core.last().is_some_and(|l| TYPE_HEADS.contains(&l.as_str())) {
        core.pop();
    }
    let same = core.len() == t.len() && core.iter().zip(&t).all(|(a, b)| a == b);
    if same || !(core.len() >= 2 || named_phrase(form)) {
        return (spacing, None);
    }
    (spacing, Some(core.concat()))
}

/// Near duplicates (CB-6, GQ-3): another spelling of exactly one known name.
#[derive(Debug, Default)]
pub struct NearIndex {
    spacing: BTreeMap<String, BTreeSet<String>>,
    core: BTreeMap<String, BTreeSet<String>>,
}

impl NearIndex {
    #[must_use]
    pub fn new(forms: &[(String, String)], types: Option<&BTreeMap<String, String>>) -> Self {
        let mut ix = Self::default();
        for (eid, f) in forms {
            let (sp, co) = near_keys(f);
            if variant_key(f).split_whitespace().count() >= 2 || co.is_some() {
                ix.spacing.entry(sp.clone()).or_default().insert(eid.clone());
            }
            if types.is_none_or(|t| t.get(eid).map(String::as_str) == Some("Service")) {
                ix.core.entry(co.unwrap_or(sp)).or_default().insert(eid.clone());
            }
        }
        ix
    }

    #[must_use]
    pub fn matches(&self, surface: &str, exclude: &BTreeSet<String>) -> BTreeSet<String> {
        let (sp, co) = near_keys(surface);
        let multi = variant_key(surface).split_whitespace().count() >= 2;
        if multi {
            let hit: BTreeSet<String> = self
                .spacing
                .get(&sp)
                .into_iter()
                .flatten()
                .filter(|e| !exclude.contains(*e))
                .cloned()
                .collect();
            if !hit.is_empty() {
                return hit;
            }
        }
        if co.is_some() || multi {
            let k = co.unwrap_or(sp);
            return self
                .core
                .get(&k)
                .into_iter()
                .flatten()
                .filter(|e| !exclude.contains(*e))
                .cloned()
                .collect();
        }
        BTreeSet::new()
    }
}

fn best_band(st: &State, g: &Group) -> (Option<String>, Option<String>) {
    let mut best: (Option<String>, Option<String>, f64) = (None, None, 0.0);
    let tg = Some(g.type_guess.as_str());
    for m in &g.members {
        if let Some(p) = tks_matcher::best_suggestion(m, &st.idx, tg)
            && p.score > best.2
        {
            best = (Some(p.band.to_string()), Some(p.entity_id), p.score);
        }
    }
    (best.0, best.1)
}

fn evidence(g: &Group, rule: &str, k: usize) -> Vec<Value> {
    let mut out = Vec::new();
    let mut seen: BTreeSet<(Option<String>, String)> = BTreeSet::new();
    for q in &g.quotes {
        if q.quote.is_empty() || !seen.insert((q.doc.clone(), q.quote.clone())) {
            continue;
        }
        out.push(json!({"quote": q.quote.chars().take(300).collect::<String>(), "doc": q.doc, "pattern": rule, "term": g.head,
                        "origin": "document"}));
        if out.len() >= k {
            break;
        }
    }
    if out.is_empty() {
        out.push(json!({"quote": g.head, "doc": g.docs.iter().next(), "pattern": rule, "term": g.head, "origin": "document"}));
    }
    out
}

/// `{normalised term: {entity type}}` that definitions in documents give a term (not Concept).
pub fn evidence_kinds(store: &dyn Store) -> Result<BTreeMap<String, BTreeSet<String>>> {
    let mut rows = if store.has_table("scan_evidence")? {
        tks_autopromote::evidence::load_scan(store)?
    } else {
        Vec::new()
    };
    rows.extend(tks_autopromote::evidence::term_evidence_rows(store)?);
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for e in rows {
        if let Some(k) = e
            .kind_guess
            .as_deref()
            .filter(|k| !k.is_empty())
            .and_then(|k| tks_triage::canon_type(Some(k)))
            && k != "Concept"
        {
            out.entry(e.term_norm.clone()).or_default().insert(k);
        }
    }
    Ok(out)
}

/// One verdict of [`classify`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Skip(String),
    Decide {
        rule: &'static str,
        action: &'static str,
        ty: String,
        entity_id: Option<String>,
        reason: String,
    },
}

fn skip(why: impl Into<String>) -> Verdict {
    Verdict::Skip(why.into())
}

/// What `classify` reads besides the group.
#[derive(Debug)]
pub struct Ctx {
    pub pol: BacklogPolicy,
    pub usage: BTreeMap<String, Uses>,
    pub forms: BTreeMap<String, BTreeSet<String>>,
    pub states: BTreeMap<String, BTreeSet<String>>,
    pub kinds: BTreeMap<String, BTreeSet<String>>,
    pub texts: BTreeSet<String>,
    pub near: Option<NearIndex>,
    pub lex: tks_ontology::rules::phrases::Lexicon,
}

pub(crate) fn owns_guard(
    uses: &Uses,
    etype: Option<&str>,
    ndocs: usize,
    pol: &BacklogPolicy,
) -> Option<String> {
    let nd = i64::try_from(ndocs).unwrap_or(i64::MAX);
    if matches!(etype, Some("Service" | "Project"))
        && nd < pol.owns_min_docs
        && uses.keys().any(|(s, p)| s == "object" && p == "owns")
    {
        return Some(format!(
            "an owns object named in {ndocs} document(s) (< {}): the owner stays on the commitment",
            pol.owns_min_docs
        ));
    }
    None
}

pub(crate) fn head_type(members: &[String], uses: &Uses, tg: &str, pol: &BacklogPolicy) -> Option<String> {
    if !pol.head_noun_type {
        return None;
    }
    let hts: BTreeSet<Option<&str>> = members
        .iter()
        .map(|m| tks_ontology::rules::phrases::head_type(m))
        .collect();
    let ht = if hts.len() == 1 {
        hts.into_iter().next().flatten()
    } else {
        None
    }?;
    let ok_tg = ["unknown", "", "concept"].contains(&tg) || tg == ht.to_lowercase();
    (admits(uses, ht).is_none() && ok_tg).then(|| ht.to_string())
}

/// `classify(st, g, ...)`: the verdict on one group, with the alias guard over every form a decision would bind.
pub fn classify(store: &dyn Store, ws: &Workspace, st: &State, g: &Group, c: &Ctx) -> Result<Verdict> {
    let v = classify_inner(store, st, g, c)?;
    let Verdict::Decide {
        action,
        ty,
        entity_id,
        ..
    } = &v
    else {
        return Ok(v);
    };
    let guard = tks_registry::alias_guard::guard_for(ws.root.as_deref(), Some(&ws.corpus_dir));
    let name = if *action == "alias" {
        store
            .query(
                "SELECT name FROM entities WHERE entity_id=? ORDER BY 1",
                &[json!(entity_id)],
            )?
            .first()
            .and_then(|r| row_str(r, "name").map(str::to_string))
    } else {
        None
    };
    let weak: Vec<String> = g
        .members
        .iter()
        .filter_map(|m| guard.check(m, Some(ty), entity_id.as_deref(), name.as_deref()))
        .collect();
    if !weak.is_empty() {
        return Ok(skip(format!(
            "unspecific alias: {}",
            weak.iter().take(2).cloned().collect::<Vec<_>>().join("; ")
        )));
    }
    Ok(v)
}

#[allow(clippy::too_many_lines)] // one function in the reference
fn classify_inner(store: &dyn Store, st: &State, g: &Group, c: &Ctx) -> Result<Verdict> {
    let pol = &c.pol;
    let held = [
        "reverted",
        "confirmed",
        "contradicted",
        "auto_contradicted",
        "held",
    ];
    if g.keys.iter().any(|k| {
        c.states
            .get(k)
            .is_some_and(|s| held.iter().any(|h| s.contains(*h)))
    }) {
        return Ok(skip(
            "an automatic decision about it was reverted, confirmed, flagged or held",
        ));
    }
    if g.members.iter().any(|m| tks_candidates::is_generic(m)) {
        return Ok(skip("generic"));
    }
    let blocked = !(g.facts.is_empty() && g.owners.is_empty() && g.subjects.is_empty());
    let tg = g.type_guess.to_lowercase();
    let mut uses: Uses = BTreeMap::new();
    for k in &g.keys {
        for (kk, n) in c.usage.get(k).into_iter().flatten() {
            *uses.entry(kk.clone()).or_insert(0) += n;
        }
    }
    let ndocs = g.docs.len();
    let mut guesses: BTreeSet<String> = BTreeSet::new();
    for k in &g.keys {
        if let Some(e) = st.pool.get(k) {
            guesses.extend(e.tg.keys().map(|x| x.to_lowercase()));
        }
    }
    // CB-4: a spelling of ONE known entity
    let per: Vec<BTreeSet<String>> = g
        .members
        .iter()
        .map(|m| c.forms.get(&variant_key(m)).cloned().unwrap_or_default())
        .collect();
    let hit: BTreeSet<String> = per.iter().flatten().cloned().collect();
    if !hit.is_empty() {
        if !pol.form_variant_alias {
            return Ok(skip("spells a known entity"));
        }
        if hit.len() > 1 {
            return Ok(skip(format!("the variant key matches {} entities", hit.len())));
        }
        let eid = hit.into_iter().next().unwrap_or_default();
        let et = store.entity_type(&eid)?.unwrap_or_else(|| "Concept".into());
        if per.iter().any(BTreeSet::is_empty) {
            return Ok(skip(format!("only some of its forms spell {eid}")));
        }
        if !(["unknown", "", "concept"].contains(&tg.as_str()) || tg == et.to_lowercase() || et == "Concept")
        {
            return Ok(skip(format!(
                "spells {eid}, but typed {}, not {et}",
                g.type_guess
            )));
        }
        if let Some(why) = admits(&uses, &et) {
            return Ok(skip(format!("spells {eid}, but {why}")));
        }
        return Ok(Verdict::Decide {
            rule: "form_variant_alias",
            action: "alias",
            ty: et,
            reason: format!(
                "{} is a plural / possessive / hyphen / handle form of {eid}",
                tks_core::pyval::py_repr_str(&g.head)
            ),
            entity_id: Some(eid),
        });
    }
    if let Some(tr) = task_reason(&g.members, pol, &c.texts, &c.lex) {
        return Ok(skip(format!(
            "task phrase ({tr}): an action is a commitment, not an entity"
        )));
    }
    if !blocked {
        return Ok(skip("dormant: blocks no record"));
    }
    if let Some(near) = c
        .near
        .as_ref()
        .filter(|_| pol.near_duplicate_alias && !g.person.like)
    {
        let per_n: Vec<BTreeSet<String>> = g
            .members
            .iter()
            .map(|m| near.matches(m, &BTreeSet::new()))
            .collect();
        let hit_n: BTreeSet<String> = per_n.iter().flatten().cloned().collect();
        if !hit_n.is_empty() {
            if hit_n.len() > 1 || per_n.iter().any(BTreeSet::is_empty) {
                return Ok(skip(if hit_n.len() > 1 {
                    format!("a near duplicate of {} entities", hit_n.len())
                } else {
                    "only some forms are near duplicates".into()
                }));
            }
            let eid = hit_n.into_iter().next().unwrap_or_default();
            let et = store.entity_type(&eid)?.unwrap_or_else(|| "Concept".into());
            if et == "Person" || et == "Team" {
                return Ok(skip(format!("a near duplicate of {et} {eid}")));
            }
            if !(["unknown", "", "concept"].contains(&tg.as_str())
                || tg == et.to_lowercase()
                || et == "Concept")
            {
                return Ok(skip(format!(
                    "near duplicate of {eid}, but typed {}, not {et}",
                    g.type_guess
                )));
            }
            if let Some(why) = admits(&uses, &et) {
                return Ok(skip(format!("near duplicate of {eid}, but {why}")));
            }
            return Ok(Verdict::Decide {
                rule: "near_duplicate_alias",
                action: "alias",
                ty: et,
                reason: format!(
                    "{} is a shorter or respaced form of a name of {eid}",
                    tks_core::pyval::py_repr_str(&g.head)
                ),
                entity_id: Some(eid),
            });
        }
    }
    let person_like = g.person.like
        || tg == "person"
        || tg == "team"
        || guesses.contains("person")
        || guesses.contains("team")
        || (g.members.iter().any(|m| tks_matcher::person_shape(m).is_some()) && guesses.is_empty());
    let (mut etype, mut why_type) = choose_type(&uses, Some(&g.type_guess));
    let mut said: BTreeSet<String> = BTreeSet::new();
    for m in &g.members {
        said.extend(
            c.kinds
                .get(&tks_autopromote::pure::nkey(m))
                .cloned()
                .unwrap_or_default(),
        );
    }
    if said.contains("Person") || said.contains("Team") {
        return Ok(skip(format!(
            "a document describes it as a {}",
            said.iter().cloned().collect::<Vec<_>>().join("/")
        )));
    }
    if said.len() > 1 {
        return Ok(skip(format!(
            "documents describe it as {}",
            said.iter().cloned().collect::<Vec<_>>().join(" and ")
        )));
    }
    if let Some(k) = said.iter().next().cloned() {
        if let Some(w) = admits(&uses, &k) {
            return Ok(skip(format!("a document describes it as a {k}, but {w}")));
        }
        etype = Some(k);
        why_type = None;
    } else if etype.as_deref() == Some("Concept") {
        etype = head_type(&g.members, &uses, &tg, pol).or(etype);
    }
    if let Some(og) = owns_guard(&uses, etype.as_deref(), ndocs, pol)
        && why_type.is_none()
    {
        return Ok(skip(og));
    }
    let et = etype.clone().unwrap_or_default();
    let nd = i64::try_from(ndocs).unwrap_or(i64::MAX);
    // CB-3: artifact identifiers
    if pol.identifier_concept && g.members.iter().all(|m| identifier(m, pol) && !name_list(m)) {
        if let Some(w) = why_type {
            return Ok(skip(format!("identifier, but {w}")));
        }
        return Ok(Verdict::Decide {
            rule: "identifier_concept",
            action: "new",
            ty: et,
            entity_id: None,
            reason: format!(
                "{} is an artifact identifier",
                tks_core::pyval::py_repr_str(&g.head)
            ),
        });
    }
    let multi_ok = (pol.descriptive_concept
        && nd <= pol.named_phrase_max_docs
        && g.members.iter().all(|m| descriptive(m, pol) && named_phrase(m)))
        || (pol.typed_name && guesses.len() == 1 && nd <= pol.typed_name_max_docs);
    if nd > pol.concept_max_docs && !multi_ok {
        return Ok(skip(format!(
            "seen in {ndocs} documents (> {})",
            pol.concept_max_docs
        )));
    }
    if person_like || !g.owners.is_empty() {
        return Ok(skip("person-like or an owner"));
    }
    if let Some(w) = why_type {
        return Ok(skip(w));
    }
    let (band, near) = best_band(st, g);
    let near = near.unwrap_or_else(|| "None".into());
    let small = nd <= pol.concept_max_docs;
    // CB-1: descriptive phrases
    if pol.descriptive_concept
        && g.members
            .iter()
            .all(|m| descriptive(m, pol) && (small || named_phrase(m)))
        && nd <= pol.concept_max_docs.max(pol.named_phrase_max_docs)
    {
        if band.as_deref() == Some("likely_variant") {
            return Ok(skip(format!("likely a variant of {near}")));
        }
        let extra = if et == "Concept" {
            String::new()
        } else {
            format!("; typed {et} because its use needs it and the extractor said so")
        };
        return Ok(Verdict::Decide {
            rule: "descriptive_concept",
            action: "new",
            ty: et,
            entity_id: None,
            reason: format!("descriptive phrase in {ndocs} document(s){extra}"),
        });
    }
    if g.members.iter().any(|m| name_list(m)) {
        return Ok(skip("a list of several names"));
    }
    if g.members.iter().any(|m| common_word(m)) {
        return Ok(skip("a common word, not a name"));
    }
    // CB-2: names used only as the thing a record is about
    if pol.work_item_concept && small {
        if g.members.iter().any(|m| short_acronym(m, pol)) {
            return Ok(skip("a short abbreviation"));
        }
        if let Some(b) = band
            .as_deref()
            .filter(|b| *b == "likely_variant" || *b == "possible_variant")
        {
            return Ok(skip(format!("{b} of {near}")));
        }
        if !uses
            .keys()
            .any(|(side, p)| side != "subject" || !WORK_ITEM_PREDICATES.contains(&p.as_str()))
        {
            return Ok(Verdict::Decide {
                rule: "work_item_concept",
                action: "new",
                ty: et,
                entity_id: None,
                reason: format!(
                    "used only as the subject of {} record(s) / {} status or date fact(s) in {ndocs} document(s)",
                    g.subjects.len(),
                    g.facts.len()
                ),
            });
        }
    }
    // CB-2b: a name the extractor typed alike at every mention
    if pol.typed_name && guesses.len() == 1 && nd <= pol.concept_max_docs.max(pol.typed_name_max_docs) {
        let gt = tks_triage::canon_type(guesses.iter().next().map(String::as_str)).unwrap_or_default();
        if ["Service", "Project", "Concept"].contains(&gt.as_str()) && admits(&uses, &gt).is_none() {
            if g.members.iter().any(|m| short_acronym(m, pol)) {
                return Ok(skip("a short abbreviation"));
            }
            if let Some(b) = band
                .as_deref()
                .filter(|b| *b == "likely_variant" || *b == "possible_variant")
            {
                return Ok(skip(format!("{b} of {near}")));
            }
            return Ok(Verdict::Decide {
                rule: "typed_name",
                action: "new",
                ty: et,
                entity_id: None,
                reason: format!("named in {ndocs} document(s); the extractor typed every mention {gt}"),
            });
        }
    }
    Ok(skip("no rule applies"))
}

pub(crate) fn rule_on(pol: &BacklogPolicy, rule: &str) -> bool {
    match rule {
        "descriptive_concept" => pol.descriptive_concept,
        "work_item_concept" => pol.work_item_concept,
        "typed_name" => pol.typed_name,
        "identifier_concept" => pol.identifier_concept,
        "form_variant_alias" => pol.form_variant_alias,
        "near_duplicate_alias" => pol.near_duplicate_alias,
        _ => false,
    }
}

fn states(store: &dyn Store) -> Result<BTreeMap<String, BTreeSet<String>>> {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    if store.has_table("auto_decisions")? {
        for r in store.query(
            "SELECT surface_key, state FROM auto_decisions ORDER BY surface_key",
            &[],
        )? {
            out.entry(row_str(&r, "surface_key").unwrap_or("").to_string())
                .or_default()
                .insert(row_str(&r, "state").unwrap_or("").to_string());
        }
    }
    Ok(out)
}

/// The context `classify` reads, computed once per pass (`plan`).
pub fn context(store: &dyn Store, ws: &Workspace) -> Result<Ctx> {
    let pol = ws.policies.backlog.clone();
    Ok(Ctx {
        usage: usage_map(store)?,
        forms: entity_forms(store)?,
        states: states(store)?,
        kinds: evidence_kinds(store)?,
        texts: if pol.task_phrase_guard {
            commitment_texts(store)?
        } else {
            BTreeSet::new()
        },
        near: if pol.near_duplicate_alias {
            Some(NearIndex::new(&tok_forms(store)?, Some(&types(store)?)))
        } else {
            None
        },
        lex: lexicon(&pol),
        pol,
    })
}

/// One decision of [`run`].
#[derive(Debug, Clone)]
pub struct Applied {
    pub head: String,
    pub rule: &'static str,
    pub entity_id: String,
    pub decision_id: String,
    pub promoted: usize,
    pub bound: usize,
}

/// What [`run`] did.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub applied: Vec<Applied>,
    pub candidates: usize,
    pub rounds: usize,
    pub disabled: bool,
    pub dry_run: bool,
    /// `{"head", "members", **verdict}` of every group a rule decides (the reference's `candidates` list).
    pub candidate_rows: Vec<Value>,
    /// The reference's `skipped` counter: reason (cut as the reference cuts it) -> groups.
    pub skipped: BTreeMap<String, usize>,
    /// The keys of `skipped` in the order the reference's `Counter` first saw them (its tie order).
    pub skipped_order: Vec<String>,
    pub by_rule: BTreeMap<String, usize>,
    /// The lines the reference prints to `out` when not `quiet`: the first round's summary (when it decided a group, or on a dry run)
    /// and, after several rounds, `backlog: N round(s), M decision(s) in all`.
    pub printed: Vec<String>,
}

impl Report {
    fn skip(&mut self, key: String) {
        if !self.skipped.contains_key(&key) {
            self.skipped_order.push(key.clone());
        }
        *self.skipped.entry(key).or_insert(0) += 1;
    }

    /// `sorted(skipped.items(), key=lambda x: -x[1])`: the most frequent first, ties in first-seen order.
    #[must_use]
    pub fn skipped_ranked(&self) -> Vec<(String, usize)> {
        let mut v: Vec<(String, usize)> = self
            .skipped_order
            .iter()
            .map(|k| (k.clone(), self.skipped.get(k).copied().unwrap_or(0)))
            .collect();
        v.sort_by_key_dyn(|a| std::cmp::Reverse(a.1));
        v
    }

    /// The summary line `_run` prints (`None` when the reference prints nothing: no candidate and not a dry run).
    #[must_use]
    pub fn summary_line(&self) -> Option<String> {
        if self.candidates == 0 && !self.dry_run {
            return None;
        }
        let rules = self
            .by_rule
            .iter()
            .map(|(k, c)| format!("{k} {c}"))
            .collect::<Vec<_>>()
            .join(", ");
        let (tag, n, would) = if self.dry_run {
            ("DRY-RUN ", self.candidates, "would be ")
        } else {
            ("", self.applied.len(), "")
        };
        let effects = if self.dry_run {
            String::new()
        } else {
            format!(
                "; promoted {} staged fact(s), bound {} record side(s)",
                self.applied.iter().map(|a| a.promoted).sum::<usize>(),
                self.applied.iter().map(|a| a.bound).sum::<usize>()
            )
        };
        Some(format!(
            "{tag}backlog: {n} group(s) {would}decided ({rules}){effects}  (provenance: auto; `clarify auto-log`, undo: `clarify auto-review` / `clarify undo`)"
        ))
    }

    /// The reference's dict of `backlog.run` (`disabled` / `rounds` only where it sets them).
    #[must_use]
    pub fn to_value(&self) -> Value {
        if self.disabled {
            return json!({"applied": [], "skipped": {}, "dry_run": self.dry_run, "disabled": true});
        }
        let applied: Vec<Value> = self
            .applied
            .iter()
            .map(|a| {
                json!({"head": a.head, "rule": a.rule, "entity_id": a.entity_id, "decision_id": a.decision_id,
                       "promoted": a.promoted, "bound": a.bound})
            })
            .collect();
        let mut v = json!({"applied": applied, "candidates": self.candidate_rows, "skipped": self.skipped,
                           "dry_run": self.dry_run, "by_rule": self.by_rule});
        if !self.dry_run {
            v["rounds"] = json!(self.rounds);
        }
        v
    }
}

/// `str[:n]` (characters).
fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// The key of the `skipped` counter for a skip reason (`_run`).
fn skip_key(reason: &str) -> String {
    if reason.starts_with("dormant") || reason.starts_with("seen in") {
        reason.split(':').next().unwrap_or("").to_string()
    } else {
        cut(reason, 60)
    }
}

/// Are the backlog rules on for this workspace (auto-promotion and the backlog both enabled)?
#[must_use]
pub fn enabled(ws: &Workspace) -> bool {
    ws.policies.auto_promotion.enabled && ws.policies.backlog.enabled
}

/// `backlog.run`: decide every group a rule covers, to a fixpoint (at most [`MAX_ROUNDS`] rounds), in ONE unit of work.
/// `only_docs`: the groups touching these documents.
pub fn run(
    store: &dyn Store,
    ws: &Workspace,
    only_docs: Option<&[String]>,
    tag: Option<&Map<String, Value>>,
) -> Result<Report> {
    run_with(store, ws, false, only_docs, tag)
}

/// [`run`] with the reference's `dry_run`: the groups a rule would decide are listed, nothing is written.
pub fn run_with(
    store: &dyn Store,
    ws: &Workspace,
    dry_run: bool,
    only_docs: Option<&[String]>,
    tag: Option<&Map<String, Value>>,
) -> Result<Report> {
    if !enabled(ws) {
        return Ok(Report {
            disabled: true,
            dry_run,
            ..Report::default()
        });
    }
    if dry_run {
        let mut rep = run_once(store, ws, true, only_docs, tag)?;
        rep.printed.extend(rep.summary_line());
        return Ok(rep);
    }
    tks_store::in_transaction(store, || {
        let mut total = Report::default();
        for i in 0..MAX_ROUNDS {
            let rep = run_once(store, ws, false, only_docs, tag)?;
            if i == 0 {
                total.printed.extend(rep.summary_line());
            }
            total.candidates += rep.candidates;
            let none = rep.applied.is_empty();
            total.applied.extend(rep.applied);
            total.candidate_rows.extend(rep.candidate_rows);
            for (k, n) in rep.by_rule {
                *total.by_rule.entry(k).or_insert(0) += n;
            }
            total.skipped = rep.skipped;
            total.skipped_order = rep.skipped_order;
            total.rounds = i + 1;
            if none {
                break;
            }
        }
        if total.rounds > 1 {
            total.printed.push(format!(
                "backlog: {} round(s), {} decision(s) in all",
                total.rounds,
                total.applied.len()
            ));
        }
        Ok(total)
    })
}

#[allow(clippy::too_many_lines)] // `_run` of the reference
fn run_once(
    store: &dyn Store,
    ws: &Workspace,
    dry_run: bool,
    only_docs: Option<&[String]>,
    tag: Option<&Map<String, Value>>,
) -> Result<Report> {
    // `plan`: the classify loop under `C.persistent_scores(C.score_cache_path(store))`
    let g = tks_candidates::PersistentScores::open(tks_candidates::score_cache_path(
        &ws.corpus_out(),
        "pair_scores.marshal",
        ws.read_only,
    ));
    let r = run_once_scored(store, ws, dry_run, only_docs, tag);
    if r.is_err() {
        g.abandon();
    }
    r
}

#[allow(clippy::too_many_lines)] // `_run` of the reference
fn run_once_scored(
    store: &dyn Store,
    ws: &Workspace,
    dry_run: bool,
    only_docs: Option<&[String]>,
    tag: Option<&Map<String, Value>>,
) -> Result<Report> {
    let st = crate::bound::analyze(store, ws)?;
    let c = context(store, ws)?;
    let log_dir: &Path = &ws.corpus_dir;
    let only: Option<BTreeSet<&str>> = only_docs.map(|d| d.iter().map(String::as_str).collect());
    let mut rep = Report {
        dry_run,
        ..Report::default()
    };
    let mut decided: Vec<(usize, &'static str, String, String, Value)> = Vec::new();
    for (gi, g) in st.groups.iter().enumerate() {
        if only
            .as_ref()
            .is_some_and(|o| !g.docs.iter().any(|d| o.contains(d.as_str())))
        {
            continue;
        }
        let (rule, action, ty, entity_id, reason) = match classify(store, ws, &st, g, &c)? {
            Verdict::Skip(why) => {
                rep.skip(skip_key(&why));
                continue;
            }
            Verdict::Decide {
                rule,
                action,
                ty,
                entity_id,
                reason,
            } => (rule, action, ty, entity_id, reason),
        };
        if !rule_on(&c.pol, rule) {
            continue;
        }
        rep.candidates += 1;
        let mut row = Map::new();
        row.insert("head".into(), json!(g.head));
        row.insert("members".into(), json!(g.members));
        row.insert("status".into(), json!("decide"));
        row.insert("rule".into(), json!(rule));
        row.insert("action".into(), json!(action));
        if action == "alias" {
            row.insert("entity_id".into(), json!(entity_id));
        }
        row.insert("type".into(), json!(ty));
        row.insert("reason".into(), json!(reason));
        rep.candidate_rows.push(Value::Object(row));
        *rep.by_rule.entry(rule.to_string()).or_insert(0) += 1;
        if dry_run {
            continue;
        }
        let d = if action == "alias" {
            json!({"action": "alias", "entity_id": entity_id})
        } else {
            json!({"action": "new", "type": ty, "entity_id": tks_triage::unique_id(store, &g.head)?, "name": g.head})
        };
        let res = match tks_triage::decide_deferred(
            store,
            &g.members,
            &d,
            &tks_triage::DecideOpts {
                source: "auto",
                actor: Some("auto"),
                log_dir: Some(log_dir),
                type_guess: Some(&ty),
                dry_run: false,
                auto: true,
            },
        ) {
            Ok(v) => v,
            Err(tks_triage::TriageError::Decision(e)) => {
                rep.skip(cut(&format!("conflict: {}", e.message), 60));
                continue;
            }
            Err(tks_triage::TriageError::Store(e)) => return Err(e),
        };
        decided.push((gi, rule, reason, ty, res));
    }
    if decided.is_empty() {
        return Ok(rep);
    }
    let batch: Vec<(String, Vec<String>)> = decided
        .iter()
        .map(|(_, _, _, _, res)| {
            (
                res["audit_id"].as_str().unwrap_or("").to_string(),
                res["forms"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect(),
            )
        })
        .collect();
    let effects = tks_triage::finish_deferred(store, &batch, Some(log_dir))?;
    for (gi, rule, reason, ty, res) in decided {
        let g = &st.groups[gi];
        let aid = res["audit_id"].as_str().unwrap_or("").to_string();
        let eff = effects.get(&aid).cloned().unwrap_or(Value::Null);
        let is_new = res["action"].as_str() != Some("alias");
        let promoted: Vec<Value> = eff["promoted"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| p.get("fact").cloned().unwrap_or(Value::Null))
            .collect();
        let recs: BTreeSet<String> = eff["bound"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|b| b["rec"].as_str().map(str::to_string))
            .collect();
        let eid = res["entity_id"].as_str().unwrap_or("").to_string();
        let mut touched = Map::new();
        touched.insert("facts".into(), Value::Array(promoted.clone()));
        touched.insert("records".into(), json!(recs));
        touched.insert("entity".into(), if is_new { json!(eid) } else { Value::Null });
        let at = store.now_iso();
        let act = if is_new { "new_entity" } else { "alias" };
        let mut rl = Map::new();
        rl.insert("backlog".into(), json!(rule));
        rl.insert("pattern".into(), json!(rule));
        rl.insert("reason".into(), json!(reason));
        rl.insert("docs".into(), json!(g.docs.len()));
        rl.insert("type_guess".into(), json!(g.type_guess));
        rl.insert("threshold".into(), Value::Null);
        for (k, v) in tag.into_iter().flatten() {
            rl.insert(k.clone(), v.clone());
        }
        let ev = evidence(g, rule, 2);
        let conf = c.pol.confidence_of(rule);
        let members = res["forms"].clone();
        let did = tks_autopromote::run::insert_decision(
            store,
            &tks_autopromote::run::NewDecision {
                surface_key: g.keys[0].clone(),
                surface: g.head.clone(),
                state: "auto".into(),
                action: Some(act.into()),
                entity_id: Some(eid.clone()),
                confidence: conf,
                evidence: ev.clone(),
                rule: rl.clone(),
                audit_id: Some(aid.clone()),
                touched: touched.clone(),
                detail: Some(tks_core::pyval::py_json_dumps(&json!({"members": members}))),
                decided_at: Some(at.clone()),
                log_dir: Some(log_dir.to_path_buf()),
                ..tks_autopromote::run::NewDecision::default()
            },
        )?;
        let line = json!({"status": "auto_decision", "surface": g.head, "surface_key": g.keys[0], "members": members, "action": act,
                          "entity_id": eid, "type": if is_new { json!(ty) } else { Value::Null }, "confidence": conf,
                          "rule": rl, "evidence": ev, "decided_at": at, "decision_id": did, "audit_id": aid, "touched": touched,
                          "log_lines": res["log_lines"]});
        tks_triage::append_log_event(store, &aid, &line, Some(log_dir))?;
        rep.applied.push(Applied {
            head: g.head.clone(),
            rule,
            entity_id: eid,
            decision_id: did,
            promoted: promoted.len(),
            bound: eff["bound"].as_array().map_or(0, Vec::len),
        });
    }
    Ok(rep)
}
