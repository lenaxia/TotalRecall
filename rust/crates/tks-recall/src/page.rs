//! The page of a recall (DECISIONS RC-13, RC-14): sized by bytes, grouped by document, the answer-shaped rows first.
//!
//! * [`build`] lays the ranked rows out: the slot answers and the owner / date / decision histories in `answer`, then one group per
//!   document in the order of its best row, each with a one-line summary (`summary`) and its rows newest first (a row with a `later`
//!   or closure first). A document row is folded into its group's header; a row already shown as another row's `later` is not shown
//!   again. Rows are added best first while the page (the text block plus the JSON) stays under [`PAGE_BYTES`].
//! * [`render`] is the text block: one line per row, the document's id, date and title once per group.

use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use tks_core::SortDyn;

/// The bytes of a page, text and JSON together: what a page of 12 rows cost before RC-13, so the same budget now carries 20-30 rows.
pub const PAGE_BYTES: usize = 12_000;

fn s<'a>(r: &'a Value, k: &str) -> &'a str {
    r.get(k).and_then(Value::as_str).unwrap_or("")
}

/// The row's own day (`event_date`, a dated comment or update) when it has one, else `fallback` (its document's).
fn day_or<'a>(r: &'a Value, fallback: &'a str) -> &'a str {
    let d = s(r, "event_date");
    if d.is_empty() { fallback } else { d }
}

/// The laid-out page.
pub struct Built {
    pub answer: Vec<Value>,
    pub groups: Vec<Value>,
    /// rows on the page (answer rows and group rows, `later` rows not counted)
    pub rows: usize,
    /// the byte budget left ranked rows off the page
    pub more: bool,
    pub dropped: usize,
    /// ranked rows this page used (shown, folded into a header or shown as another row's `later`): the next page starts after them
    pub taken: usize,
    /// the documents of the rows after this page that have no row on it (RC-20): doc id, date, title, rows, its best claim
    pub also: Vec<Value>,
}

/// At most this many documents in `also`, each claim clipped to [`ALSO_CLAIM`] characters.
const ALSO_MAX: usize = 5;
const ALSO_CLAIM: usize = 70;
const ALSO_TITLE: usize = 36;
/// What the footer of a page with a next page costs (the cursor sentence).
const FOOTER_BYTES: usize = 140;

/// The mark of the newest matching document's best row (R6-1, set by the ranking): it is shown in its own group even when another row
/// shows it as `later` or it restates a slot answer, so the newest matching document always has a group. Removed before output.
pub const PIN: &str = "_newest";

/// A row of a group with its rank on the page.
type Ranked = (usize, Map<String, Value>);

fn answer_shaped(e: &Map<String, Value>) -> bool {
    e.contains_key("later")
        || e.keys()
            .any(|k| k.starts_with("clos") || k.starts_with("answered"))
}

/// What a row is, for the group summary: its record kind (action, decision, risk, ...), else its kind (fact, ask, passage, ...).
fn what(e: &Value) -> String {
    match (s(e, "record_kind"), s(e, "kind")) {
        ("", "staged") => "staged fact".into(),
        ("", k) => k.to_string(),
        (rk, _) => rk.to_string(),
    }
}

fn plural(w: &str, n: usize) -> String {
    if n == 1 {
        w.to_string()
    } else if w.ends_with('s') {
        format!("{w}es")
    } else {
        format!("{w}s")
    }
}

/// `3 actions (2 open, 1 done), 1 decision (done); dated 2026-12-10..2026-12-17`: what a document's rows on the page are.
pub(crate) fn summary(rows: &[Value], date: &str) -> String {
    let mut order: Vec<String> = Vec::new();
    let mut by: HashMap<String, Vec<String>> = HashMap::new();
    let mut days: Vec<&str> = Vec::new();
    for r in rows {
        let w = what(r);
        if !by.contains_key(&w) {
            order.push(w.clone());
        }
        by.entry(w).or_default().push(s(r, "status").to_string());
        days.push(day_or(r, date));
    }
    if rows.is_empty() {
        return "the document matched; no row of it on the page".into();
    }
    let parts: Vec<String> = order
        .iter()
        .map(|w| {
            let st = &by[w];
            let mut counts: Vec<(String, usize)> = Vec::new();
            for x in st.iter().filter(|x| !x.is_empty()) {
                if let Some(c) = counts.iter_mut().find(|(y, _)| y == x) {
                    c.1 += 1;
                } else {
                    counts.push((x.clone(), 1));
                }
            }
            let detail = if counts.is_empty() {
                String::new()
            } else if counts.len() == 1 {
                format!(" ({})", counts[0].0)
            } else {
                format!(
                    " ({})",
                    counts
                        .iter()
                        .map(|(x, n)| format!("{n} {x}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            format!("{} {}{detail}", st.len(), plural(w, st.len()))
        })
        .collect();
    let mut out = parts.join(", ");
    days.sort_unstable();
    if let (Some(a), Some(b)) = (days.first(), days.last())
        && a != b
    {
        let _ = write!(out, "; dated {a}..{b}");
    }
    out
}

/// The page of `answer` (slot rows, always shown) and the rows of `ranked` (best first) that fit in `budget` bytes.
/// `ranked` is this page's rows and every row after them (best first); at most `limit` of them go on the page.
#[must_use]
pub fn build(
    answer: &[Map<String, Value>],
    ranked: &[Map<String, Value>],
    limit: usize,
    titles: &Map<String, Value>,
    budget: usize,
) -> Built {
    let mut take = ranked.len().min(limit.max(1));
    let mut best = compose(answer, &ranked[..take], &ranked[take..], titles);
    // the most rows, best first, whose page fits (at least one ranked row)
    while take > 1 && size(&best) > budget {
        take -= 1;
        best = compose(answer, &ranked[..take], &ranked[take..], titles);
    }
    best.more = take < ranked.len();
    best.dropped = ranked.len() - take;
    best.taken = take;
    best
}

/// What an MCP client receives for a page: the text block and the row index of `structuredContent` ([`index`]).
fn size(b: &Built) -> usize {
    // MS-1: a row's section label is not counted, so a label never takes a row's place on the page (the page grows by its labels);
    // NS-1: nor is a newer-state `later` row, so it never pushes a direct row to the next page (the page grows by them)
    // HD-1: nor is a date filled in for a row or document that had none: it is counted as the empty date it was, so a date never
    // moves a row to the next page
    let (answer, groups) = (unsectioned(&b.answer), unsectioned(&b.groups));
    let also: Vec<Value> = b.also.iter().cloned().map(unfilled).collect();
    let v =
        json!({"answer": index_rows(&answer), "groups": index_groups(&groups), "also": also_index(&also)});
    // the head line (about 200 bytes), the footer and the hint are on every page
    200 + FOOTER_BYTES
        + super::HINT_COUNTED
        + render_parts(&answer, &groups, &also).len()
        + v.to_string().len()
}

/// debt8-fix HINT-98, hint-b SIF-3: the hint bytes the budget ([`size`]) counts on a page: an empty page's size less the head line, the footer and
/// its empty parts.
#[cfg(test)]
pub(crate) fn empty_page_hint_bytes() -> usize {
    let b = Built {
        answer: Vec::new(),
        groups: Vec::new(),
        rows: 0,
        more: false,
        dropped: 0,
        taken: 0,
        also: Vec::new(),
    };
    let v = json!({"answer": index_rows(&[]), "groups": index_groups(&[]), "also": also_index(&[])});
    size(&b) - 200 - FOOTER_BYTES - render_parts(&[], &[], &[]).len() - v.to_string().len()
}

/// HD-1: the marker of a date [`super::fill_dates`] filled in (a row's) or a group took from a row other than its first (a group's,
/// an `also` entry's). Never on a page that is sent: [`unmark`] removes it.
pub(crate) const FILLED: &str = "date_filled";

/// HD-1: an entry as the page budget counts it: a filled date is the empty date it was, and a group's rows and summary are in the
/// order and words its empty date gave them (so its `newest status` line is the one it had too).
fn unfilled(mut v: Value) -> Value {
    if let Some(m) = v.as_object_mut()
        && m.remove(FILLED).is_some()
    {
        m.insert("date".into(), json!(""));
        if m.contains_key("summary") {
            // the rows in the order the empty date gave them (`compose`'s sort; stable, so rows of one key keep their rank order)
            let mut rows = m
                .get("rows")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let key = |r: &Value| {
                let shaped = r.as_object().is_some_and(answer_shaped);
                (shaped, s(r, "event_date").to_string())
            };
            rows.sort_by_key_dyn(|r| std::cmp::Reverse(key(r)));
            m.insert("summary".into(), json!(summary(&rows, "")));
            m.insert("rows".into(), Value::Array(rows));
        }
    }
    v
}

/// HD-1: the page as it is sent: no [`FILLED`] marker on any row, group or `also` entry (nor CELL-1's [`crate::cell::CELL_KEY`]).
pub(crate) fn unmark(b: &mut Built) {
    fn strip(v: &mut Value) {
        if let Some(m) = v.as_object_mut() {
            m.remove(FILLED);
            m.remove(crate::cell::CELL_KEY);
            for k in ["rows", "later"] {
                if let Some(a) = m.get_mut(k).and_then(Value::as_array_mut) {
                    a.iter_mut().for_each(strip);
                }
            }
        }
    }
    b.answer
        .iter_mut()
        .chain(b.groups.iter_mut())
        .chain(b.also.iter_mut())
        .for_each(strip);
}

/// `rows` (answer rows, or groups and their rows and `later` rows) without their section labels (MS-1), filled dates counted as
/// the empty dates they were (HD-1).
fn unsectioned(rows: &[Value]) -> Vec<Value> {
    fn strip(v: &mut Value) {
        *v = unfilled(std::mem::take(v));
        if let Some(m) = v.as_object_mut() {
            m.remove(super::SECTION_KEY);
            if let Some(a) = m.get_mut("later").and_then(Value::as_array_mut) {
                a.retain(|l| {
                    s(l, "relation") != crate::newer::RELATION && s(l, "relation") != crate::newer::LATER_ON
                });
                if a.is_empty() {
                    m.remove("later");
                }
            }
            for k in ["rows", "later"] {
                if let Some(a) = m.get_mut(k).and_then(Value::as_array_mut) {
                    a.iter_mut().for_each(strip);
                }
            }
        }
    }
    rows.iter()
        .map(|r| {
            let mut r = r.clone();
            strip(&mut r);
            r
        })
        .collect()
}

fn also_index(also: &[Value]) -> Vec<Value> {
    also.iter()
        .map(|a| json!({"doc_id": a.get("doc_id"), "date": a.get("date"), "rows": a.get("rows")}))
        .collect()
}

/// The documents of `rest` (the rows after the page, best first) that have no row on the page, best first, at most [`ALSO_MAX`].
fn also_of(
    rest: &[Map<String, Value>],
    on_page: &HashSet<String>,
    titles: &Map<String, Value>,
) -> Vec<Value> {
    let mut order: Vec<String> = Vec::new();
    let mut by: HashMap<String, (usize, &Map<String, Value>)> = HashMap::new();
    for e in rest {
        let doc = e.get("doc_id").and_then(Value::as_str).unwrap_or("");
        let kind = e.get("kind").and_then(Value::as_str).unwrap_or("");
        if doc.is_empty() || kind == "history" || on_page.contains(doc) {
            continue;
        }
        if let Some(x) = by.get_mut(doc) {
            x.0 += 1;
        } else {
            order.push(doc.to_string());
            by.insert(doc.to_string(), (1, e));
        }
    }
    order
        .into_iter()
        .take(ALSO_MAX)
        .map(|d| {
            let (n, e) = by[&d];
            let claim: String = e
                .get("claim")
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .take(ALSO_CLAIM)
                .collect();
            let mut a = json!({"doc_id": d, "date": e.get("date").cloned().unwrap_or_else(|| json!("")),
                   "title": titles.get(&d).and_then(Value::as_str).unwrap_or("").chars().take(ALSO_TITLE).collect::<String>(),
                   "rows": n, "claim": claim});
            if e.contains_key(FILLED) {
                a[FILLED] = json!(true);
            }
            a
        })
        .collect()
}

/// The `structuredContent` of an MCP recall (RC-14): the page with each row by id (kind, status, its own day, flags other than
/// `unconfirmed`, the ids of its `later` rows); the claims, quotes and owners are in the text block once. `full: true` sends the page
/// itself instead.
#[must_use]
pub fn index(r: &Value) -> Value {
    let empty = Vec::new();
    json!({
        "question": r.get("question"), "as_of": r.get("as_of"), "page": r.get("page"),
        "answer": index_rows(r.get("answer").and_then(Value::as_array).unwrap_or(&empty)),
        "groups": index_groups(r.get("groups").and_then(Value::as_array).unwrap_or(&empty)),
        "also": also_index(r.get("also").and_then(Value::as_array).unwrap_or(&empty)),
    })
}

fn index_row(e: &Value) -> Value {
    let mut m = Map::new();
    let kind = if s(e, "record_kind").is_empty() {
        s(e, "kind")
    } else {
        s(e, "record_kind")
    };
    m.insert("kind".into(), json!(kind));
    for k in ["id", "view", "doc_id", "date", "event_date", "status", "relation"] {
        if !s(e, k).is_empty() {
            m.insert(k.into(), json!(s(e, k)));
        }
    }
    let flags: Vec<&Value> = e
        .get("flags")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|f| f.as_str() != Some("unconfirmed") || shown_unconfirmed(e))
        .collect();
    if !flags.is_empty() {
        m.insert("flags".into(), json!(flags));
    }
    if let Some(l) = e.get("later").and_then(Value::as_array) {
        m.insert("later".into(), Value::Array(l.iter().map(index_row).collect()));
    }
    Value::Object(m)
}

fn index_rows(rows: &[Value]) -> Vec<Value> {
    rows.iter().map(index_row).collect()
}

fn index_groups(groups: &[Value]) -> Vec<Value> {
    groups
        .iter()
        .map(|g| {
            let mut m = Map::new();
            for k in ["doc_id", "date", "flags"] {
                if let Some(v) = g.get(k) {
                    m.insert(k.into(), v.clone());
                }
            }
            let empty = Vec::new();
            m.insert(
                "rows".into(),
                json!(index_rows(
                    g.get("rows").and_then(Value::as_array).unwrap_or(&empty)
                )),
            );
            Value::Object(m)
        })
        .collect()
}

/// The (document, quote) of every value a slot row gives: a value is not shown again as a row of that document (DECISIONS CT-7).
fn slot_values(answer: &[Map<String, Value>]) -> HashSet<(String, String)> {
    answer
        .iter()
        .flat_map(|a| {
            let own = std::iter::once((a.get("doc_id"), a.get("quote")));
            let hist = a
                .get("history")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|h| (h.get("doc_id"), h.get("quote")));
            own.chain(hist).collect::<Vec<_>>()
        })
        .filter_map(|(d, q)| {
            Some((
                d?.as_str()?.to_string(),
                q?.as_str()?.trim().trim_end_matches('…').to_string(),
            ))
        })
        .filter(|(_, q)| !q.is_empty())
        .collect()
}

fn compose(
    answer: &[Map<String, Value>],
    ranked: &[Map<String, Value>],
    rest: &[Map<String, Value>],
    titles: &Map<String, Value>,
) -> Built {
    // a row shown as another row's `later` is not shown again
    let shown_later: HashSet<&str> = ranked
        .iter()
        .flat_map(|e| e.get("later").and_then(Value::as_array).into_iter().flatten())
        .filter_map(|l| l.get("id").and_then(Value::as_str))
        .collect();
    let in_slot = slot_values(answer);
    let given = |e: &Map<String, Value>| {
        let doc = e.get("doc_id").and_then(Value::as_str).unwrap_or("");
        ["quote", "claim"]
            .iter()
            .filter_map(|k| e.get(*k).and_then(Value::as_str))
            .any(|t| {
                in_slot
                    .iter()
                    .any(|(d, q)| d == doc && t.trim().starts_with(q.as_str()))
            })
    };
    let mut ans: Vec<Value> = answer.iter().cloned().map(Value::Object).collect();
    let mut order: Vec<String> = Vec::new();
    let mut members: HashMap<String, Vec<Ranked>> = HashMap::new();
    let mut dates: HashMap<String, (String, bool)> = HashMap::new();
    let mut rows = answer.len();
    for (rank, e) in ranked.iter().enumerate() {
        let kind = e.get("kind").and_then(Value::as_str).unwrap_or("");
        if kind == "history" {
            ans.push(Value::Object(e.clone()));
            rows += 1;
            continue;
        }
        let id = e.get("id").and_then(Value::as_str).unwrap_or("");
        // R6-1 and CN-1: the newest matching document's best row and a conversation neighbour's row are shown in their own group
        let pinned = e.contains_key(PIN)
            || e.contains_key(crate::CONTEXT_KEY)
            || e.contains_key(crate::xlink::LINK_KEY);
        if !pinned && !id.is_empty() && shown_later.contains(id) && !e.contains_key("later") {
            continue;
        }
        if !pinned && matches!(kind, "fact" | "staged") && given(e) {
            continue;
        }
        let doc = e.get("doc_id").and_then(Value::as_str).unwrap_or("").to_string();
        // HD-1: the group's date is the first date a row of its document carries; it is marked filled (not counted by the page
        // budget, see `size`) unless it is the first row's own
        let day = e.get("date").and_then(Value::as_str).unwrap_or("");
        if !members.contains_key(&doc) {
            order.push(doc.clone());
            dates.insert(doc.clone(), (day.to_string(), e.contains_key(FILLED)));
        } else if !day.is_empty() && dates.get(&doc).is_some_and(|d| d.0.is_empty()) {
            dates.insert(doc.clone(), (day.to_string(), true));
        }
        let mut r = e.clone();
        r.remove("doc_id");
        r.remove("date");
        r.remove(FILLED);
        r.remove(PIN);
        members.entry(doc).or_default().push((rank, r));
    }
    let mut groups = Vec::new();
    for doc in order {
        let mut m = members.remove(&doc).unwrap_or_default();
        // a document row says the title the header already gives
        m.retain(|(_, r)| r.get("kind").and_then(Value::as_str) != Some("document"));
        let (date, filled) = dates.remove(&doc).unwrap_or_default();
        m.sort_by_dyn(|(ra, a), (rb, b)| {
            let day = |r: &Map<String, Value>| {
                r.get("event_date")
                    .and_then(Value::as_str)
                    .unwrap_or(date.as_str())
                    .to_string()
            };
            answer_shaped(b)
                .cmp(&answer_shaped(a))
                .then_with(|| day(b).cmp(&day(a)))
                .then(ra.cmp(rb))
        });
        let list: Vec<Value> = m.into_iter().map(|(_, r)| Value::Object(r)).collect();
        rows += list.len().max(1);
        let mut g = json!({"doc_id": doc, "date": date, "title": titles.get(&doc).cloned().unwrap_or_else(|| json!("")),
                           "summary": summary(&list, &date)});
        if filled {
            g[FILLED] = json!(true);
        }
        g["rows"] = Value::Array(list);
        groups.push(g);
    }
    let on_page: HashSet<String> = groups
        .iter()
        .filter_map(|g| g.get("doc_id").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    Built {
        answer: ans,
        groups,
        rows,
        more: false,
        dropped: 0,
        taken: 0,
        also: also_of(rest, &on_page, titles),
    }
}

/// The text block of a recall: the head line, the answer rows, then each document's header and rows (later rows indented), then the
/// hint.
#[must_use]
pub fn render(r: &Value) -> String {
    let empty = Vec::new();
    let answer = r.get("answer").and_then(Value::as_array).unwrap_or(&empty);
    let groups = r.get("groups").and_then(Value::as_array).unwrap_or(&empty);
    let p = r.get("page").cloned().unwrap_or(Value::Null);
    let mut head = format!(
        "{} row(s) in {} document(s) for {:?}",
        p.get("rows").and_then(Value::as_u64).unwrap_or(0),
        groups.len(),
        s(r, "question")
    );
    if let Some(d) = r.get("as_of").and_then(Value::as_str) {
        let _ = write!(head, " as of {d}");
    }
    if let (Some(a), Some(l)) = (
        p.get("asked").and_then(Value::as_u64),
        p.get("limit").and_then(Value::as_u64),
    ) {
        let _ = write!(head, "; limit {a} taken as {l}");
    }
    if let Some(n) = p.get("number").and_then(Value::as_u64) {
        let _ = write!(head, "; page {n}");
    }
    let remaining = p.get("remaining").and_then(Value::as_u64).unwrap_or(0);
    let cursor = s(&p, "next_cursor");
    if remaining > 0 {
        let _ = write!(head, "; {remaining} more row(s) on the next page");
    }
    let mut out = head;
    out.push('\n');
    let also = r.get("also").and_then(Value::as_array).unwrap_or(&empty);
    out.push_str(&render_parts(answer, groups, also));
    // RC-19: the next page, said plainly
    if remaining > 0 && !cursor.is_empty() {
        let _ = writeln!(
            out,
            "next page: {remaining} more row(s); call tks_recall with the same question and cursor=\"{cursor}\" for the next page."
        );
    }
    // G1P-1: the person / topic block, when the recall carries one
    if let Some(b) = r.get(super::relational::KEY).and_then(Value::as_str) {
        out.push_str(b);
    }
    out.push_str("hint: ");
    // OI-1: the hint names `other item:` on a page that shows one
    let other = groups
        .iter()
        .flat_map(|g| g.get("rows").and_then(Value::as_array).into_iter().flatten())
        .flat_map(|e| e.get("later").and_then(Value::as_array).into_iter().flatten())
        .any(|l| s(l, "relation") == crate::siblings::OTHER_ITEM);
    out.push_str(if other {
        super::HINT_OTHER_ITEM
    } else {
        super::HINT
    });
    out
}

/// The newest row of a group (its own day, else the group's date; the first such row on a tie), for the group's `newest` line.
/// ND-1 (sib-marks, critic3 C3-4): the line names it only when that day is its own (`event_date`); a row without one inherits the
/// group's date, the document's last update, which is not the day its state was stated, so the group prints no line.
fn newest_row<'a>(g: &'a Value) -> Option<&'a Value> {
    let rows = g.get("rows").and_then(Value::as_array)?;
    if rows.len() < 2 {
        return None;
    }
    let date = s(g, "date");
    let day = |e: &'a Value| -> &'a str { day_or(e, date) };
    let mut best: Option<&Value> = None;
    for e in rows.iter().filter(|e| !s(e, "status").is_empty()) {
        if best.is_none_or(|b| day(e) > day(b)) {
            best = Some(e);
        }
    }
    let best = best.filter(|b| !s(b, "event_date").is_empty());
    // the rows are newest first after the answer-shaped ones: the line is only needed when the newest row is not the first
    let first = rows.first()?;
    best.filter(|b| !std::ptr::eq(*b, first))
}

fn render_parts(answer: &[Value], groups: &[Value], also: &[Value]) -> String {
    let mut lines: Vec<String> = Vec::new();
    if !answer.is_empty() {
        lines.push("answer:".into());
        for e in answer {
            lines.push(row_line(e, "- ", true));
            for h in e.get("history").and_then(Value::as_array).into_iter().flatten() {
                lines.push(history_line(h));
            }
        }
    }
    for g in groups {
        let mut h = format!("== {} {} {:?}", s(g, "doc_id"), s(g, "date"), s(g, "title"));
        let _ = write!(h, ": {}", s(g, "summary"));
        lines.push(h);
        // RC-21: the group's newest state first, so the latest word on its item is read before its history; its row is marked `*`
        let newest = newest_row(g);
        if let Some(e) = newest {
            let d = day_or(e, s(g, "date"));
            lines.push(format!(
                "  newest status: {}/{} on {d} (the row marked * below)",
                what(e),
                s(e, "status")
            ));
        }
        for e in g.get("rows").and_then(Value::as_array).into_iter().flatten() {
            let lead = if newest.is_some_and(|n| std::ptr::eq(n, e)) {
                "* "
            } else {
                "- "
            };
            lines.push(row_line(e, lead, false));
            for l in e.get("later").and_then(Value::as_array).into_iter().flatten() {
                let lead = if s(l, "relation") == "disputes" {
                    "    disputed: ".to_string()
                } else if s(l, "relation") == crate::newer::RELATION {
                    "    newer state: ".to_string()
                } else if s(l, "relation") == crate::newer::LATER_ON {
                    format!("    later on {}: ", s(l, "object"))
                } else if s(l, "relation") == crate::siblings::OTHER_ITEM {
                    "    other item: ".to_string()
                } else {
                    "    later: ".to_string()
                };
                lines.push(row_line(l, &lead, true));
            }
        }
    }
    if !also.is_empty() {
        // RC-20: one line, so the documents that did not fit cost a few bytes each
        let items: Vec<String> = also
            .iter()
            .map(|a| format!("{} {} {:?}", s(a, "doc_id"), s(a, "date"), s(a, "title")))
            .collect();
        lines.push(format!("also matched, not on this page: {}", items.join("; ")));
    }
    let mut t = lines.join("\n");
    t.push('\n');
    t
}

/// RC-21: what is known to have happened to a row after it, said on the row itself: `[closed by <doc> <date>]` when a `later` row
/// reports it done, `[updated by <doc> <date>]` for a later event or status, and a closure the asks view derived (`[answered on <date>
/// by <doc>]`, `[done on ...]`, `[lapsed]`).
fn marker(e: &Value) -> String {
    let mut m = Vec::new();
    // SM-1 / SM-2: another item's row (a sibling ticket's) says nothing about this row
    if let Some(l) = e
        .get("later")
        .and_then(Value::as_array)
        .and_then(|l| l.iter().find(|l| s(l, "relation") != crate::siblings::OTHER_ITEM))
    {
        let day = day_or(l, s(l, "date"));
        let verb = if s(l, "relation") == "disputes" {
            "disputed by".to_string()
        } else if s(l, "relation") == crate::newer::RELATION {
            "newer state in".to_string()
        } else if s(l, "relation") == crate::newer::LATER_ON {
            format!("later on {} in", s(l, "object"))
        } else if s(l, "status") == "done" {
            "closed by".to_string()
        } else {
            "updated by".to_string()
        };
        m.push(format!("[{verb} {} {day}]", s(l, "doc_id")));
    }
    if let Some(c) = e.get("closure").filter(|c| c.is_object()) {
        let state = s(c, "state");
        if !state.is_empty() {
            let verb = match state {
                "followed_up" => "followed up",
                "partial" => "partly done (met)",
                x => x,
            };
            let mut t = format!("[{verb}");
            if !s(c, "date").is_empty() {
                let _ = write!(t, " on {}", s(c, "date"));
            }
            if !s(c, "doc_id").is_empty() {
                let _ = write!(t, " by {}", s(c, "doc_id"));
            }
            t.push(']');
            m.push(t);
        }
    }
    // CN-1: the row continues the conversation of a matching document
    if let Some(d) = e.get(crate::CONTEXT_KEY).and_then(Value::as_str) {
        m.push(format!("[continues {d}]"));
    }
    // XL-1: the row is a linked document's, linked from a document of the page by an identifier
    if let Some(d) = e.get(crate::xlink::LINK_KEY).and_then(Value::as_str) {
        m.push(format!(
            "[linked from {d} by {}]",
            s(e, crate::xlink::LINK_ID_KEY)
        ));
    }
    if e.get("band").and_then(Value::as_str) == Some("lapsed")
        || e.get("lapsed").is_some_and(Value::is_object)
    {
        m.push("[lapsed]".into());
    }
    m.join(" ")
}

/// One value of a slot's history: the value, when it was stated, its role and its source.
fn history_line(h: &Value) -> String {
    let v = h
        .get("value")
        .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
        .unwrap_or_default();
    let mut line = format!("    value {v}");
    if !s(h, "qualifiers").is_empty() {
        let _ = write!(line, " ({})", s(h, "qualifiers"));
    }
    let _ = write!(line, " stated {}", s(h, "stated_on"));
    if !s(h, "stated_raw").is_empty() {
        let _ = write!(line, " ({:?})", s(h, "stated_raw"));
    }
    let _ = write!(line, " [{}] {} {}", s(h, "role"), s(h, "date"), s(h, "doc_id"));
    if !s(h, "quote").is_empty() {
        let _ = write!(line, " | \"{}\"", s(h, "quote"));
    }
    line
}

/// SC-MARK: a row CELL-1 added says it is unconfirmed on the default page ([`crate::cell::UNCONFIRMED_KEY`]).
fn shown_unconfirmed(e: &Value) -> bool {
    e.get(crate::cell::UNCONFIRMED_KEY) == Some(&Value::Bool(true))
}

#[cfg(test)]
pub(crate) fn row_line_for_test(e: &Value) -> String {
    row_line(e, "- ", false)
}

/// One row: its kind and status, (with `cited`) its date and document, owner / due / asked by / the change / its own day, the claim,
/// the quote when it adds to the claim, and its flags.
fn row_line(e: &Value, lead: &str, cited: bool) -> String {
    let mut tag = s(e, "kind").to_string();
    if !s(e, "record_kind").is_empty() {
        tag = s(e, "record_kind").to_string();
    }
    if !s(e, "view").is_empty() {
        tag = format!("{tag}:{}", s(e, "view"));
    }
    if !s(e, "status").is_empty() {
        tag = format!("{tag}/{}", s(e, "status"));
    }
    let mut meta = Vec::new();
    for (k, label) in [
        ("owner", "owner"),
        ("due", "due"),
        ("asked_by", "asked by"),
        ("event_date", "on"),
    ] {
        if let Some(v) = e.get(k).filter(|v| !v.is_null()) {
            meta.push(format!(
                "{label} {}",
                v.as_str().map_or_else(|| v.to_string(), str::to_string)
            ));
        }
    }
    // MS-1: the section of a meeting row
    if !s(e, crate::SECTION_KEY).is_empty() {
        meta.push(format!("section: {}", s(e, crate::SECTION_KEY)));
    }
    if let Some(c) = e.get("change").and_then(Value::as_object) {
        let old = c
            .get("old_name")
            .or_else(|| c.get("old"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let new = c
            .get("new_name")
            .or_else(|| c.get("new"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if !old.is_empty() || !new.is_empty() {
            meta.push(format!("{old} -> {new}"));
        }
    }
    let flags: Vec<&str> = e
        .get("flags")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|f| *f != "unconfirmed")
        .collect();
    if shown_unconfirmed(e) {
        tag.push_str(", unconfirmed");
    }
    let mut line = format!("{lead}[{tag}]");
    let mk = marker(e);
    if !mk.is_empty() {
        line.push(' ');
        line.push_str(&mk);
    }
    if cited {
        let _ = write!(line, " {} {}", s(e, "date"), s(e, "doc_id"));
    }
    if !meta.is_empty() {
        let _ = write!(line, " ({})", meta.join("; "));
    }
    line.push_str(": ");
    line.push_str(s(e, "claim"));
    if !s(e, "quote").is_empty() {
        let _ = write!(line, " | \"{}\"", s(e, "quote"));
    }
    if !flags.is_empty() {
        let _ = write!(line, " {{{}}}", flags.join(","));
    }
    line
}
