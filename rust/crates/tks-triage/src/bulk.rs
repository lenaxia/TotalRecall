//! The bulk file loop (markdown review file) and the question packs for chat tools.

use crate::decide::{DecideOpts, decide};
use crate::error::{DecisionError, Result, TriageError};
use crate::evidence::{evidence_label, pick_evidence, suggest};
use crate::promote::counts;
use crate::queue::{fmt2, io, unblocks_text};
use crate::state::{AnalyzeOpts, Group, State, analyze, filter_groups};
use crate::text::{
    self, Counts, NO_SURFACE, PREAMBLE, PackEvidence, PackParts, attach_external, format_counts, norm_ws,
    one_line, parse_answer, parse_markdown, py_strip, slug_ok, title_of,
};
use crate::util::unique_id;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::sync::LazyLock;
use tks_candidates::LIKELY;
use tks_core::pyval::{py_repr, truthy};
use tks_store::Store;

type Dres<T> = std::result::Result<T, TriageError>;

fn derr<T>(msg: impl Into<String>) -> Dres<T> {
    Err(DecisionError::new(msg).into())
}

fn fault_err(f: &tks_core::Fault) -> tks_core::Error {
    tks_core::Error::new(
        tks_core::ErrorCode::Internal,
        format!("{}: {}", f.kind.as_str(), f.message),
    )
}

/// `json.dumps(s, ensure_ascii=False)` of a string.
fn json_str(s: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `json.dumps(list_of_str, ensure_ascii=False)`.
fn json_list(items: &[String]) -> String {
    format!(
        "[{}]",
        items.iter().map(|s| json_str(s)).collect::<Vec<_>>().join(", ")
    )
}

fn counts_of(v: &Value) -> Counts {
    let n = |k: &str| v.get(k).and_then(Value::as_i64).unwrap_or(0);
    Counts {
        open_clarifications: n("open_clarifications"),
        staged_open: n("staged_open"),
        owners_unresolved: n("owners_unresolved"),
    }
}

// ---------------------------------------------------------------------------------------------
// bulk file loop
// ---------------------------------------------------------------------------------------------

/// `render_block(st, g, answer)`: one block of the review file.
pub fn render_block(store: &dyn Store, st: &State, g: &Group, answer: &str) -> Result<String> {
    let tg = if g.type_guess == "unknown" {
        "?"
    } else {
        g.type_guess.as_str()
    };
    let mut lines = vec![
        format!("### {}", title_of(&g.members)),
        format!("members: {}", json_list(&g.members)),
        format!("type: {tg}"),
        format!("docs: {}", g.docs.len()),
        format!("impact: {}", g.impact),
        format!("unblocks: {}", unblocks_text(g)),
    ];
    for s in suggest(store, st, g, 3)? {
        let who = s.entity_id.clone().unwrap_or_else(|| {
            format!(
                "new from source {}",
                s.ext_id.clone().unwrap_or_else(|| "None".into())
            )
        });
        let reasons: Vec<String> = s.reasons.iter().take(2).cloned().collect();
        let mut line = format!(
            "suggest: {who} ({}) {} {} - {}",
            s.ty.clone().unwrap_or_else(|| "None".into()),
            fmt2(s.score),
            s.band,
            one_line(&reasons.join("; "), 120)
        );
        if let Some(d) = s.definition.as_deref().filter(|d| !d.is_empty()) {
            line.push_str(" - ");
            line.push_str(&one_line(d, 80));
        }
        lines.push(line);
    }
    for q in pick_evidence(g, 2) {
        let label = evidence_label(&q).replacen("  [", " [", 1);
        lines.push(format!("evidence: {}{label}", json_str(&one_line(&q.quote, 220))));
    }
    lines.push(if answer.is_empty() {
        "answer:".to_string()
    } else {
        format!("answer: {answer}")
    });
    Ok(lines.join("\n") + "\n")
}

/// The answer written into a block of the export: an `alias:` of a suggestion that scores at least `likely_variant`, else blank.
pub fn prefill(store: &dyn Store, st: &State, g: &Group) -> Result<String> {
    let sg = suggest(store, st, g, 1)?;
    Ok(match sg.first() {
        Some(s)
            if s.entity_id.is_some()
                && s.score >= LIKELY
                && s.external_ref.is_none()
                && !s.ambiguous_scope =>
        {
            format!("alias:{}", s.entity_id.clone().unwrap_or_default())
        }
        _ => String::new(),
    })
}

/// The arguments of the exports and packs.
#[derive(Debug, Clone)]
pub struct PageOpts {
    pub n: usize,
    pub offset: usize,
    pub min_docs: usize,
    pub kind: String,
    pub show_all: bool,
}

impl Default for PageOpts {
    fn default() -> Self {
        Self {
            n: 100,
            offset: 0,
            min_docs: 1,
            kind: "any".into(),
            show_all: false,
        }
    }
}

fn state_for<'a>(
    store: &dyn Store,
    st: Option<&'a State>,
    show_all: bool,
    owned: &'a mut Option<State>,
) -> Result<&'a State> {
    if let Some(s) = st {
        return Ok(s);
    }
    Ok(owned.insert(analyze(
        store,
        &AnalyzeOpts {
            include_generic: show_all,
            ..AnalyzeOpts::default()
        },
    )?))
}

/// The review file: preamble, then one block per group of the page with its pre-filled answer.
pub fn export_markdown(store: &dyn Store, st: Option<&State>, o: &PageOpts) -> Result<String> {
    let mut owned = None;
    let st = state_for(store, st, o.show_all, &mut owned)?;
    let groups: Vec<&Group> = filter_groups(st, o.min_docs, &o.kind)
        .into_iter()
        .skip(o.offset)
        .take(o.n)
        .collect();
    let mut blocks = Vec::new();
    for g in groups {
        let ans = prefill(store, st, g)?;
        blocks.push(render_block(store, st, g, &ans)?);
    }
    Ok(format!("{PREAMBLE}\n{}", blocks.join("\n")))
}

/// The tally and effects of `apply_markdown` / `apply_pack`.
#[derive(Debug, Clone)]
pub struct ApplyReport {
    pub tally: BTreeMap<String, usize>,
    /// `{block, title, error}` (markdown) or `{id, error}` (pack).
    pub errors: Vec<Value>,
    pub promoted: usize,
    pub owners: usize,
    pub subjects: usize,
    pub before: Value,
    pub after: Value,
}

fn bump(t: &mut BTreeMap<String, usize>, k: &str) {
    *t.entry(k.to_string()).or_insert(0) += 1;
}

fn tally_text(t: &BTreeMap<String, usize>) -> String {
    t.iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Options of the apply paths.
#[derive(Debug, Clone, Default)]
pub struct ApplyOpts<'a> {
    pub dry_run: bool,
    pub log_dir: Option<&'a Path>,
    pub actor: Option<&'a str>,
}

fn field<'a>(fields: &'a [(String, String)], key: &str) -> Option<&'a str> {
    fields
        .iter()
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

/// Apply the answers of an edited review file; blocks with a blank answer are never touched.
#[allow(clippy::too_many_lines)]
pub fn apply_markdown(
    store: &dyn Store,
    text_in: &str,
    o: &ApplyOpts<'_>,
    out: &mut dyn Write,
) -> Result<ApplyReport> {
    let parsed = parse_markdown(text_in);
    let before = counts(store)?;
    let mut tally: BTreeMap<String, usize> = BTreeMap::new();
    let mut errors: Vec<Value> = Vec::new();
    let (mut promoted, mut owners, mut subjects) = (0, 0, 0);
    for (bi, b) in parsed.blocks.iter().enumerate() {
        let bi = bi + 1;
        let one = (|| -> Dres<Option<Value>> {
            let members: Vec<String> =
                match field(&b.fields, "members").and_then(|t| tks_core::json::parse_str(t).ok()) {
                    Some(Value::Array(a)) if !a.is_empty() && a.iter().all(Value::is_string) => {
                        a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()
                    }
                    _ => return derr("missing or unreadable `members:` line"),
                };
            let ans = b
                .fields
                .iter()
                .rev()
                .find(|(k, _)| k == "answer")
                .map(|(_, v)| v.as_str());
            let d = match ans {
                Some(a) => parse_answer(a).map_err(|f| DecisionError::new(f.message))?,
                None => None,
            };
            let Some(mut d) = d else {
                bump(&mut tally, "unanswered");
                return Ok(None);
            };
            if d["action"] == "skip" {
                bump(&mut tally, "skipped");
                return Ok(None);
            }
            let tg = field(&b.fields, "type");
            if let Some(ext_text) = field(&b.fields, "external").filter(|t| !t.is_empty())
                && let Ok(ext) = tks_core::json::parse_str(ext_text)
                && let Some(m) = d.as_object().cloned()
                && let Ok(nd) = attach_external(m, ext.get("answer").and_then(Value::as_str), Some(&ext))
            {
                d = Value::Object(nd);
            }
            let res = decide(
                store,
                &members,
                &d,
                &DecideOpts {
                    source: "apply",
                    actor: o.actor,
                    log_dir: o.log_dir,
                    type_guess: tg.filter(|t| *t != "?"),
                    dry_run: o.dry_run,
                    auto: false,
                },
            )?;
            Ok(Some(res))
        })();
        match one {
            Ok(None) => {}
            Ok(Some(res)) => {
                bump(
                    &mut tally,
                    if o.dry_run {
                        "would apply"
                    } else {
                        res["action"].as_str().unwrap_or("")
                    },
                );
                promoted += usize::try_from(res["promoted"].as_u64().unwrap_or(0)).unwrap_or(0);
                owners += usize::try_from(res["owners"].as_u64().unwrap_or(0)).unwrap_or(0);
                subjects += usize::try_from(res["subjects"].as_u64().unwrap_or(0)).unwrap_or(0);
                writeln!(
                    out,
                    "{}{}",
                    if o.dry_run { "DRY-RUN " } else { "" },
                    res["message"].as_str().unwrap_or("")
                )
                .map_err(|e| io(&e))?;
            }
            Err(TriageError::Decision(e)) => {
                errors.push(json!({"block": bi, "title": b.title, "error": e.message}));
                writeln!(out, "ERROR block {bi} ({}): {e}", b.title).map_err(|e| io(&e))?;
            }
            Err(TriageError::Store(e)) => return Err(e),
        }
    }
    let after = counts(store)?;
    writeln!(
        out,
        "\n{} block(s): {}, errors={}",
        parsed.blocks.len(),
        tally_text(&tally),
        errors.len()
    )
    .map_err(|e| io(&e))?;
    if !o.dry_run {
        writeln!(out, "moved {promoted} facts, bound {owners} owners").map_err(|e| io(&e))?;
        writeln!(
            out,
            "{}",
            format_counts(
                &counts_of(&before),
                &counts_of(&after),
                i64::try_from(promoted).unwrap_or(0),
                i64::try_from(owners).unwrap_or(0),
                i64::try_from(subjects).unwrap_or(0)
            )
        )
        .map_err(|e| io(&e))?;
    }
    Ok(ApplyReport {
        tally,
        errors,
        promoted,
        owners,
        subjects,
        before,
        after,
    })
}

// ---------------------------------------------------------------------------------------------
// question packs for chat tools
// ---------------------------------------------------------------------------------------------

/// `ch[label] = answer` of an insertion-ordered dict.
fn put(ch: &mut Vec<(String, String)>, label: String, answer: String) {
    match ch.iter_mut().find(|(l, _)| *l == label) {
        Some(e) => e.1 = answer,
        None => ch.push((label, answer)),
    }
}

/// `{choice label: answer string}` in display order.
pub fn pack_choices(store: &dyn Store, st: &State, g: &Group) -> Result<Vec<(String, String)>> {
    let mut ch: Vec<(String, String)> = Vec::new();
    for (i, s) in suggest(store, st, g, 2)?.into_iter().enumerate() {
        if s.kind.as_deref() == Some("new_from_source") {
            let ext = s.ext_id.clone().unwrap_or_default();
            put(
                &mut ch,
                format!(
                    "New Person from source: {} ({ext}, {})",
                    s.name.clone().unwrap_or_default(),
                    fmt2(s.score)
                ),
                format!("new:Person:{ext}"),
            );
            continue;
        }
        let name = s.name.clone().unwrap_or_default();
        let eid = s.entity_id.clone().unwrap_or_default();
        let mut label = if i == 0 {
            format!("Alias of {name} ({})", fmt2(s.score))
        } else {
            format!("Alias of {name}")
        };
        if ch.iter().any(|(l, _)| *l == label) {
            label.push_str(" [");
            label.push_str(&eid);
            label.push(']');
        }
        put(&mut ch, label, format!("alias:{eid}"));
    }
    for t in ["Person", "Service", "Team", "Project", "Concept"] {
        if tks_ontology::ENTITY_TYPES.contains(&t) {
            put(&mut ch, format!("New {t}"), format!("new:{t}"));
        }
    }
    if g.members.len() > 1 {
        put(&mut ch, "Same thing: merge variants".into(), "merge".into());
    }
    put(&mut ch, "Noise / ignore".into(), "noise".into());
    put(&mut ch, "Skip".into(), "skip".into());
    Ok(ch)
}

/// `pack_text(g)`: one question text (at most 600 characters).
#[must_use]
pub fn pack_text(g: &Group) -> String {
    let ev = pick_evidence(g, 1);
    let title = title_of(&g.members);
    text::pack_text(&PackParts {
        title: &title,
        type_guess: &g.type_guess,
        docs: g.docs.len(),
        facts_alone: i64::try_from(g.facts_alone).unwrap_or(0),
        owners: g.owners.len(),
        subjects: g.subjects.len(),
        evidence: ev.first().map(|e| PackEvidence {
            quote: &e.quote,
            no_surface: e.source == NO_SURFACE,
        }),
    })
}

/// The index of a pack: `[(qid, entry)]` in question order.
pub type PackIndex = Vec<(String, Value)>;

/// The questions of a pack and its index: `(questions, [(qid, entry)])` where a question is
/// `{id, text, type: "choice", choices: [labels]}` and an entry `{members, head, type_guess, choices: {label: answer}}`.
pub fn make_pack(store: &dyn Store, st: Option<&State>, o: &PageOpts) -> Result<(Vec<Value>, PackIndex)> {
    let mut owned = None;
    let st = state_for(store, st, o.show_all, &mut owned)?;
    let groups: Vec<&Group> = filter_groups(st, o.min_docs, &o.kind)
        .into_iter()
        .skip(o.offset)
        .take(o.n)
        .collect();
    let mut pack = Vec::new();
    let mut index = Vec::new();
    for (i, g) in groups.iter().enumerate() {
        let ch = pack_choices(store, st, g)?;
        let qid = format!("c{i}");
        let text = pack_text(g);
        let choices: Map<String, Value> = ch.iter().map(|(l, a)| (l.clone(), json!(a))).collect();
        let q = json!({"id": qid, "text": text, "type": "choice", "choices": ch.iter().map(|(l, _)| l.clone()).collect::<Vec<_>>()});
        let entry =
            json!({"members": g.members, "head": g.head, "type_guess": g.type_guess, "choices": choices});
        pack.push(q);
        index.push((qid, entry));
    }
    Ok((pack, index))
}

/// `_ID_RE`, `_DEF_RE` with Python's `\s` (which includes U+001C..U+001F).
static ID_RE: LazyLock<Regex> =
    LazyLock::new(|| compile(r"(?i)\bid[\s\x1c-\x1f]*[:=][\s\x1c-\x1f]*([^\s\x1c-\x1f]+)"));
static DEF_RE: LazyLock<Regex> =
    LazyLock::new(|| compile(r"(?i)\bdef(?:inition)?[\s\x1c-\x1f]*[:=][\s\x1c-\x1f]*(.+)$"));
static ID_COLON_RE: LazyLock<Regex> =
    LazyLock::new(|| compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*:[\s\x1c-\x1f]+[^\s\x1c-\x1f]"));

#[allow(clippy::expect_used)]
fn compile(p: &str) -> Regex {
    Regex::new(p).expect("constant pattern of tks-triage")
}

/// `(choice, free text)` -> decision. Free text may carry an entity id, a one-line definition, `id=<slug> def=<text>`,
/// `<slug>: definition`, or (with no choice at all) a full answer form.
pub fn interpret_pack_answer(
    store: &dyn Store,
    entry: &Value,
    choice: Option<&Value>,
    other: Option<&str>,
) -> Dres<Value> {
    let other = py_strip(other.unwrap_or(""));
    let choice_s = choice.filter(|c| truthy(c));
    let Some(choice) = choice_s else {
        if other.is_empty() {
            return Ok(json!({"action": "skip"}));
        }
        if let Ok(Some(d)) = parse_answer(other)
            && truthy(&d)
        {
            return Ok(d);
        }
        if let Some(eid) = store.resolve_entity(other)? {
            return Ok(json!({"action": "alias", "entity_id": eid}));
        }
        return derr(format!(
            "cannot interpret free text {}: give an entity id, or alias:<id> / new:<Type>:<id>[:definition] / noise",
            text::py_repr(other)
        ));
    };
    let action = choice
        .as_str()
        .and_then(|c| entry["choices"].get(c))
        .and_then(Value::as_str);
    let Some(action) = action else {
        return derr(format!("unknown choice {}", py_repr(choice)));
    };
    if let Some(rest) = action.strip_prefix("alias:") {
        let mut eid = rest.to_string();
        if !other.is_empty() {
            if let Some(alt) = store.resolve_entity(other)? {
                eid = alt;
            } else if rest.is_empty() && store.entity_type(other)?.is_some() {
                eid = other.to_string();
            }
        }
        if eid.is_empty() {
            return derr(format!(
                "alias of another entity: {} names no known entity (give its name or id)",
                text::py_repr(other)
            ));
        }
        return Ok(json!({"action": "alias", "entity_id": eid}));
    }
    if let Some(rest) = action.strip_prefix(crate::people::PREFIX) {
        let Some(ids) = crate::people::parse_ids(rest) else {
            return derr(format!(
                "people: {} names fewer than two people",
                text::py_repr(rest)
            ));
        };
        return Ok(json!({"action": "people", "entity_ids": ids}));
    }
    if action == "split" {
        return split_parts(store, entry, other);
    }
    if let Some(rest) = action.strip_prefix("split:") {
        return split_parts(store, entry, if other.is_empty() { rest } else { other });
    }
    if let Some(rest) = action.strip_prefix("new:") {
        let (typ, _, preset) = match rest.split_once(':') {
            Some((a, b)) => (a, ":", b),
            None => (rest, "", ""),
        };
        let mut eid: Option<String> = (!preset.is_empty()).then(|| preset.to_string());
        let mut defn: Option<String> = None;
        if !other.is_empty() {
            let m_id = ID_RE.captures(other);
            let m_def = DEF_RE.captures(other);
            if m_id.is_some() || m_def.is_some() {
                eid = m_id.as_ref().map(|m| m[1].to_string());
                defn = match &m_def {
                    Some(m) => Some(py_strip(&m[1]).to_string()),
                    None => Some(
                        ID_RE
                            .replace_all(other, "")
                            .trim_matches(&[' ', ';', ','][..])
                            .to_string(),
                    ),
                }
                .filter(|s| !s.is_empty());
            } else if ID_COLON_RE.is_match(other) {
                if let Some((a, b)) = other.split_once(':') {
                    eid = Some(py_strip(a).to_string());
                    defn = Some(py_strip(b).to_string());
                }
            } else if slug_ok(other) && store.entity_type(other)?.is_none() {
                eid = Some(other.to_string());
            } else {
                defn = Some(other.to_string());
            }
        }
        let eid = match eid.filter(|e| !e.is_empty()) {
            Some(e) => e,
            None => unique_id(store, entry["head"].as_str().unwrap_or_default())?,
        };
        return Ok(json!({"action": "new", "type": typ, "entity_id": eid, "definition": defn}));
    }
    Ok(json!({"action": action}))
}

/// The parts of a split answer (DECISIONS RA-2): `member = answer; ...`, each answer free text as an edit takes it (an entity name or
/// id, `alias:<id>`, `new:<Type>`, `noise`). Every member named must belong to the group; members not named stay open.
fn split_parts(store: &dyn Store, entry: &Value, other: &str) -> Dres<Value> {
    let members: Vec<String> = entry["members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let mut parts: Vec<(String, Value)> = Vec::new();
    for p in other.split(';').map(py_strip).filter(|p| !p.is_empty()) {
        let Some((m, a)) = p.split_once('=') else {
            return derr(format!("split: {} is not member = answer", text::py_repr(p)));
        };
        let (m, a) = (py_strip(m), py_strip(a));
        if a.is_empty() {
            return derr(format!("split: {} has no answer", text::py_repr(m)));
        }
        let Some(member) = members
            .iter()
            .find(|x| crate::text::key_of(x) == crate::text::key_of(m))
        else {
            return derr(format!(
                "split: {} is not a member of this group",
                text::py_repr(m)
            ));
        };
        // `new:<Type>` without an id: the member's own id, as a pack's `New <Type>` choice gives it
        let d = match a.strip_prefix("new:").filter(|t| !t.contains(':')) {
            Some(t) => match crate::text::canon_type(Some(t)) {
                Some(ty) => {
                    json!({"action": "new", "type": ty, "entity_id": unique_id(store, member)?, "name": member})
                }
                None => return derr(format!("split: {} is not a type", text::py_repr(t))),
            },
            None => interpret_pack_answer(
                store,
                &json!({"members": [member], "head": member, "choices": {}}),
                None,
                Some(a),
            )?,
        };
        parts.push((member.clone(), d));
    }
    if parts.len() < 2 {
        return derr("split: give at least two members their own answers (member = answer; member = answer)");
    }
    Ok(
        json!({"action": "split", "parts": parts.into_iter().map(|(m, d)| json!({"member": m, "decision": d})).collect::<Vec<_>>()}),
    )
}

/// The decisions a split answer runs, in order (DECISIONS PF-3): skipped parts dropped; the members whose answer is the same new
/// entity id, and the members answered `alias:<id>` of an id another part of the same split creates, are one decision over all of
/// them (at the first such part's place, with its decision), so a split never creates one entity twice nor aliases an entity before
/// it exists. Every other part is its own decision.
#[must_use]
pub fn split_units(parts: &[Value]) -> Vec<(Vec<String>, Value)> {
    let new_id =
        |d: &Value| (d["action"] == "new").then(|| d["entity_id"].as_str().unwrap_or("").to_string());
    let created: std::collections::BTreeSet<String> = parts
        .iter()
        .filter_map(|p| new_id(&p["decision"]))
        .filter(|e| !e.is_empty())
        .collect();
    let mut out: Vec<(Vec<String>, Value)> = Vec::new();
    let mut at: BTreeMap<String, usize> = BTreeMap::new();
    let mut waiting: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for p in parts {
        let d = &p["decision"];
        let m = p["member"].as_str().unwrap_or("").to_string();
        if d["action"] == "skip" {
            continue;
        }
        let joins = match d["action"].as_str() {
            Some("new") => new_id(d).filter(|e| !e.is_empty()),
            Some("alias") => d["entity_id"]
                .as_str()
                .filter(|e| created.contains(*e))
                .map(str::to_string),
            _ => None,
        };
        match joins {
            Some(e) if at.contains_key(&e) => out[at[&e]].0.push(m),
            // an alias of an entity a LATER part creates joins that part
            Some(e) if d["action"] == "alias" => waiting.entry(e).or_default().push(m),
            Some(e) => {
                let mut ms = vec![m];
                ms.extend(waiting.remove(&e).unwrap_or_default());
                at.insert(e, out.len());
                out.push((ms, d.clone()));
            }
            None => out.push((vec![m], d.clone())),
        }
    }
    out
}

/// Apply the answers of a pack (`{qid: choice, qid_other: free text}`) to its index.
#[allow(clippy::too_many_lines)]
pub fn apply_pack(
    store: &dyn Store,
    index: &[(String, Value)],
    answers: &Value,
    o: &ApplyOpts<'_>,
    out: &mut dyn Write,
) -> Result<ApplyReport> {
    let before = counts(store)?;
    let mut tally: BTreeMap<String, usize> = BTreeMap::new();
    let mut errors: Vec<Value> = Vec::new();
    let (mut promoted, mut owners, mut subjects) = (0, 0, 0);
    for (qid, entry) in index {
        let choice = answers.get(qid);
        let other = answers
            .get(format!("{qid}_other"))
            .filter(|v| truthy(v))
            .map(tks_core::pyval::py_str);
        if !choice.is_some_and(truthy) && other.as_deref().is_none_or(|t| py_strip(t).is_empty()) {
            bump(&mut tally, "unanswered");
            continue;
        }
        let one = (|| -> Dres<Option<Value>> {
            let mut d = interpret_pack_answer(store, entry, choice, other.as_deref())?;
            if d["action"] == "skip" {
                bump(&mut tally, "skipped");
                return Ok(None);
            }
            if let (Some(c), Some(ext)) = (
                choice.filter(|c| truthy(c)),
                entry.get("external").filter(|e| truthy(e)),
            ) {
                let ans = c
                    .as_str()
                    .and_then(|c| entry["choices"].get(c))
                    .and_then(Value::as_str);
                let e = ans.and_then(|a| ext.get(a));
                if let Some(m) = d.as_object().cloned() {
                    d = Value::Object(attach_external(m, ans, e).map_err(|f| fault_err(&f))?);
                }
            }
            let members: Vec<String> = entry["members"]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            if d["action"] == "split" {
                // PF-2: one split answer is one unit (a part that fails undoes the parts before it); PF-3: members that name the
                // same new entity (or an alias of the entity another part of this split creates) are decided together
                let parts = d["parts"].as_array().cloned().unwrap_or_default();
                return crate::decide::in_unit(store, || {
                    let mut last = Value::Null;
                    let mut msgs = Vec::new();
                    for (ms, dec) in split_units(&parts) {
                        let r = decide(
                            store,
                            &ms,
                            &dec,
                            &DecideOpts {
                                source: "apply-pack",
                                actor: o.actor,
                                log_dir: o.log_dir,
                                type_guess: None,
                                dry_run: o.dry_run,
                                auto: false,
                            },
                        )?;
                        msgs.push(r["message"].as_str().unwrap_or("").to_string());
                        last = r;
                    }
                    if let Some(m) = last.as_object_mut() {
                        m.insert("message".into(), json!(msgs.join("\n")));
                        m.insert("action".into(), json!("split"));
                    }
                    Ok(Some(last))
                });
            }
            let res = decide(
                store,
                &members,
                &d,
                &DecideOpts {
                    source: "apply-pack",
                    actor: o.actor,
                    log_dir: o.log_dir,
                    type_guess: entry.get("type_guess").and_then(Value::as_str),
                    dry_run: o.dry_run,
                    auto: false,
                },
            )?;
            Ok(Some(res))
        })();
        match one {
            Ok(None) => {}
            Ok(Some(res)) => {
                bump(
                    &mut tally,
                    if o.dry_run {
                        "would apply"
                    } else {
                        res["action"].as_str().unwrap_or("")
                    },
                );
                promoted += usize::try_from(res["promoted"].as_u64().unwrap_or(0)).unwrap_or(0);
                owners += usize::try_from(res["owners"].as_u64().unwrap_or(0)).unwrap_or(0);
                subjects += usize::try_from(res["subjects"].as_u64().unwrap_or(0)).unwrap_or(0);
                writeln!(
                    out,
                    "{}{}",
                    if o.dry_run { "DRY-RUN " } else { "" },
                    res["message"].as_str().unwrap_or("")
                )
                .map_err(|e| io(&e))?;
            }
            Err(TriageError::Decision(e)) => {
                errors.push(json!({"id": qid, "error": e.message}));
                writeln!(out, "ERROR {qid}: {e}").map_err(|e| io(&e))?;
            }
            Err(TriageError::Store(e)) => return Err(e),
        }
    }
    let after = counts(store)?;
    writeln!(
        out,
        "\n{} question(s): {}, errors={}",
        index.len(),
        tally_text(&tally),
        errors.len()
    )
    .map_err(|e| io(&e))?;
    if !o.dry_run {
        writeln!(out, "moved {promoted} facts, bound {owners} owners").map_err(|e| io(&e))?;
        writeln!(
            out,
            "{}",
            format_counts(
                &counts_of(&before),
                &counts_of(&after),
                i64::try_from(promoted).unwrap_or(0),
                i64::try_from(owners).unwrap_or(0),
                i64::try_from(subjects).unwrap_or(0)
            )
        )
        .map_err(|e| io(&e))?;
    }
    let _ = norm_ws;
    Ok(ApplyReport {
        tally,
        errors,
        promoted,
        owners,
        subjects,
        before,
        after,
    })
}
