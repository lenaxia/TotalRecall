//! `documents.diff` and revision passages (`tks/docdiff.py`), and the revision page of `entities.get` with `doc` (`history.revision_page`).

use crate::rows::{doc_rows, quote_of, rows_at_revision};
use crate::util::{Obj, bad, check_date, js, s, t, truthy};
use crate::views::{name, resolve, topic};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::sync::LazyLock;
use tks_candidates::difflib::{Tag, opcodes, ratio};
use tks_core::SortDyn;
use tks_core::{Error, ErrorCode};
use tks_dates::items::py::{chars, constant, join_ws, re_escape, rx, strip};
use tks_dates::pyre::Regex;
use tks_engine::read::Retriever;
use tks_engine::revisions::{anchor_of, doc_row, revision_text};
use tks_store::{Row, Store};
use tks_textnorm::{casefold, loose_key};

pub const SECTION_MATCH: f64 = 0.5;
pub const MAX_LINES: usize = 20;
pub const MAX_ROWS: usize = 50;
pub const QUOTE_CHARS: usize = 300;
pub const PASSAGE_CHARS: usize = 400;

type R<T> = Result<T, Error>;

static MD: LazyLock<Regex> = LazyLock::new(|| constant(r"^\s{0,3}(#{1,6})\s+(.+?)\s*#*\s*$", false));
static SETEXT: LazyLock<Regex> = LazyLock::new(|| constant(r"^\s*(=+|-{3,})\s*$", false));
static COLON: LazyLock<Regex> = LazyLock::new(|| constant(r"^\s*([A-Z][^|:]{1,60}):\s*$", false));
static LEAD_NUM: LazyLock<Regex> = LazyLock::new(|| constant(r"^[\d.\s)]+", false));

/// One section of a text.
#[derive(Debug, Clone)]
pub struct Section {
    pub heading: String,
    pub key: String,
    pub lines: Vec<String>,
}

/// `_key(heading)`: casefolded, leading numbering dropped, runs of non-word characters one space.
fn key_of(heading: &str) -> String {
    let h = chars(&casefold(heading));
    let start = LEAD_NUM.match_start(&h).map_or(0, |m| m.end());
    let mut out = String::new();
    let mut gap = false;
    for &c in &h[start..] {
        if tks_dates::pyre::is_word(c) {
            if gap {
                out.push(' ');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    if gap && !out.is_empty() {
        out.push(' ');
    }
    strip(&out).to_string()
}

/// `sections(text)`: `[{heading, key, lines}]` in document order.
#[must_use]
pub fn sections(text: &str) -> Vec<Section> {
    let norm = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = norm.split('\n').collect();
    let mut out = vec![Section {
        heading: "(top)".into(),
        key: String::new(),
        lines: Vec::new(),
    }];
    let mut i = 0;
    while i < lines.len() {
        let ln = lines[i];
        let lc = chars(ln);
        let nxt = lines.get(i + 1).copied().unwrap_or("");
        if let Some(m) = MD.match_start(&lc) {
            let h = strip(&m.text(&lc, 2).unwrap_or_default()).to_string();
            out.push(Section {
                key: key_of(&h),
                heading: h,
                lines: Vec::new(),
            });
        } else if !strip(ln).is_empty()
            && SETEXT.match_start(&chars(nxt)).is_some()
            && !ln.trim_start_matches(tks_textnorm::is_py_space).starts_with('|')
        {
            out.push(Section {
                heading: strip(ln).to_string(),
                key: key_of(ln),
                lines: Vec::new(),
            });
            i += 1;
        } else if COLON.match_start(&lc).is_some() && !strip(nxt).is_empty() {
            let h = strip(ln).trim_end_matches(':').to_string();
            out.push(Section {
                key: key_of(&h),
                heading: h,
                lines: Vec::new(),
            });
        } else if let Some(last) = out.last_mut() {
            last.lines.push(ln.to_string());
        }
        i += 1;
    }
    for s in &mut out {
        while s.lines.last().is_some_and(|l| strip(l).is_empty()) {
            s.lines.pop();
        }
        while s.lines.first().is_some_and(|l| strip(l).is_empty()) {
            s.lines.remove(0);
        }
    }
    let mut seen: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for s in &mut out {
        let n = seen.entry(s.key.clone()).or_insert(0);
        *n += 1;
        if *n > 1 {
            s.key = format!("{}#{n}", s.key);
        }
    }
    out.into_iter()
        .filter(|s| !s.lines.is_empty() || s.heading != "(top)")
        .collect()
}

fn body(s: &Section) -> String {
    s.lines.join("\n")
}

/// `_pair(old, new)`: `[(old, new)]` in the new document's order, removed sections after.
fn pair(old: &[Section], new: &[Section]) -> Vec<(Option<usize>, Option<usize>)> {
    let mut used: BTreeSet<usize> = BTreeSet::new();
    let mut pairs: Vec<(Option<usize>, Option<usize>)> = Vec::new();
    let mut pending: Vec<usize> = Vec::new();
    for (j, s) in new.iter().enumerate() {
        // `by_key` keeps the LAST old section of a key (dict assignment); keys are unique after the `#n` suffix
        let o = old.iter().rposition(|x| x.key == s.key);
        match o {
            Some(k) if !used.contains(&k) => {
                used.insert(k);
                pairs.push((Some(k), Some(j)));
            }
            _ => {
                pairs.push((None, Some(j)));
                pending.push(pairs.len() - 1);
            }
        }
    }
    let mut rest: Vec<usize> = (0..old.len()).filter(|k| !used.contains(k)).collect();
    for idx in pending {
        let sj = pairs[idx].1.unwrap_or(0);
        let nb: Vec<char> = body(&new[sj]).chars().collect();
        let mut best: Option<usize> = None;
        let mut br = SECTION_MATCH;
        for &o in &rest {
            let ob: Vec<char> = body(&old[o]).chars().collect();
            let r = ratio(&ob, &nb);
            if r >= br {
                best = Some(o);
                br = r;
            }
        }
        if let Some(b) = best {
            rest.retain(|x| *x != b);
            pairs[idx].0 = Some(b);
        }
    }
    pairs.extend(rest.into_iter().map(|o| (Some(o), None)));
    pairs
}

/// `_cut(s, n)`: whitespace collapsed, at most `n` characters (`...` at the cut).
#[must_use]
pub fn cut(x: &str, n: usize) -> String {
    let x = join_ws(x);
    if x.chars().count() <= n {
        x
    } else {
        format!("{}...", x.chars().take(n - 3).collect::<String>())
    }
}

fn rfind_space(t: &[char], end: usize) -> Option<usize> {
    t[..end.min(t.len())].iter().rposition(|c| *c == ' ')
}

fn find_space(t: &[char], from: usize) -> Option<usize> {
    if from >= t.len() {
        return None;
    }
    t[from..].iter().position(|c| *c == ' ').map(|p| p + from)
}

/// `_focus(old, new)`: a changed line pair; long lines are cut to the part that differs.
#[allow(clippy::many_single_char_names)] // the reference's names
fn focus(old: &str, new: &str) -> Obj {
    let (o, n) = (join_ws(old), join_ws(new));
    let (oc, nc) = (chars(&o), chars(&n));
    let mut out = Obj::new();
    if oc.len() <= QUOTE_CHARS && nc.len() <= QUOTE_CHARS {
        out.insert("old".into(), json!(o));
        out.insert("new".into(), json!(n));
        return out;
    }
    let mn = oc.len().min(nc.len());
    let mut p = 0;
    while p < mn && oc[p] == nc[p] {
        p += 1;
    }
    let mut q = 0;
    while q < mn - p && oc[oc.len() - 1 - q] == nc[nc.len() - 1 - q] {
        q += 1;
    }
    let a0 = p.saturating_sub(80);
    // `o.rfind(" ", 0, a0) + 1 if a0 else 0`
    let a0 = if a0 > 0 {
        rfind_space(&oc, a0).map_or(0, |x| x + 1)
    } else {
        0
    };
    let crop = |t: &[char]| -> String {
        let len = t.len();
        let end = len.saturating_sub(q).saturating_add(80).max(a0 + 120).min(len);
        // `t.find(" ", end) if t.find(" ", end) > 0 else len(t)`
        let end = match find_space(t, end) {
            Some(x) if x > 0 => x,
            _ => len,
        };
        let mid: String = t[a0.min(end)..end].iter().take(QUOTE_CHARS).collect();
        format!(
            "{}{mid}{}",
            if a0 > 0 { "..." } else { "" },
            if end < len { "..." } else { "" }
        )
    };
    out.insert("old".into(), json!(crop(&oc)));
    out.insert("new".into(), json!(crop(&nc)));
    out
}

struct LineDiff {
    changed: Vec<Value>,
    added: Vec<Value>,
    removed: Vec<Value>,
}

fn line_diff(a: &[String], b: &[String]) -> LineDiff {
    let a: Vec<&String> = a.iter().filter(|x| !strip(x).is_empty()).collect();
    let b: Vec<&String> = b.iter().filter(|x| !strip(x).is_empty()).collect();
    let an: Vec<String> = a.iter().map(|x| join_ws(x)).collect();
    let bn: Vec<String> = b.iter().map(|x| join_ws(x)).collect();
    let mut d = LineDiff {
        changed: Vec::new(),
        added: Vec::new(),
        removed: Vec::new(),
    };
    for (tag, i1, i2, j1, j2) in opcodes(&an, &bn) {
        match tag {
            Tag::Equal => {}
            Tag::Replace => {
                let n = (i2 - i1).min(j2 - j1);
                for k in 0..n {
                    d.changed.push(Value::Object(focus(a[i1 + k], b[j1 + k])));
                }
                d.removed
                    .extend(a[i1 + n..i2].iter().map(|x| json!(cut(x, QUOTE_CHARS))));
                d.added
                    .extend(b[j1 + n..j2].iter().map(|x| json!(cut(x, QUOTE_CHARS))));
            }
            Tag::Delete => d
                .removed
                .extend(a[i1..i2].iter().map(|x| json!(cut(x, QUOTE_CHARS)))),
            Tag::Insert => d
                .added
                .extend(b[j1..j2].iter().map(|x| json!(cut(x, QUOTE_CHARS)))),
        }
    }
    d
}

fn norm_lines(s: &Section) -> Vec<String> {
    s.lines
        .iter()
        .filter(|x| !strip(x).is_empty())
        .map(|x| join_ws(x))
        .collect()
}

/// `text_diff(old, new, max_sections, offset)`.
#[must_use]
pub fn text_diff(old_text: &str, new_text: &str, max_sections: usize, offset: usize) -> Value {
    let (os, ns) = (sections(old_text), sections(new_text));
    let mut out: Vec<Value> = Vec::new();
    let (mut c_changed, mut c_added, mut c_removed, mut c_unchanged) = (0, 0, 0, 0);
    for (o, n) in pair(&os, &ns) {
        let mut entry = Obj::new();
        match (o, n) {
            (Some(o), Some(n)) => {
                let (o, n) = (&os[o], &ns[n]);
                if norm_lines(o) == norm_lines(n) && o.heading == n.heading {
                    c_unchanged += 1;
                    continue;
                }
                let d = line_diff(&o.lines, &n.lines);
                entry.insert("status".into(), json!("changed"));
                entry.insert("heading".into(), json!(n.heading));
                if o.heading != n.heading {
                    entry.insert("old_heading".into(), json!(o.heading));
                }
                let n_lines = d.changed.len() + d.added.len() + d.removed.len();
                let mut budget = MAX_LINES;
                for (k, v) in [("changed", d.changed), ("removed", d.removed), ("added", d.added)] {
                    let take: Vec<Value> = v.into_iter().take(budget).collect();
                    budget = budget.saturating_sub(take.len());
                    entry.insert(k.into(), Value::Array(take));
                }
                if n_lines > MAX_LINES {
                    entry.insert("lines_truncated".into(), json!(n_lines - MAX_LINES));
                }
                c_changed += 1;
            }
            (None, Some(n)) => {
                let n = &ns[n];
                entry.insert("status".into(), json!("added"));
                entry.insert("heading".into(), json!(n.heading));
                entry.insert(
                    "added".into(),
                    Value::Array(
                        n.lines
                            .iter()
                            .filter(|x| !strip(x).is_empty())
                            .take(MAX_LINES)
                            .map(|x| json!(cut(x, QUOTE_CHARS)))
                            .collect(),
                    ),
                );
                c_added += 1;
            }
            (Some(o), None) => {
                let o = &os[o];
                entry.insert("status".into(), json!("removed"));
                entry.insert("heading".into(), json!(o.heading));
                entry.insert(
                    "removed".into(),
                    Value::Array(
                        o.lines
                            .iter()
                            .filter(|x| !strip(x).is_empty())
                            .take(MAX_LINES)
                            .map(|x| json!(cut(x, QUOTE_CHARS)))
                            .collect(),
                    ),
                );
                c_removed += 1;
            }
            (None, None) => continue,
        }
        out.push(Value::Object(entry));
    }
    let total = out.len();
    let page: Vec<Value> = out.into_iter().skip(offset).take(max_sections).collect();
    let n = page.len();
    json!({"sections": page, "counts": {"changed": c_changed, "added": c_added, "removed": c_removed, "unchanged": c_unchanged},
           "total": total, "offset": offset, "truncated": offset + n < total})
}

// ---------------------------------------------------------------------------------------------------------------------------
// rows added / withdrawn / changed
// ---------------------------------------------------------------------------------------------------------------------------

/// `_row_out(kind, r)`.
#[must_use]
pub fn row_out(kind: &str, r: &Row) -> Obj {
    let q = quote_of(
        if kind == "commitment" {
            "commitment"
        } else {
            "fact"
        },
        r,
    );
    let mut out = Obj::new();
    let g = |k: &str| r.get(k).cloned().unwrap_or(Value::Null);
    if kind == "commitment" {
        out.insert("kind".into(), json!("record"));
        out.insert("id".into(), g("rec_id"));
        out.insert("record_kind".into(), g("kind"));
        out.insert("text".into(), g("text"));
        out.insert("status".into(), g("status"));
        out.insert("due".into(), g("due"));
        out.insert(
            "owner".into(),
            js(t(r, "owner_entity_id").or_else(|| s(r, "owner_surface"))),
        );
    } else {
        out.insert(
            "kind".into(),
            json!(if kind == "fact" { "fact" } else { "staged" }),
        );
        out.insert("id".into(), g("fact_id"));
        out.insert(
            "subject".into(),
            js(t(r, "subject_entity_id").or_else(|| s(r, "subject"))),
        );
        out.insert("predicate".into(), g("predicate"));
        out.insert(
            "object".into(),
            js(t(r, "object_entity_id").or_else(|| s(r, "object"))),
        );
    }
    out.insert(
        "quote".into(),
        json!(cut(q.as_deref().unwrap_or(""), QUOTE_CHARS)),
    );
    out.insert("revision".into(), r.get("_revision").cloned().unwrap_or(json!(1)));
    out
}

type Slot = (String, Option<String>, Option<String>);

fn slot_of(kind: &str, r: &Row) -> (Slot, Option<BTreeSet<String>>) {
    if kind == "commitment" {
        let subj = t(r, "subject_entity_id")
            .map_or_else(|| casefold(s(r, "subject_surface").unwrap_or("")), str::to_string);
        return (
            ("record".into(), s(r, "kind").map(str::to_string), Some(subj)),
            Some(topic(s(r, "text"))),
        );
    }
    (
        (
            "fact".into(),
            Some(
                t(r, "subject_entity_id")
                    .or_else(|| s(r, "subject"))
                    .unwrap_or("")
                    .to_string(),
            ),
            s(r, "predicate").map(str::to_string),
        ),
        None,
    )
}

/// `str(ident)` of the reference: the repr of a tuple of strings / None.
fn ident_repr(parts: &[Option<String>]) -> String {
    let items: Vec<String> = parts
        .iter()
        .map(|p| {
            p.as_deref()
                .map_or_else(|| "None".to_string(), tks_core::pyval::py_repr_str)
        })
        .collect();
    format!("({})", items.join(", "))
}

fn ident(kind: &str, r: &Row) -> Vec<Option<String>> {
    let o = |k: &str| s(r, k).map(str::to_string);
    if kind == "commitment" {
        vec![Some(kind.into()), o("kind"), o("text"), o("quote")]
    } else {
        vec![Some(kind.into()), o("claim_key"), quote_of(kind, r)]
    }
}

/// The fields of a row output that say what it states (not which row it is).
fn stated(o: &Obj) -> Vec<Value> {
    [
        "kind",
        "record_kind",
        "status",
        "due",
        "owner",
        "subject",
        "predicate",
        "object",
    ]
    .iter()
    .map(|k| o.get(*k).cloned().unwrap_or(Value::Null))
    .collect()
}

/// RX-4: the comparison key of a quote (`loose_key`), `None` when too short to say where it comes from.
fn quote_key(kind: &str, r: &Row) -> Option<String> {
    let k = loose_key(
        &quote_of(
            if kind == "commitment" {
                "commitment"
            } else {
                "fact"
            },
            r,
        )
        .unwrap_or_default(),
        false,
    );
    (k.chars().count() >= REEXTRACT_MIN_CHARS).then_some(k)
}

/// A quote shorter than this (as a `loose_key`) is not placed in a text.
const REEXTRACT_MIN_CHARS: usize = 16;

/// `row_diff(store, doc_id, from_rev, to_rev)`. RX-4: rows are matched to the other revision by what they quote, so a row
/// extracted again from text that did not change is `unchanged`, not `added` (or `withdrawn`): a new row whose quote was already in
/// the older text pairs with the older row of the same quote (`changed` when what it states differs, else `unchanged`), or is
/// `unchanged` when the older extraction had no such row; an older row whose quote is still in the newer text is never
/// `withdrawn`. Only the rest is paired by slot as before.
pub fn row_diff(store: &dyn Store, doc_id: &str, from_rev: i64, to_rev: i64) -> R<Value> {
    let (a, b) = (
        rows_at_revision(store, doc_id, from_rev)?,
        rows_at_revision(store, doc_id, to_rev)?,
    );
    let old_text = revision_text(store, doc_id, from_rev)?.unwrap_or_default();
    let new_text = revision_text(store, doc_id, to_rev)?.unwrap_or_default();
    let collect = |x: &crate::rows::RevRows| -> Vec<(&'static str, Row)> {
        let mut v: Vec<(&'static str, Row)> = Vec::new();
        for (k, rs) in x.kinds() {
            for (_, r) in rs {
                v.push((k, r.clone()));
            }
        }
        v
    };
    Ok(diff_rows(&collect(&a), &collect(&b), &old_text, &new_text))
}

/// The row part of [`row_diff`] on rows already read: `(kind, row)` of the older and of the newer revision, and both texts.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn diff_rows(
    a: &[(&'static str, Row)],
    b: &[(&'static str, Row)],
    old_text: &str,
    new_text: &str,
) -> Value {
    let old_text = loose_key(old_text, false);
    let new_text = loose_key(new_text, false);
    let in_text = |text: &str, kind: &str, r: &Row| {
        quote_key(kind, r).is_some_and(|k| !text.is_empty() && text.contains(k.as_str()))
    };
    let collect = |x: &[(&'static str, Row)]| -> Vec<(Vec<Option<String>>, &'static str, Row)> {
        let mut v: Vec<(Vec<Option<String>>, &'static str, Row)> = Vec::new();
        for (k, r) in x {
            let id = ident(k, r);
            if let Some(slot) = v.iter_mut().find(|(i, _, _)| *i == id) {
                slot.1 = k;
                slot.2.clone_from(r);
            } else {
                v.push((id, k, r.clone()));
            }
        }
        v
    };
    let (ia, ib) = (collect(a), collect(b));
    let ka: BTreeSet<&Vec<Option<String>>> = ia.iter().map(|x| &x.0).collect();
    let kb: BTreeSet<&Vec<Option<String>>> = ib.iter().map(|x| &x.0).collect();
    let mut gone: Vec<&(Vec<Option<String>>, &'static str, Row)> =
        ia.iter().filter(|x| !kb.contains(&x.0)).collect();
    let mut new: Vec<&(Vec<Option<String>>, &'static str, Row)> =
        ib.iter().filter(|x| !ka.contains(&x.0)).collect();
    gone.sort_by_cached_key_dyn(|x| ident_repr(&x.0));
    new.sort_by_cached_key_dyn(|x| ident_repr(&x.0));
    let mut changed: Vec<Value> = Vec::new();
    let mut paired_old: BTreeSet<String> = BTreeSet::new();
    let mut used: BTreeSet<usize> = BTreeSet::new();
    // RX-4: the same row in both revisions whose statement changed (a status, a due, an owner)
    for (id, k, r) in &ib {
        if let Some((_, k1, r1)) = ia.iter().find(|(i, _, _)| i == id) {
            let (o, n) = (row_out(k1, r1), row_out(k, r));
            if stated(&o) != stated(&n) {
                changed.push(json!({"old": o, "new": n}));
            }
        }
    }
    // RX-4: a new row on text the older revision already had
    let fid_of = |k: &str, r: &Row| tks_core::pyval::py_str(&row_out(k, r)["id"]);
    for (j, (_, k2, r2)) in new.iter().enumerate() {
        if !in_text(&old_text, k2, r2) {
            continue;
        }
        used.insert(j);
        let qk = quote_key(k2, r2);
        let n_out = row_out(k2, r2);
        let twin = ia.iter().find(|(_, k1, r1)| {
            (*k1 == "commitment") == (*k2 == "commitment")
                && !paired_old.contains(&fid_of(k1, r1))
                && quote_key(k1, r1)
                    .zip(qk.as_ref())
                    .is_some_and(|(a, b)| a.contains(b.as_str()) || b.contains(a.as_str()))
                && row_out(k1, r1).get("record_kind") == n_out.get("record_kind")
        });
        match twin {
            Some((_, k1, r1)) if stated(&row_out(k1, r1)) != stated(&n_out) => {
                let o = row_out(k1, r1);
                paired_old.insert(tks_core::pyval::py_str(&o["id"]));
                changed.push(json!({"old": o, "new": n_out}));
            }
            // the same statement again: unchanged (the row is not reported)
            Some((_, k1, r1)) => {
                paired_old.insert(fid_of(k1, r1));
            }
            None => {}
        }
    }
    // an older row whose quote is still in the newer text was not removed by the document
    let still: BTreeSet<String> = gone
        .iter()
        .filter(|(_, k, r)| !paired_old.contains(&fid_of(k, r)) && in_text(&new_text, k, r))
        .map(|(_, k, r)| fid_of(k, r))
        .collect();
    paired_old.extend(still.iter().cloned());
    for (_, k, r) in &gone {
        if paired_old.contains(&fid_of(k, r)) {
            continue;
        }
        let (sk, tp) = slot_of(k, r);
        let mut best = None;
        for (j, (_, k2, r2)) in new.iter().enumerate() {
            if used.contains(&j) {
                continue;
            }
            let (sk2, tp2) = slot_of(k2, r2);
            if sk != sk2 {
                continue;
            }
            if *k == "commitment" {
                let (t1, t2) = (tp.clone().unwrap_or_default(), tp2.unwrap_or_default());
                #[allow(clippy::cast_precision_loss)]
                let ov = t1.intersection(&t2).count() as f64 / t1.len().min(t2.len()).max(1) as f64;
                if ov < 0.5 {
                    continue;
                }
            } else if tks_ontology::predicate(s(r, "predicate").unwrap_or(""))
                .is_some_and(|p| p.cardinality == tks_ontology::Cardinality::Multi)
                && r.get("object") == r2.get("object")
            {
                continue;
            }
            best = Some(j);
            break;
        }
        if let Some(j) = best {
            used.insert(j);
            let o = row_out(k, r);
            paired_old.insert(tks_core::pyval::py_str(&o["id"]));
            changed.push(json!({"old": o, "new": row_out(new[j].1, &new[j].2)}));
        }
    }
    let added: Vec<Value> = new
        .iter()
        .enumerate()
        .filter(|(j, _)| !used.contains(j))
        .map(|(_, x)| Value::Object(row_out(x.1, &x.2)))
        .collect();
    let withdrawn: Vec<Value> = gone
        .iter()
        .filter(|x| !paired_old.contains(t(&x.2, "rec_id").or_else(|| t(&x.2, "fact_id")).unwrap_or("None")))
        .map(|x| Value::Object(row_out(x.1, &x.2)))
        .collect();
    let (nc, na, nw) = (changed.len(), added.len(), withdrawn.len());
    json!({"changed": changed.into_iter().take(MAX_ROWS).collect::<Vec<_>>(), "added": added.into_iter().take(MAX_ROWS).collect::<Vec<_>>(),
          "withdrawn": withdrawn.into_iter().take(MAX_ROWS).collect::<Vec<_>>(),
          "counts": {"changed": nc, "added": na, "withdrawn": nw}, "truncated": nc.max(na).max(nw) > MAX_ROWS})
}

fn int_arg(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) if !n.is_f64() => n.as_i64(),
        _ => None,
    }
}

/// `documents.diff` (`documents_diff(store, doc_id, from_rev, to_rev, include_rows, max_sections, offset)`).
pub fn documents_diff(rt: &Retriever<'_>, kw: &Map<String, Value>) -> R<Value> {
    let store = rt.store;
    let arg = |k: &str| kw.get(k).cloned().unwrap_or(Value::Null);
    let doc_id = match arg("doc_id") {
        Value::String(x) => x,
        v => tks_core::pyval::py_str(&v),
    };
    let Some(row) = doc_row(store, &doc_id)? else {
        let mut e = Error::new(ErrorCode::NotFound, format!("no document {doc_id}"));
        e.details = Some(json!({"doc_id": doc_id}));
        return Err(e);
    };
    let cur = crate::util::i(&row, "current_revision").unwrap_or(1);
    let to = if arg("to_rev").is_null() {
        json!(cur)
    } else {
        arg("to_rev")
    };
    let from = if arg("from_rev").is_null() {
        match int_arg(&to) {
            Some(x) if x > 1 => json!(x - 1),
            Some(_) => json!(1),
            None => {
                return Err(bad(format!("to_rev must be 1..{cur}"), "to_rev"));
            }
        }
    } else {
        arg("from_rev")
    };
    let mut revs = [0i64; 2];
    for (k, (nm, v)) in [("from_rev", &from), ("to_rev", &to)].into_iter().enumerate() {
        match int_arg(v).filter(|x| (1..=cur).contains(x)) {
            Some(x) => revs[k] = x,
            None => return Err(bad(format!("{nm} must be 1..{cur}"), nm)),
        }
    }
    let ms = match arg("max_sections") {
        Value::Null => 40,
        v => int_arg(&v).ok_or_else(|| bad("max_sections must be 1..200", "max_sections"))?,
    };
    if !(1..=200).contains(&ms) {
        return Err(bad("max_sections must be 1..200", "max_sections"));
    }
    let off = match arg("offset") {
        Value::Null => 0,
        v => int_arg(&v).ok_or_else(|| bad("offset must be >= 0", "offset"))?,
    };
    if off < 0 {
        return Err(bad("offset must be >= 0", "offset"));
    }
    let (fr, tr) = (revs[0], revs[1]);
    let a = revision_text(store, &doc_id, fr)?.unwrap_or_default();
    let b = revision_text(store, &doc_id, tr)?.unwrap_or_default();
    let mut out = Obj::new();
    out.insert("doc_id".into(), json!(doc_id));
    out.insert(
        "external_key".into(),
        row.get("external_key").cloned().unwrap_or(Value::Null),
    );
    out.insert("current_revision".into(), json!(cur));
    out.insert(
        "older".into(),
        json!({"revision": fr, "date": anchor_of(store, &doc_id, fr, None)?}),
    );
    out.insert(
        "newer".into(),
        json!({"revision": tr, "date": anchor_of(store, &doc_id, tr, None)?}),
    );
    out.insert(
        "text".into(),
        text_diff(
            &a,
            &b,
            usize::try_from(ms).unwrap_or(40),
            usize::try_from(off).unwrap_or(0),
        ),
    );
    if kw.get("include_rows").is_none_or(truthy) {
        out.insert("rows".into(), row_diff(store, &doc_id, fr, tr)?);
    }
    Ok(Value::Object(out))
}

static SENT_SPLIT: LazyLock<Regex> = LazyLock::new(|| constant(r"(?<=[.!?;])\s+", false));

/// `re.split(pattern, text)` without groups.
fn split_by(rx: &Regex, t: &[char]) -> Vec<String> {
    let mut out = Vec::new();
    let mut last = 0;
    for m in rx.find_all(t) {
        if m.end() == m.start() {
            continue;
        }
        out.push(t[last..m.start()].iter().collect());
        last = m.end();
    }
    out.push(t[last..].iter().collect());
    out
}

fn surface_rx(surface: &str) -> Option<std::rc::Rc<Regex>> {
    let words = word_runs(surface);
    if words.is_empty() {
        return None;
    }
    let pat = format!(
        r"(?<!\w){}s?(?!\w)",
        words
            .iter()
            .map(|w| re_escape(w))
            .collect::<Vec<_>>()
            .join(r"[\s\-_]*")
    );
    Some(rx(&pat, true))
}

/// `re.findall(r"\w+", s)`.
#[must_use]
pub fn word_runs(x: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in x.chars() {
        if tks_dates::pyre::is_word(c) {
            cur.push(c);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// `passages(text, surface, limit)`: the lines of `text` that name `surface` (whole words, case-insensitive), with their section heading.
#[must_use]
pub fn passages(text: &str, surface: &str, limit: usize) -> Vec<Value> {
    let Some(rx) = surface_rx(surface) else {
        return Vec::new();
    };
    let mut out: Vec<Value> = Vec::new();
    for s in sections(text) {
        if rx.search(&chars(&s.heading)).is_some() {
            let body = s
                .lines
                .iter()
                .filter(|x| !strip(x).is_empty())
                .map(|x| join_ws(x))
                .collect::<Vec<_>>()
                .join(" ");
            out.push(json!({"heading": s.heading, "text": cut(&body, PASSAGE_CHARS)}));
            continue;
        }
        for ln in &s.lines {
            let one = join_ws(ln);
            let oc = chars(&one);
            if rx.search(&oc).is_none() {
                continue;
            }
            let parts: Vec<String> = if oc.len() <= PASSAGE_CHARS {
                vec![one.clone()]
            } else {
                split_by(&SENT_SPLIT, &oc)
                    .into_iter()
                    .filter(|x| rx.search(&chars(x)).is_some())
                    .collect()
            };
            for part in parts {
                let pc = chars(&part);
                let mut p = part.clone();
                if pc.len() > PASSAGE_CHARS
                    && let Some(m) = rx.search(&pc)
                {
                    let a0 = m.start().saturating_sub(PASSAGE_CHARS / 3);
                    let mid: String = pc[a0..(a0 + PASSAGE_CHARS - 6).min(pc.len())].iter().collect();
                    p = format!("{}{mid}...", if a0 > 0 { "..." } else { "" });
                }
                out.push(json!({"heading": s.heading, "text": p}));
            }
        }
        if out.len() >= limit {
            break;
        }
    }
    out.truncate(limit);
    out
}

// ---------------------------------------------------------------------------------------------------------------------------
// the revision page (history.revision_page)
// ---------------------------------------------------------------------------------------------------------------------------

/// `revision_page(store, text, doc, revision, as_of, limit)`: what one revision of ONE document says about `text`, and the current
/// revision too when it is another one.
pub fn revision_page(
    rt: &Retriever<'_>,
    text: &str,
    doc: &Value,
    revision: &Value,
    as_of: &Value,
    limit: usize,
) -> R<Value> {
    let saved = rt.include_history.replace(true);
    let res = revision_page_in(rt, text, doc, revision, as_of, limit);
    rt.include_history.set(saved);
    res
}

fn revision_page_in(
    rt: &Retriever<'_>,
    text: &str,
    doc: &Value,
    revision: &Value,
    as_of: &Value,
    limit: usize,
) -> R<Value> {
    let store = rt.store;
    let as_of = check_date("as_of", as_of)?;
    let scope = doc_rows(rt, doc, revision, as_of.as_deref())?;
    let meta = scope.meta;
    let did = meta["doc_id"].as_str().unwrap_or("").to_string();
    let (eid, surf) = resolve(rt, text)?;
    let mut forms: BTreeSet<String> = BTreeSet::new();
    forms.insert(surf.clone());
    if let Some(e) = eid.as_deref() {
        for (raw, kind) in rt.registry_forms_of(e) {
            if (kind == "name" || kind == "alias") && raw.chars().count() >= 3 {
                forms.insert(raw.to_string());
            }
        }
    }
    let mut ordered: Vec<&String> = forms.iter().collect();
    ordered.sort_by_dyn(|a, b| b.chars().count().cmp(&a.chars().count()).then_with(|| a.cmp(b)));
    let keys: BTreeSet<String> = forms
        .iter()
        .filter(|f| !f.is_empty())
        .map(|f| loose_key(f, false))
        .collect();
    let side = |rev: i64| -> R<Value> {
        let rev_text = revision_text(store, &did, rev)?.unwrap_or_default();
        let mut ps: Vec<Value> = Vec::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for f in &ordered {
            for p in passages(&rev_text, f, limit) {
                let k = casefold(p["text"].as_str().unwrap_or(""));
                if seen.insert(k) {
                    ps.push(p);
                }
            }
        }
        let rows = rows_at_revision(store, &did, rev)?;
        let mut hit: Vec<Obj> = Vec::new();
        for (kind, rs) in rows.kinds() {
            for (_, r) in rs {
                let q = quote_of(kind, r).unwrap_or_default();
                let ends = [
                    "subject",
                    "subject_entity_id",
                    "object_entity_id",
                    "owner_entity_id",
                ]
                .map(|k| s(r, k));
                let hay = format!("{q} {}", s(r, "text").unwrap_or(""));
                let hc = chars(&hay);
                let said = forms.iter().filter(|f| !f.is_empty()).any(|f| {
                    rx(&format!(r"(?<!\w){}(?!\w)", re_escape(f)), true)
                        .search(&hc)
                        .is_some()
                });
                if eid.as_deref().is_some_and(|e| ends.contains(&Some(e)))
                    || said
                    || keys.contains(&loose_key(s(r, "subject_surface").unwrap_or(""), false))
                {
                    hit.push(row_out(kind, r));
                }
            }
        }
        hit.sort_by_cached_key_dyn(|x| {
            (
                x["kind"].as_str().unwrap_or("").to_string(),
                tks_core::pyval::py_str(&x["id"]),
            )
        });
        let n = hit.len();
        ps.truncate(limit);
        Ok(
            json!({"revision": rev, "date": anchor_of(store, &did, rev, None)?, "passages": ps,
                  "rows": hit.into_iter().take(limit).map(Value::Object).collect::<Vec<_>>(), "rows_total": n}),
        )
    };
    let rev = meta["revision"].as_i64().unwrap_or(1);
    let cur = meta["current_revision"].as_i64().unwrap_or(1);
    let mut out = Obj::new();
    out.insert("page".into(), json!("revision"));
    out.insert("query".into(), json!(text));
    out.insert(
        "entity".into(),
        eid.as_ref().map_or(
            Value::Null,
            |e| json!({"entity_id": e, "name": name(rt, Some(e))}),
        ),
    );
    out.insert("doc_id".into(), json!(did));
    out.insert("current_revision".into(), json!(cur));
    out.insert("as_of".into(), js(as_of.as_deref()));
    out.insert("document_revision".into(), side(rev)?);
    if rev != cur {
        out.insert("now".into(), side(cur)?);
    }
    Ok(Value::Object(out))
}

/// `format_revision_page(res)`: the text view of a revision page.
#[must_use]
pub fn format_revision_page(res: &Value) -> String {
    let ps = tks_core::pyval::py_str;
    let mut lines: Vec<String> = Vec::new();
    for (label, k) in [("version", "document_revision"), ("now", "now")] {
        let Some(side) = res.get(k).filter(|v| truthy(v)) else {
            continue;
        };
        lines.push(format!(
            "{} {label}: revision {} of {} ({}) on {}:",
            ps(&res["doc_id"]),
            ps(&side["revision"]),
            ps(&res["current_revision"]),
            ps(side.get("date").unwrap_or(&Value::Null)),
            tks_core::pyval::py_repr(&res["query"])
        ));
        let pas = side["passages"].as_array().cloned().unwrap_or_default();
        let rows = side["rows"].as_array().cloned().unwrap_or_default();
        for p in &pas {
            lines.push(format!("  [{}] {}", ps(&p["heading"]), ps(&p["text"])));
        }
        for r in &rows {
            let what = if truthy(r.get("predicate").unwrap_or(&Value::Null)) {
                &r["predicate"]
            } else {
                r.get("record_kind").unwrap_or(&Value::Null)
            };
            lines.push(format!(
                "  {} {}: \"{}\"",
                ps(&r["kind"]),
                ps(what),
                ps(&r["quote"])
            ));
        }
        if pas.is_empty() && rows.is_empty() {
            lines.push("  (nothing names it)".into());
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod rx4_tests {
    use super::*;

    fn rec(id: &str, kind: &str, status: &str, text: &str, quote: &str) -> (&'static str, Row) {
        let v = json!({"rec_id": id, "kind": kind, "status": status, "text": text, "quote": quote, "due": null,
                       "owner_surface": null, "subject_surface": "pump"});
        ("commitment", v.as_object().cloned().unwrap_or_default())
    }

    #[test]
    fn rows_extracted_again_from_unchanged_text_are_not_added() {
        let old =
            "The pump stalls in the afternoon heat.\nReplace the intake valve before the June inspection.\n";
        let new = format!(
            "{old}\n--- pia @ 2031-06-03\nThe valve was replaced; the filter still needs ordering.\n"
        );
        let a = vec![rec(
            "o1",
            "action",
            "open",
            "Replace the intake valve.",
            "Replace the intake valve before the June inspection.",
        )];
        let b = vec![
            a[0].clone(),
            // the same sentence extracted again, worded differently
            rec(
                "n1",
                "action",
                "open",
                "The intake valve must be replaced.",
                "Replace the intake valve before the June inspection",
            ),
            // a sentence of the older text the first extraction missed
            rec(
                "n2",
                "event",
                "done",
                "The pump stalls in the heat.",
                "The pump stalls in the afternoon heat.",
            ),
            // the new comment
            rec(
                "n3",
                "action",
                "open",
                "Order the filter.",
                "the filter still needs ordering",
            ),
        ];
        let d = diff_rows(&a, &b, old, &new);
        assert_eq!(d["counts"], json!({"changed": 0, "added": 1, "withdrawn": 0}));
        assert_eq!(d["added"][0]["id"], "n3");
    }

    #[test]
    fn a_new_statement_of_an_unchanged_sentence_is_changed_and_a_removed_one_withdrawn() {
        let old = "Replace the intake valve before the June inspection.\nPaint the shed doors before the autumn rains.\n";
        let new = "Replace the intake valve before the June inspection.\n";
        let a = vec![
            rec(
                "o1",
                "action",
                "open",
                "Replace the intake valve.",
                "Replace the intake valve before the June inspection.",
            ),
            rec(
                "o2",
                "action",
                "open",
                "Paint the shed doors.",
                "Paint the shed doors before the autumn rains.",
            ),
        ];
        let b = vec![rec(
            "n1",
            "action",
            "done",
            "Replace the intake valve.",
            "Replace the intake valve before the June inspection.",
        )];
        let d = diff_rows(&a, &b, old, new);
        assert_eq!(d["counts"], json!({"changed": 1, "added": 0, "withdrawn": 1}));
        assert_eq!(
            (
                d["changed"][0]["old"]["status"].clone(),
                d["changed"][0]["new"]["status"].clone()
            ),
            (json!("open"), json!("done"))
        );
        assert_eq!(d["withdrawn"][0]["id"], "o2");
    }
}
