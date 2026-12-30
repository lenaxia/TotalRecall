//! Evaluating one concept group against its evidence: the decision rules (`evaluate_group` and its helpers of the reference).
//!
//! `confidence = clamp(strength * fidelity * consistency * match_factor * type_factor + bonus, 0, 1)`, quantised once with
//! `q3f`. The product is evaluated left to right exactly as the reference writes it (float results depend on the order).

use crate::deps::{canon_type, digits, expansions_equivalent, fidelity_of, key_of, nkey};
use crate::model::{
    BONUS_CAP, BONUS_PER_DOC, CONTRADICTED_CAP, Cfg, Ev, HELD_REASON, INCONSISTENT, MATCH_BASE, MATCH_WEIGHT,
    Res, Result, SOURCE_UNVERIFIED_CAP, TYPE_MISMATCH, internal, is_glossary_form,
};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use tks_candidates::{LIKELY, POSSIBLE, identifier_conflict, make_form, most_frequent, pair_score, q};
use tks_core::SortDyn;
use tks_core::pyval::{py_repr, py_repr_str};
use tks_matcher::{Index, propose_in};
use tks_store::{Store, row_str};

/// The existing entity an expansion points at.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub entity_id: String,
    pub score: f64,
    pub band: String,
    pub blocked: Option<String>,
}

/// `fmt(x)` with two places (`numeric.fmt`); a non-finite number prints as is.
#[must_use]
pub fn fmt2(x: f64) -> String {
    tks_core::numeric::fmt(x, 2).unwrap_or_else(|_| format!("{x}"))
}

/// The first element with the largest key (`max(items, key=...)` keeps the first of equal keys).
pub(crate) fn argmax<'a>(items: &[&'a Ev], key: impl Fn(&Ev) -> f64) -> Option<&'a Ev> {
    let mut best: Option<(&'a Ev, f64)> = None;
    for e in items {
        let k = key(e);
        if best.is_none_or(|(_, bk)| k > bk) {
            best = Some((e, k));
        }
    }
    best.map(|(e, _)| e)
}

/// `fidelity_factor(ev, meta_of)`: the row's own fidelity, else the type of its document's metadata.
pub fn fidelity_factor(e: &Ev, meta_type: &dyn Fn(&str) -> Option<String>) -> f64 {
    let own = e.fidelity.as_deref().filter(|f| !f.is_empty());
    match own {
        Some(f) => fidelity_of(Some(f)),
        None => fidelity_of(meta_type(&e.doc).as_deref()),
    }
}

/// `usage_conflicts(store, keys, etype)`: staged facts that use one of `keys` as an endpoint whose predicate forbids `etype`.
pub fn usage_conflicts(store: &dyn Store, keys: &BTreeSet<String>, etype: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for r in store.staged_facts(Some("open"))? {
        let pred = row_str(&r, "predicate").unwrap_or_default();
        let Some(p) = tks_ontology::predicate(pred) else {
            continue;
        };
        let subj_ent = row_str(&r, "subject_entity_id").filter(|s| !s.is_empty());
        let sfs = if subj_ent.is_none() {
            row_str(&r, "subject_surface").filter(|s| !s.is_empty())
        } else {
            None
        };
        if let Some(sfs) = sfs
            && keys.contains(&key_of(sfs))
            && !p.subject_types.contains(&etype)
        {
            out.push(format!(
                "subject of {pred} expects {}, not {etype}",
                p.subject_types.join("/")
            ));
        }
        let obj_ent = row_str(&r, "object_entity_id").filter(|s| !s.is_empty());
        if let Some(o) = row_str(&r, "object_surface").filter(|s| !s.is_empty())
            && obj_ent.is_none()
            && keys.contains(&key_of(o))
            && !p.object_types.is_empty()
            && !p.object_types.contains(&etype)
        {
            out.push(format!(
                "object of {pred} expects {}, not {etype}",
                p.object_types.join("/")
            ));
        }
    }
    Ok(out)
}

/// `entity_target(exp, st, store)`: an exact registry hit (score 1.0) or the matcher's best candidate at or above
/// `possible_variant`; identifiers that differ by digits or segments are `blocked`.
pub fn entity_target(exp: &str, idx: &Index, store: &dyn Store) -> Result<Option<Target>> {
    if let Some(eid) = store.resolve_entity(exp)? {
        return Ok(Some(Target {
            entity_id: eid,
            score: 1.0,
            band: "exact".into(),
            blocked: None,
        }));
    }
    let top = propose_in(exp, idx, None, 1);
    let Some(top) = top.first() else {
        return Ok(None);
    };
    if top.score < POSSIBLE {
        return Ok(None);
    }
    let eid = top.entity_id.clone();
    let sf = make_form(exp);
    let mut blocked: Option<String> = None;
    let pos = idx.position(&eid);
    let forms: &[tks_candidates::Form] = pos.map_or(&[][..], |p| idx.forms[p].as_slice());
    for fm in forms {
        if let Some(why) = identifier_conflict(&sf, fm) {
            blocked = Some(why.to_string());
        }
    }
    if blocked.is_none() {
        let ed = digits(exp);
        let raws: Vec<&str> = forms.iter().map(|f| f.raw.as_str()).collect();
        if !ed.is_empty() && !raws.iter().any(|f| digits(f) == ed) {
            blocked = Some("digits differ from every form of the entity".into());
        } else if ed.is_empty()
            && raws.iter().any(|f| !digits(f).is_empty())
            && !raws.iter().any(|f| digits(f).is_empty())
        {
            blocked = Some("entity name carries digits the expansion lacks".into());
        }
    }
    Ok(Some(Target {
        entity_id: eid,
        score: top.score,
        band: top.band.to_string(),
        blocked,
    }))
}

/// `_hint_target(e)`: the glossary entity a source row already is (score 1.0).
fn hint_target(e: &Ev) -> Option<Target> {
    e.src.as_ref()?.entity_hint.as_ref().map(|h| Target {
        entity_id: h.clone(),
        score: 1.0,
        band: "exact".into(),
        blocked: None,
    })
}

/// `target_for(e, expansion, st, store)`: for a person found in a source, the entity that person already is (never a fuzzy
/// neighbour); else `entity_target`.
pub fn target_for(e: &Ev, expansion: &str, idx: &Index, store: &dyn Store) -> Result<Option<Target>> {
    if e.src.as_ref().is_some_and(|s| s.person) {
        return Ok(hint_target(e));
    }
    entity_target(expansion, idx, store)
}

/// `_creation_clears`: would `firm` evidence (documents and cited authoritative sources, no advisory / weak source) create an
/// entity by itself?
pub fn creation_clears(
    firm: &[&Ev],
    meta_type: &dyn Fn(&str) -> Option<String>,
    cfg: &Cfg,
    consistency: f64,
    type_f: f64,
) -> bool {
    if firm.is_empty() {
        return false;
    }
    let docs: BTreeSet<&str> = firm.iter().map(|e| e.doc.as_str()).collect();
    let glossary = firm
        .iter()
        .any(|e| e.pattern == "glossary_table" || is_glossary_form(e.form.as_deref()));
    if !glossary && i64::try_from(docs.len()).unwrap_or(i64::MAX) < cfg.min_docs_new {
        return false;
    }
    let Some(best) = argmax(firm, |e| e.strength * fidelity_factor(e, meta_type)) else {
        return false;
    };
    let bonus = BONUS_CAP.min(BONUS_PER_DOC * f64::from(u32::try_from(docs.len() - 1).unwrap_or(u32::MAX)));
    let score =
        q((best.strength * fidelity_factor(best, meta_type) * consistency * type_f + bonus).clamp(0.0, 1.0));
    score >= cfg.new_threshold
}

/// `_brief(evs)`: at most 6 distinct `(doc, quote)` rows, strongest first.
#[must_use]
pub fn brief(evs: &[&Ev]) -> Vec<Value> {
    let mut sorted: Vec<&Ev> = evs.to_vec();
    sorted.sort_by_dyn(|a, b| b.strength.total_cmp(&a.strength));
    let mut seen: BTreeSet<(&str, &str)> = BTreeSet::new();
    let mut out = Vec::new();
    for e in sorted {
        if !seen.insert((e.doc.as_str(), e.quote.as_str())) {
            continue;
        }
        let quote: String = e.quote.chars().take(300).collect();
        let mut row = Map::new();
        row.insert("doc".into(), json!(e.doc));
        row.insert("quote".into(), json!(quote));
        row.insert("pattern".into(), json!(e.pattern));
        row.insert("strength".into(), json!(e.strength));
        row.insert("expansion".into(), json!(e.expansion));
        if let Some(s) = &e.src {
            row.insert("origin".into(), json!("source"));
            row.insert("source".into(), json!(s.source));
            row.insert("trust".into(), json!(s.trust));
            row.insert("url".into(), json!(s.url));
            row.insert("as_of".into(), json!(s.as_of));
            row.insert("unverified".into(), json!(s.unverified));
        }
        out.push(Value::Object(row));
        if out.len() >= 6 {
            break;
        }
    }
    out
}

fn brief_owned(evs: &[Ev]) -> Vec<Value> {
    brief(&evs.iter().collect::<Vec<_>>())
}

fn str_list_repr(items: &[String]) -> String {
    py_repr(&json!(items))
}

/// One outcome of the evidence of a group: the entity it points at, or a phrase nobody has bound yet.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Tag {
    Entity(String),
    Phrase(String),
}

struct Merged<'a> {
    tag: Tag,
    evs: Vec<&'a Ev>,
}

/// The facts of a group `evaluate_group` reads.
#[derive(Debug, Clone, Copy)]
pub struct GroupFacts<'a> {
    pub keys: &'a [String],
    /// `g["type_guess"]` (`unknown` when none).
    pub type_guess: &'a str,
    /// `g["head"]`: the name of a new entity when the evidence names no expansion.
    pub head: &'a str,
    /// `g["members"]`: the written surfaces of the group (ED-3 checks each against the registry).
    pub members: &'a [String],
}

/// ED-3 (ent-dupes): the first member of a group whose folded form (the matcher's `compact` key: case, spaces, hyphens and
/// stems folded) already IS a form of a registry entity other than `target`. Aliasing that member to `target`, or creating a new
/// entity from the group, would put two entities on one name (an acronym's spelled-out form that folds onto another entity's
/// package name, live 12-19): which of them it is, or whether they are one thing, is a review decision.
///
/// The rule is tks-registry's [`tks_registry::collisions::collisions_in`] (also read by `tks merge --dry-run` and `tks alias_guard
/// check`, E-1), over the matcher index's prebuilt forms; its first hit only ([`tks_registry::collisions::first_collision_in`], CL-1).
#[must_use]
pub fn member_names_other(idx: &Index, members: &[String], target: Option<&str>) -> Option<(String, String)> {
    let ents = idx.entities.iter().zip(&idx.forms).map(|(e, fs)| {
        (
            e.entity_id.as_str(),
            fs.iter().map(|fm| (fm.compact.as_str(), fm.raw.as_str())),
        )
    });
    let except: Vec<&str> = target.into_iter().collect();
    tks_registry::collisions::first_collision_in(ents, members, &except).map(|c| (c.form, c.entity_id))
}

/// `evaluate_group(store, st, g, evs, meta_of, cfg)`: decide what to do with ONE concept group given its evidence.
#[allow(clippy::too_many_lines)]
pub fn evaluate_group(
    store: &dyn Store,
    idx: &Index,
    g: &GroupFacts<'_>,
    evs: &[Ev],
    meta_type: &dyn Fn(&str) -> Option<String>,
    cfg: &Cfg,
) -> Result<Res> {
    let keys: BTreeSet<String> = g.keys.iter().cloned().collect();
    let mut res = Res {
        evidence: brief_owned(evs),
        ..Res::default()
    };
    // reverse evidence (the long form of an acronym) supports only an alias to the entity the acronym already names
    let mut usable: Vec<&Ev> = Vec::new();
    for e in evs {
        if e.reverse {
            let t = entity_target(e.exp().unwrap_or(""), idx, store)?;
            match t {
                Some(t) if t.blocked.is_none() && t.score >= LIKELY => {}
                _ => continue,
            }
        }
        usable.push(e);
    }
    if usable.is_empty() {
        res.status = "below".into();
        res.reason = "only reverse evidence and the acronym names no existing entity".into();
        return Ok(res);
    }
    // evidence from lookup sources: uncited / unverified answers never promote; disagreeing sources flag the group
    let (unver, evs): (Vec<&Ev>, Vec<&Ev>) = usable
        .iter()
        .copied()
        .partition(|e| e.is_source() && e.unverified());
    if !unver.is_empty() {
        res.unverified = Some(brief(&unver));
        if evs.is_empty() {
            let mut names: Vec<String> = unver.iter().map(|e| e.source_name().to_string()).collect();
            names.sort_dyn();
            names.dedup();
            let top = unver.iter().map(|e| e.strength).fold(f64::NEG_INFINITY, f64::max);
            res.status = "below".into();
            res.confidence = SOURCE_UNVERIFIED_CAP.min(top);
            res.evidence = brief(&unver);
            res.reason = format!(
                "source evidence from {} is unverified (no citation): capped at {}, never promoted",
                str_list_repr(&names),
                tks_core::pyval::py_float_repr(SOURCE_UNVERIFIED_CAP)
            );
            return Ok(res);
        }
    }
    let mut clash: Vec<String> = evs
        .iter()
        .filter_map(|e| e.src.as_ref().and_then(|s| s.source_conflict.clone()))
        .filter(|c| !c.is_empty())
        .collect();
    if !clash.is_empty() {
        clash.sort_dyn();
        clash.dedup();
        res.status = "contradicted".into();
        res.confidence = CONTRADICTED_CAP;
        res.evidence = brief(&evs);
        res.reason = format!("sources disagree: {}", clash.join("; "));
        return Ok(res);
    }
    res.evidence = brief(&evs);
    // --- contradictions among the evidence
    let mut outcomes: Vec<(Tag, Vec<&Ev>)> = Vec::new();
    for e in &evs {
        if let Some(exp) = e.exp() {
            let tgt = target_for(e, exp, idx, store)?;
            let ok = tgt.filter(|t| t.blocked.is_none()).map(|t| t.entity_id);
            let tag = match ok {
                Some(id) => Tag::Entity(id),
                None => Tag::Phrase(nkey(exp)),
            };
            if let Some(slot) = outcomes.iter_mut().find(|(t, _)| *t == tag) {
                slot.1.push(e);
            } else {
                outcomes.push((tag, vec![e]));
            }
        }
    }
    // merge phrase outcomes that are variants of each other
    let mut merged: Vec<Merged<'_>> = Vec::new();
    for (tag, es) in outcomes {
        let mut joined = false;
        if matches!(tag, Tag::Phrase(_)) {
            for m in &mut merged {
                if matches!(m.tag, Tag::Phrase(_)) {
                    let a = es[0].exp().unwrap_or("");
                    let b = m.evs[0].exp().unwrap_or("");
                    if expansions_equivalent(a, b) || pair_score(a, b, false).0 >= LIKELY {
                        m.evs.extend(es.iter().copied());
                        joined = true;
                        break;
                    }
                }
            }
        }
        if !joined {
            merged.push(Merged { tag, evs: es });
        }
    }
    let kinds: BTreeSet<&str> = evs
        .iter()
        .filter_map(|e| e.kind())
        .filter(|k| *k != "Concept")
        .collect();
    if merged.len() > 1 || kinds.len() > 1 {
        let bits: Vec<String> = if merged.len() > 1 {
            merged
                .iter()
                .map(|m| {
                    format!(
                        "{} [{}]",
                        py_repr_str(m.evs[0].expansion.as_deref().unwrap_or("")),
                        m.evs[0].doc
                    )
                })
                .collect()
        } else {
            kinds.iter().map(|k| format!("kind {k}")).collect()
        };
        res.status = "contradicted".into();
        res.confidence = CONTRADICTED_CAP.min(0.0 + 0.5);
        res.reason = format!("conflicting definitions: {}", bits.join(" vs "));
        return Ok(res);
    }
    // --- choose the claim
    let exp_evs: Vec<&Ev> = evs.iter().copied().filter(|e| e.exp().is_some()).collect();
    let (agreeing, tgt, expansion): (Vec<&Ev>, Option<Target>, Option<String>) = if exp_evs.is_empty() {
        (evs.clone(), None, None)
    } else {
        let claim = &merged[0];
        let agreeing = claim.evs.clone();
        let strongest = argmax(&agreeing, |e| e.strength);
        let expansion = strongest.and_then(|e| e.expansion.clone()).unwrap_or_default();
        let src_best = agreeing
            .iter()
            .find(|e| e.is_source() && e.expansion.as_deref() == Some(expansion.as_str()));
        let tgt = match src_best {
            Some(sb) => target_for(sb, &expansion, idx, store)?,
            None => entity_target(&expansion, idx, store)?,
        };
        if let Some(t) = &tgt
            && let Some(b) = &t.blocked
        {
            res.status = "blocked".into();
            res.reason = format!("identifier mismatch with {}: {b}", t.entity_id);
            return Ok(res);
        }
        // identifier-like term vs expansion differing by digits/segments
        if let Some(best) = strongest {
            let why = identifier_conflict(&make_form(&best.term), &make_form(&expansion));
            if let Some(why) = why
                && (!digits(&best.term).is_empty() || !digits(&expansion).is_empty())
            {
                res.status = "blocked".into();
                res.reason = format!("term and expansion differ as identifiers: {why}");
                return Ok(res);
            }
        }
        (agreeing, tgt, Some(expansion))
    };
    let docs: BTreeSet<&str> = agreeing.iter().map(|e| e.doc.as_str()).collect();
    let n_docs = i64::try_from(docs.len()).unwrap_or(i64::MAX);
    let best = argmax(&agreeing, |e| e.strength * fidelity_factor(e, meta_type))
        .ok_or_else(|| internal("evaluate_group: no agreeing evidence"))?;
    let glossary = agreeing
        .iter()
        .any(|e| e.pattern == "glossary_table" || is_glossary_form(e.form.as_deref()));
    let consistency = if agreeing.iter().any(|e| e.consistent == Some(false)) {
        INCONSISTENT
    } else {
        1.0
    };
    let bonus = BONUS_CAP
        .min(BONUS_PER_DOC * f64::from(u32::try_from(docs.len().saturating_sub(1)).unwrap_or(u32::MAX)));
    let tg: Option<&str> = match g.type_guess {
        "" | "unknown" => None,
        t => Some(t),
    };
    let (action, eid, etype, match_f, threshold, name): (
        &str,
        Option<String>,
        String,
        f64,
        f64,
        Option<String>,
    );
    if let Some(t) = &tgt {
        action = "alias";
        eid = Some(t.entity_id.clone());
        etype = crate::run::idx_entity(store, idx, &t.entity_id)?.1;
        match_f = MATCH_BASE + MATCH_WEIGHT * t.score;
        threshold = cfg.alias_threshold;
        name = None;
    } else {
        action = "new";
        eid = None;
        let kinds_ev: Vec<&str> = agreeing.iter().filter_map(|e| e.kind()).collect();
        etype = most_frequent(&kinds_ev)
            .or_else(|| canon_type(tg))
            .unwrap_or_else(|| "Concept".to_string());
        match_f = 1.0;
        threshold = cfg.new_threshold;
        name = Some(
            expansion
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| g.head.to_string()),
        );
    }
    let type_f = if tg.is_some_and(|t| canon_type(Some(t)).is_some_and(|c| c != etype)) {
        TYPE_MISMATCH
    } else {
        1.0
    };
    let product = best.strength * fidelity_factor(best, meta_type) * consistency * match_f * type_f + bonus;
    let conf = q(product.clamp(0.0, 1.0));
    let mut rule = Map::new();
    rule.insert("pattern".into(), json!(best.pattern));
    rule.insert("strength".into(), json!(best.strength));
    rule.insert("fidelity".into(), json!(fidelity_factor(best, meta_type)));
    rule.insert("consistency".into(), json!(consistency));
    rule.insert("match_factor".into(), json!(q(match_f)));
    rule.insert("type_factor".into(), json!(type_f));
    rule.insert("bonus".into(), json!(q(bonus)));
    rule.insert("docs".into(), json!(n_docs));
    rule.insert("threshold".into(), json!(threshold));
    rule.insert("route".into(), json!(action));
    rule.insert("match_score".into(), json!(tgt.as_ref().map(|t| t.score)));
    res.confidence = conf;
    res.action = Some(action.to_string());
    res.entity_id = eid;
    res.etype = Some(etype.clone());
    res.name = name;
    res.expansion.clone_from(&expansion);
    res.rule = rule;
    res.evidence = brief(&agreeing);
    let srcs: Vec<&Ev> = agreeing.iter().copied().filter(|e| e.is_source()).collect();
    if !srcs.is_empty() {
        let top_src = argmax(&srcs, |e| e.strength * fidelity_factor(e, meta_type));
        let mut names: Vec<String> = srcs.iter().map(|e| e.source_name().to_string()).collect();
        names.sort_dyn();
        names.dedup();
        res.rule.insert("sources".into(), json!(names));
        res.sources = Some(names);
        res.external = top_src
            .and_then(|t| t.src.as_ref())
            .and_then(|s| s.ext_ref.clone())
            .filter(tks_core::pyval::truthy)
            .into_iter()
            .collect();
        res.slug = top_src
            .and_then(|t| t.src.as_ref())
            .filter(|s| s.person)
            .and_then(|s| s.ext_id.clone());
    }
    let conflicts = usage_conflicts(store, &keys, &etype)?;
    if !conflicts.is_empty() {
        let mut set: Vec<String> = conflicts
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        set.truncate(2);
        res.status = "blocked".into();
        res.reason = format!("type conflict with staged facts: {}", set.join("; "));
        return Ok(res);
    }
    if action == "new" {
        let soft: Vec<&Ev> = agreeing
            .iter()
            .copied()
            .filter(|e| e.is_source() && e.trust() != "authoritative")
            .collect();
        if !soft.is_empty() {
            let firm: Vec<&Ev> = agreeing
                .iter()
                .copied()
                .filter(|e| !(e.is_source() && e.trust() != "authoritative"))
                .collect();
            if !creation_clears(&firm, meta_type, cfg, consistency, type_f) && conf >= threshold {
                let names: Vec<String> = soft
                    .iter()
                    .map(|e| e.source_name().to_string())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                let trusts: Vec<String> = soft
                    .iter()
                    .map(|e| e.trust().to_string())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                res.status = "held".into();
                res.held = Some(HELD_REASON.to_string());
                res.reason = format!(
                    "{HELD_REASON}: {} source evidence ({}) cannot create an entity on its own; a creation needs a human answer, \
                     cited authoritative source evidence, or {} agreeing documents / a glossary table",
                    trusts.join("/"),
                    names.join(", "),
                    cfg.min_docs_new
                );
                res.held_sources = names;
                res.held_trust = trusts;
                res.rule.insert("held".into(), json!(HELD_REASON));
                return Ok(res);
            }
        }
    }
    if action == "new" && !glossary && n_docs < cfg.min_docs_new {
        res.status = "below".into();
        res.reason = format!(
            "new entity needs >= {} agreeing documents or a glossary table (has {n_docs})",
            cfg.min_docs_new
        );
        return Ok(res);
    }
    if conf < threshold {
        res.status = "below".into();
        res.reason = format!("confidence {} < {}", fmt2(conf), fmt2(threshold));
        return Ok(res);
    }
    // ED-3: only a group that would promote is stopped; a group below the threshold, held or blocked keeps its own status
    if let Some((m, other)) = member_names_other(idx, g.members, res.entity_id.as_deref()) {
        res.status = "contradicted".into();
        res.confidence = CONTRADICTED_CAP.min(conf);
        res.reason = format!(
            "member {} already names {} by its folded form; {} would put a second entity on that name (one thing or two is a review decision)",
            py_repr_str(&m),
            other,
            res.entity_id
                .as_deref()
                .map_or_else(|| "a new entity".to_string(), |t| format!("an alias to {t}"))
        );
        res.rule.insert("names_other".into(), json!([m, other]));
        return Ok(res);
    }
    res.status = "promote".into();
    res.reason = format!("{} in {n_docs} doc(s)", best.pattern);
    res.definition = best.definition.clone().filter(|d| !d.is_empty()).or_else(|| {
        expansion
            .as_ref()
            .filter(|x| !x.is_empty())
            .map(|x| format!("short for {x}"))
    });
    if best.src.as_ref().is_some_and(|s| s.person) {
        res.definition = None; // a person's record is not a definition
    }
    Ok(res)
}

/// `C.pair_score(a, b)[0]` (no person flag).
#[must_use]
pub fn pair_score_of(a: &str, b: &str) -> f64 {
    pair_score(a, b, false).0
}
