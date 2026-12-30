//! One daily review across kinds (port of `tks/review_pack.py`, HY-4 / RB-1..RB-6 / PG-3): the BLOCKING items of [`crate::bound`]
//! (registry groups and commitment corrections) in its order, at most `policies.poc.backlog.daily_review` a day, in the shapes of
//! `clarifications.pack` so the answers go back through `clarifications.apply_pack`. Every question carries `kind`, `payoff`,
//! `quote`, one-key `keys` (a accept, r reject, e edit, s skip, h show held) and its `effect`.

use crate::Result;
use crate::bound::{Assessment, assess, confirm_text, effect_text};
use serde_json::{Map, Value, json};
use std::fmt::Write as _;
use tks_core::SortDyn;
use tks_store::Store;
use tks_triage::{Group, State};
use tks_workspace::Workspace;

/// The keys and what they answer.
pub const KEYS: [(&str, &str); 5] = [
    ("a", "accept"),
    ("r", "reject"),
    ("e", "edit"),
    ("s", "skip"),
    ("h", "show held"),
];
/// The `h` key: shows the facts accepting would leave staged (not an answer).
pub const SHOW_HELD: &str = "show held";
/// A question's quote is cut to this many characters.
pub const QUOTE_MAX: usize = 300;

/// `_proposal`: the label `a` accepts for a registry group: an alias suggestion at least as sure as the alias auto-promotion
/// threshold, else a person from a lookup source, else a new entity of the group's type guess.
pub fn proposal(
    store: &dyn Store,
    st: &State,
    g: &Group,
    ch: &[(String, String)],
    ws: &Workspace,
) -> Result<Option<String>> {
    let top = tks_triage::evidence::suggest(store, st, g, 1)?.into_iter().next();
    if let Some(t) = top
        && t.kind.as_deref() != Some("new_from_source")
        && t.score >= ws.policies.auto_promotion.min_confidence_alias
    {
        let want = format!("alias:{}", t.entity_id.unwrap_or_default());
        return Ok(ch.iter().find(|(_, a)| *a == want).map(|(l, _)| l.clone()));
    }
    if let Some((l, _)) = ch.iter().find(|(_, a)| a.starts_with("new:Person:")) {
        return Ok(Some(l.clone()));
    }
    let tg = g.type_guess.trim_matches(tks_textnorm::is_py_space);
    if tg.is_empty() || tg == "unknown" {
        return Ok(None);
    }
    let want = format!("new:{tg}");
    Ok(ch.iter().find(|(_, a)| *a == want).map(|(l, _)| l.clone()))
}

fn keys_of(choices: &[String], accept: Option<&str>, reject: &str) -> Map<String, Value> {
    let mut k = Map::new();
    if let Some(a) = accept.filter(|a| choices.iter().any(|c| c == a)) {
        k.insert("a".into(), json!(a));
    }
    if choices.iter().any(|c| c == reject) {
        k.insert("r".into(), json!(reject));
    }
    k.insert("e".into(), json!("other"));
    if choices.iter().any(|c| c == "Skip") {
        k.insert("s".into(), json!("Skip"));
    }
    k
}

/// `_ESTIMATE.sub(" Answering binds", body)`: the gate's exact count replaces the group's estimate.
fn drop_estimate(body: &str) -> String {
    let Some(i) = body.find(" Answering promotes ~") else {
        return body.to_string();
    };
    let rest = &body[i + " Answering promotes ~".len()..];
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    let tail = &rest[digits..];
    if digits > 0 && tail.starts_with(" fact(s), binds") {
        format!(
            "{} Answering binds{}",
            &body[..i],
            &tail[" fact(s), binds".len()..]
        )
    } else {
        body.to_string()
    }
}

fn cut_quote(q: &str) -> Value {
    if q.is_empty() {
        return Value::Null;
    }
    if q.chars().count() <= QUOTE_MAX {
        return json!(q);
    }
    json!(format!("{}…", q.chars().take(QUOTE_MAX - 1).collect::<String>()))
}

/// The split choice (RA-2): a group that joins different things; the answer text gives each member its own answer.
pub const SPLIT: &str = "Split: these are different things (type: member = answer; ...)";
/// The alias-of-another-entity choice (RA-2): the answer text names the entity.
pub const ALIAS_OTHER: &str = "Alias of another known entity (type its name or id)";

/// PC-1: the `People: A + B` choice of a group whose head (else its first member that does) names two or more registry people.
pub(crate) fn people_choice(
    store: &dyn tks_store::Store,
    head: &str,
    members: &[String],
) -> Result<Option<(String, String)>> {
    for s in std::iter::once(head).chain(members.iter().map(String::as_str)) {
        if let Some(found) = tks_triage::people::offer(store, s)? {
            let ids: Vec<String> = found.into_iter().map(|(_, e)| e).collect();
            return Ok(Some((
                tks_triage::people::label(store, &ids)?,
                tks_triage::people::answer_of(&ids),
            )));
        }
    }
    Ok(None)
}

/// `policies.poc.precheck.choices`: the people, split and alias-of-another-entity choices of a group question. PC-1: when the head
/// (or a member) splits on ` / `, `&` or `and` into two or more parts that each resolve to a registry Person, `People: A + B` answers
/// `people:<id>+<id>` (the surface refers to each of them).
pub(crate) fn extra_choices(
    store: &dyn tks_store::Store,
    ch: &mut Vec<(String, String)>,
    g: &Group,
) -> Result<()> {
    let at = ch.iter().position(|(_, a)| a == "noise").unwrap_or(ch.len());
    let mut add: Vec<(String, String)> = people_choice(store, &g.head, &g.members)?.into_iter().collect();
    if g.members.len() > 1 || g.head.split_whitespace().count() > 1 || g.head.contains('/') {
        add.push((SPLIT.to_string(), "split".to_string()));
    }
    add.push((ALIAS_OTHER.to_string(), "alias:".to_string()));
    for (n, c) in add.into_iter().enumerate() {
        ch.insert(at + n, c);
    }
    Ok(())
}

/// Show a pre-check answer (RA-4): key `a` takes it, the text says so with the evidence; a pre-fill whose item changed is ignored.
pub(crate) fn apply_prefill(
    q: &mut Map<String, Value>,
    keys: &mut Map<String, Value>,
    entry: &mut Value,
    pf: &Value,
    fp: &str,
) {
    if pf["fingerprint"].as_str() != Some(fp) {
        return;
    }
    let label = pf["label"].as_str().unwrap_or("").to_string();
    let answer = pf["answer"].as_str().unwrap_or("").to_string();
    if label.is_empty() || answer.is_empty() {
        return;
    }
    let mut labels: Vec<String> = q
        .get("choices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    if !labels.contains(&label) {
        labels.insert(0, label.clone());
        q.insert("choices".into(), json!(labels));
        if let Some(c) = entry.get_mut("choices").and_then(Value::as_array_mut) {
            c.insert(0, json!({"label": label, "answer": answer}));
        }
    }
    keys.insert("a".into(), json!(label));
    let ev: Vec<String> = pf["quotes"]
        .as_array()
        .into_iter()
        .flatten()
        .take(2)
        .map(|x| {
            format!(
                "{}: \"{}\"",
                x["doc_id"].as_str().unwrap_or(""),
                x["quote"]
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .take(160)
                    .collect::<String>()
            )
        })
        .collect();
    let text = q.get("text").and_then(Value::as_str).unwrap_or("").to_string();
    let mut t = format!("Pre-check: {label}");
    // PC-5: the lower judge confidence, shown before `a` takes the answer (absent on a pre-fill written before PC-5)
    let conf = pf.get("confidence").and_then(Value::as_f64);
    let mut paren: Vec<String> = Vec::new();
    if let Some(c) = conf {
        paren.push(format!("lower judge confidence {c:.2}"));
    }
    if !ev.is_empty() {
        paren.push(format!("evidence: {}", ev.join("; ")));
    }
    if !paren.is_empty() {
        let _ = write!(t, " ({})", paren.join("; "));
    }
    t.push_str(". ");
    q.insert("text".into(), json!(format!("{t}{text}")));
    let mut pc = json!({"answer": answer, "label": label, "quotes": pf["quotes"], "why": pf["why"]});
    if let Some(c) = conf {
        pc["confidence"] = json!(c);
    }
    q.insert("precheck".into(), pc);
}

/// `pack(store, ws, limit, offset)` over an existing assessment: `(questions, index)`.
#[allow(clippy::too_many_lines)]
pub fn pack_of(
    a: &Assessment<'_>,
    ws: &Workspace,
    limit: usize,
    offset: usize,
) -> Result<(Vec<Value>, Vec<Value>)> {
    page_of(a, ws, limit, offset, true)
}

/// [`pack_of`]; `daily` = the daily pack (clamped to `daily_review`, the pre-check's pre-fills shown, RA-4); `false` = the same
/// questions for the pre-check's own preparation (no clamp, no pre-fill).
#[allow(clippy::too_many_lines)]
pub fn page_of(
    a: &Assessment<'_>,
    ws: &Workspace,
    limit: usize,
    offset: usize,
    daily: bool,
) -> Result<(Vec<Value>, Vec<Value>)> {
    let store = a.answers.store;
    let st = &a.st;
    let pol = crate::precheck::policy(ws);
    let lim = if daily {
        limit.min(usize::try_from(ws.policies.backlog.daily_review.max(0)).unwrap_or(0))
    } else {
        limit
    };
    let prefill = if daily {
        crate::precheck::prefill_for(ws)
    } else {
        None
    };
    let page: Vec<_> = a.blocking().into_iter().skip(offset).take(lim).collect();
    let (mut qs, mut index) = (Vec::new(), Vec::new());
    for (n, x) in page.into_iter().enumerate() {
        let qid = format!("q{}", offset + n);
        let why = format!("Why: {}. ", effect_text(&x.effect));
        let conf = x.effect.get("confirm").cloned();
        let (mut q, mut entry, quote, mut keys) = if let Some(gi) = x.group {
            let g = &st.groups[gi];
            let mut ch = tks_triage::bulk::pack_choices(store, st, g)?;
            if pol.choices {
                extra_choices(store, &mut ch, g)?;
            }
            let accept = if pol.proposals {
                crate::proposal::proposal(store, st, g, &mut ch, ws)?
            } else {
                proposal(store, st, g, &ch, ws)?
            };
            let labels: Vec<String> = ch.iter().map(|(l, _)| l.clone()).collect();
            let ev = tks_triage::evidence::pick_evidence(g, 1);
            let quote = ev.first().map(|e| e.quote.clone()).unwrap_or_default();
            let mut body = tks_triage::bulk::pack_text(g);
            if conf.is_some() && accept.is_some() {
                body = drop_estimate(&body);
            }
            let mut text = format!("{why}{body}");
            if let Some(acc) = &accept {
                let _ = write!(text, " Proposed: {acc}.");
            }
            if let (Some(c), Some(_)) = (&conf, &accept) {
                text.push(' ');
                text.push_str(&confirm_text(c));
            }
            let mut q = Map::new();
            q.insert("id".into(), json!(qid));
            q.insert("text".into(), json!(text));
            q.insert("choices".into(), json!(labels));
            let entry = json!({"id": qid, "members": g.members, "head": g.head, "type_guess": g.type_guess,
                               "choices": ch.iter().map(|(l, an)| json!({"label": l, "answer": an})).collect::<Vec<_>>()});
            let mut keys = keys_of(&labels, accept.as_deref(), "Noise / ignore");
            if pol.choices {
                if labels.iter().any(|l| l == SPLIT) {
                    keys.insert("p".into(), json!(SPLIT));
                }
                keys.insert("o".into(), json!(ALIAS_OTHER));
            }
            if let (Some(c), Some(_)) = (&conf, &accept)
                && c["held"].as_u64().unwrap_or(0) > 0
            {
                keys.insert("h".into(), json!(SHOW_HELD));
                q.insert("held_facts".into(), c["held_facts"].clone());
            }
            (q, entry, quote, keys)
        } else {
            let corr = x.correction.clone().unwrap_or(Value::Null);
            let row = &a.answers.rows[&x.members[0]];
            let (qv, mut entry) = tks_commitment_fix::ops::pack_one(row, &corr, &qid);
            let mut q = qv.as_object().cloned().unwrap_or_default();
            let more = x.members.len() - 1;
            let mut text = format!("{why}{}", q.get("text").and_then(Value::as_str).unwrap_or(""));
            if more > 0 {
                let _ = write!(
                    text,
                    " (the same fix for {more} other record(s) of this ask: one answer settles all)"
                );
            }
            q.insert("text".into(), json!(text));
            entry["members"] = json!(x.members);
            let labels: Vec<String> = q
                .get("choices")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            let keys = keys_of(
                &labels,
                Some("Apply the proposed correction"),
                "Keep the record as it is",
            );
            let quote = tks_store::row_str(row, "quote").unwrap_or("").to_string();
            (q, entry, quote, keys)
        };
        let mut eff: Map<String, Value> = x
            .effect
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| k.as_str() != "confirm")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if let Some(c) = conf.as_ref().filter(|_| keys.contains_key("a")) {
            eff.insert("confirms".into(), c["confirms"].clone());
            eff.insert("held".into(), c["held"].clone());
            eff.insert("held_by".into(), c["held_by"].clone());
        }
        eff.insert("tier".into(), json!(x.tier));
        if let Some(pf) = prefill.as_ref().and_then(|p| p.get(&x.key)) {
            apply_prefill(
                &mut q,
                &mut keys,
                &mut entry,
                pf,
                &crate::precheck::item_fingerprint(a, x),
            );
        }
        q.insert("kind".into(), json!(x.kind));
        q.insert("payoff".into(), json!(x.payoff));
        q.insert("quote".into(), cut_quote(&quote));
        q.insert("keys".into(), Value::Object(keys));
        q.insert("effect".into(), Value::Object(eff));
        qs.push(Value::Object(q));
        index.push(entry);
    }
    Ok((qs, index))
}

/// `review_pack.pack(store, ws, limit, offset)`: the bounded daily review across kinds.
pub fn pack(
    store: &dyn Store,
    ws: &Workspace,
    limit: usize,
    offset: usize,
) -> Result<(Vec<Value>, Vec<Value>)> {
    pack_focus(store, ws, limit, offset, 1).map(|(q, i, _)| (q, i))
}

/// A focused pack: the questions, the index and `(focus rows, open rows)` ([`pack_focus`]).
pub type FocusPack = (Vec<Value>, Vec<Value>, (usize, usize));

/// [`pack`] focused on `min_docs` (SG-5, [`Assessment::focus`]; 1: not focused, counts 0): the questions, the index and `(focus
/// rows, open rows)`.
///
/// # Errors
/// As [`pack`].
pub fn pack_focus(
    store: &dyn Store,
    ws: &Workspace,
    limit: usize,
    offset: usize,
    min_docs: usize,
) -> Result<FocusPack> {
    let prov = tks_engine::read::provenance_of(store)?;
    let rt = tks_engine::read::Retriever::new(store, Some(&ws.corpus_dir), &prov)?;
    let mut a = assess(store, ws, &rt)?;
    let n = if min_docs > 1 { a.focus(min_docs)? } else { (0, 0) };
    let (q, i) = pack_of(&a, ws, limit, offset)?;
    Ok((q, i, n))
}

/// `review_pack.totals(store, ws)`: the open review items (blocking + dormant), expired and settled counted apart.
pub fn totals(store: &dyn Store, ws: &Workspace) -> Result<Value> {
    let prov = tks_engine::read::provenance_of(store)?;
    let rt = tks_engine::read::Retriever::new(store, Some(&ws.corpus_dir), &prov)?;
    let t = assess(store, ws, &rt)?.totals();
    let mut out = t.as_object().cloned().unwrap_or_default();
    let ent = out.remove("entity").unwrap_or(Value::Null);
    let com = out.remove("commitment").unwrap_or(Value::Null);
    let open = |v: &Value| v["blocking"].as_u64().unwrap_or(0) + v["dormant"].as_u64().unwrap_or(0);
    let mut r = Map::new();
    r.insert("entity".into(), json!(open(&ent)));
    r.insert("commitment".into(), json!(open(&com)));
    r.insert("total".into(), out.get("open").cloned().unwrap_or(json!(0)));
    for (k, v) in out {
        r.insert(k, v);
    }
    r.insert("by_kind".into(), json!({"entity": ent, "commitment": com}));
    Ok(Value::Object(r))
}

/// `answer_of(question, key, text)`: one keystroke -> the `apply_pack` answer `{id, choice | other}`.
pub fn answer_of(question: &Value, key: &str, text: Option<&str>) -> std::result::Result<Value, String> {
    let key: String = key.trim().to_lowercase().chars().take(1).collect();
    let id = question["id"].as_str().unwrap_or("");
    let k = question
        .get("keys")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let Some(v) = k.get(&key).and_then(Value::as_str) else {
        let mut offered: Vec<&String> = k.keys().collect();
        offered.sort_dyn();
        let offered: Vec<&str> = offered.into_iter().map(String::as_str).collect();
        return Err(format!(
            "key {} is not offered for {id} (offered: {})",
            tks_core::pyval::py_repr_str(&key),
            offered.join(", ")
        ));
    };
    if v == SHOW_HELD {
        return Err(format!(
            "{} shows the facts accepting would leave staged ({id}: held_facts); it is not an answer",
            tks_core::pyval::py_repr_str(&key)
        ));
    }
    if v == SPLIT || v == ALIAS_OTHER {
        let t = text.unwrap_or("").trim();
        if t.is_empty() {
            return Err(format!(
                "{} needs the text (member = answer; ... / the entity's name)",
                tks_core::pyval::py_repr_str(&key)
            ));
        }
        return Ok(json!({"id": id, "choice": v, "other": t}));
    }
    if v == "other" {
        let t = text.unwrap_or("").trim();
        if t.is_empty() {
            return Err("edit (e) needs the corrected text".into());
        }
        return Ok(json!({"id": id, "other": t}));
    }
    Ok(json!({"id": id, "choice": v}))
}

/// What the commitment-correction answers of one `clarifications.apply_pack` did.
#[derive(Debug, Clone, Default)]
pub struct CfixApplied {
    pub applied: usize,
    pub unanswered: usize,
    pub errors: Vec<Value>,
}

/// Is an index entry a commitment correction (`head` = `commitment:<rec_id>`)?
#[must_use]
pub fn is_cfix(entry: &Value) -> bool {
    entry
        .get("head")
        .and_then(Value::as_str)
        .is_some_and(|h| h.starts_with(tks_commitment_fix::HEAD_PREFIX))
}

/// The commitment corrections of an `apply_pack` (`l1_ops._cl_apply_pack`): one human data correction per record of each answered
/// entry (a collapsed question applies its answer to every record), through `commitment_fix.answer` WITHOUT taking the workspace
/// lock (the dispatcher holds it, RB-6). `entries`: `(question id, {members, choices: {label: answer}})`; `answers`: `{id: choice,
/// id_other: text}`.
pub fn apply_cfix(
    store: &dyn Store,
    ws: &Workspace,
    entries: &[(String, Value)],
    answers: &Map<String, Value>,
    dry_run: bool,
) -> CfixApplied {
    let mut out = CfixApplied::default();
    for (q, e) in entries {
        let ch = answers.get(q).and_then(Value::as_str).filter(|x| !x.is_empty());
        let other = answers
            .get(&format!("{q}_other"))
            .and_then(Value::as_str)
            .filter(|x| !x.is_empty());
        if ch.is_none() && other.is_none() {
            out.unanswered += 1;
            continue;
        }
        let mapped = ch.map(|c| {
            e["choices"]
                .get(c)
                .and_then(Value::as_str)
                .unwrap_or(c)
                .to_string()
        });
        // a pre-check edit (RA-4): `edit:<field>=<value>; ...` is the edit text
        let (mapped, other) = match mapped.as_deref().and_then(|m| m.strip_prefix("edit:")) {
            Some(fix) => (
                None,
                Some(
                    fix.split(';')
                        .map(|p| p.trim().replacen('=', ": ", 1))
                        .collect::<Vec<_>>()
                        .join("; "),
                ),
            ),
            None => (mapped, other.map(str::to_string)),
        };
        let other = other.as_deref();
        for rid in e["members"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            match tks_commitment_fix::ops::answer(store, ws, rid, mapped.as_deref(), other, dry_run, false) {
                Ok(res) => {
                    if res.get("changed").is_some_and(tks_core::pyval::truthy) {
                        out.applied += 1;
                    }
                }
                Err(err) => {
                    out.errors
                        .push(json!({"id": q, "error": err.message.chars().take(500).collect::<String>()}));
                    break;
                }
            }
        }
    }
    out
}
