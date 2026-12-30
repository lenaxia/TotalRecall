//! CN-1 (blind audit #5, retrieval class 1) and LR-1 (blind audit #6, retrieval class 1): the conversation a chat document belongs to.
//!
//! A chat source writes one document per thread and one per channel and day (`sl-<channel>-<thread ts>`, `sl-<channel>-<day>`), so
//! a conversation that moves on in another message, the next day, or outside the thread is several documents. The follow-up often
//! never names the topic (`will someone pick up the review notes?`, `did not get to it over the break`, a bare `yes`
//! or `approved`), so no word search ranks it, and the page held the document that named the topic without the
//! one that continued it, or answered the question with the state before the reply.
//!
//! CN-1: the short chat documents that match on the first page bring their conversation neighbours: the other documents of the same
//! channel, dated within [`DIRECT_DAYS`] days for a direct conversation (a DM or group DM: its people are the channel) and on the same
//! day for a channel, where a neighbour must also share a participant with it who is not the reader (an author, or since LR-1 a
//! person one of them `@`-mentions; a busy channel holds many conversations a day, and the reader writes in most of them).
//!
//! LR-1: a matching chat document of any length also brings the LATER state of a direct conversation: its reply (the channel's
//! documents up to [`REPLY_DAYS`] business day later, so Friday's question and Monday's answer), and up to [`LATER_DAYS`] days later a
//! document that shares an identifier (a ticket, review or change id, a document id in a link) or [`LINK_WORDS`] content words with
//! it (`recall.conversation` counts them, without the header lines and the people's names). At most [`LATER_ROWS`] such row per page,
//! of a matching document near the top of the ranking, after CN-1's own neighbours.
//!
//! Each neighbour gives one row, the one that says most of the question, then shares most of the matching document's row words (a
//! row that says nothing of the question must share [`SHARED_MIN`] of them for CN-1's earlier and channel neighbours, one for a
//! reply; a later document's link is what it shares with the matching document), placed after the matching document's rows on the first page and marked with the document it continues
//! (`conversation`, shown as `[continues <doc>]`). A document with a row ranked before the matching row is not brought (it is shown
//! already); one ranked after it on the first page is (the page's byte budget may cut it). Only the store's structure is read
//! (channel, date, participants, shared identifiers and words, rows): no word list of any question or corpus.

use super::{CONTEXT_KEY, Run, content_words, coverage, doc_backed, s};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use tks_core::SortDyn;

/// A chat document with at most this many messages is short: it is a turn of a conversation, not the conversation.
const SHORT_MESSAGES: usize = 4;
/// At most this many matching chat documents of the first page bring neighbours, each at most [`PER_ANCHOR`], in all at most
/// [`NEIGHBOURS_MAX`] rows (each costs one row of the first page).
const ANCHORS_MAX: usize = 8;
const PER_ANCHOR: usize = 2;
const NEIGHBOURS_MAX: usize = 3;
/// A neighbour's row that holds no word of the question must share this many content words with the matching rows (CN-1's
/// neighbours: an earlier turn, or a channel document of the same day).
const SHARED_MIN: usize = 2;
/// At most this many neighbours of a document are read, best first; the first [`PER_ANCHOR`] with a row to show are shown.
const CANDIDATES_PER_ANCHOR: usize = 4;
/// A short direct conversation's neighbours are dated within this many days of it (CN-1).
const DIRECT_DAYS: i64 = 2;
/// LR-1: the later documents of a conversation are read up to this many days after the matching document.
const LATER_DAYS: i64 = 7;
/// LR-1: a direct conversation's document at most this many business days later is its reply (no word test).
const REPLY_DAYS: i64 = 1;
/// LR-1: a later document further away belongs to the conversation when it shares an identifier with it, or this many content
/// words.
const LINK_WORDS: u64 = 4;
/// LR-1: a neighbour in a direct conversation that is no reply ranks with this share of its matching row's coverage of the question (a
/// reply with all of it), or its own coverage when that is more; a channel's neighbour ranks by its own coverage (it orders LR-1's
/// rows; CN-1's keep CN-1's order).
const INHERIT: f64 = 0.5;
/// LR-1: at most this many rows of a page are LR-1's (a long document's reply, a later document), and only of a matching document
/// whose best row is among the first this many rows of the ranking.
const LATER_ROWS: usize = 1;
const LATER_ANCHOR_AT: usize = 10;
/// At most this many documents are asked about (the first page's matching documents).
const ASKED_MAX: usize = 20;
/// XC-1: a document of another channel dated within this many days of a matching chat document (either side) that holds one of its
/// distinctive identifiers continues its conversation; at most [`LINKED_ROWS`] such row per page, after every same-channel
/// neighbour, of a matching document whose best row is among the first [`LATER_ANCHOR_AT`].
const LINKED_DAYS: i64 = 7;
const LINKED_ROWS: usize = 1;
/// XC-1: at most this many linked documents of a matching document are read for a row, most shared and nearest first.
const LINKED_CANDIDATES: usize = 2;

/// How a neighbour belongs to the matching document's conversation (LR-1), best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Tie {
    /// a direct conversation's next document, at most [`REPLY_DAYS`] business days later
    Reply,
    /// a direct conversation's later document (up to [`LATER_DAYS`] days) that shares identifiers or words with it
    Later,
    /// CN-1: an earlier turn of a short direct conversation, a channel document of the same day sharing a participant
    Near,
    /// XC-1: a document of another channel or DM, within [`LINKED_DAYS`] days, holding one of its distinctive identifiers
    Linked,
}

/// A matching document asked about: its best row's place in the ranking, whether it is a direct conversation, its neighbours (how they
/// belong to it, whether they are CN-1's, their document).
type Anchor = (usize, bool, Vec<(Tie, bool, String)>);
/// A neighbour as sorted: (CN-1's first, how it belongs, CN-1's shared authors or LR-1's shared count, days), date, document, how it
/// belongs, CN-1's.
type Near = ((bool, Tie, u64, u64), String, String, Tie, bool);
/// A neighbour's row to show: (LR-1's, rank, how it belongs, the matching document's place, the neighbour's place, the matching row's
/// place in the ranking, the neighbour, the row).
type Found<'a> = (bool, f64, Tie, usize, usize, usize, String, &'a Value);

fn day(d: &str) -> Option<chrono::NaiveDate> {
    chrono::NaiveDate::parse_from_str(d.get(..10).unwrap_or(d), "%Y-%m-%d").ok()
}

/// The days from `from` to `to` (negative when `to` is earlier).
fn signed_days(from: &str, to: &str) -> Option<i64> {
    Some((day(to)? - day(from)?).num_days())
}

fn strs(v: &Value, k: &str) -> HashSet<String> {
    v.get(k)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// The neighbour rows to show, in page order: the index of the matching row in `picked`, and the row with its [`CONTEXT_KEY`] mark.
/// `picked` is the ranked pool (spread already applied), `matching` which of its rows match, `region` how many rows the first page
/// holds at most.
#[allow(clippy::too_many_lines)] // one pass: the documents asked about, their neighbours, one row each
pub(crate) fn neighbours(
    run: &mut Run<'_>,
    picked: &[&Value],
    matching: &[bool],
    region: usize,
    terms: &[(String, String)],
    idf: &HashMap<String, f64>,
    as_of: Option<&str>,
) -> Vec<(usize, Value)> {
    let region = region.min(picked.len());
    // the first page's matching documents, best first, with their best row
    let mut asked: Vec<(String, usize)> = Vec::new();
    for (i, r) in picked[..region].iter().enumerate() {
        let d = s(r, "doc_id").trim_end_matches(".md");
        if matching[i] && doc_backed(r) && !asked.iter().any(|(x, _)| x == d) && asked.len() < ASKED_MAX {
            asked.push((d.to_string(), i));
        }
    }
    if asked.is_empty() {
        return Vec::new();
    }
    // XC-1: only a matching document whose best row is near the top can show a linked row
    let link: Vec<&str> = asked
        .iter()
        .filter(|(_, i)| *i < LATER_ANCHOR_AT)
        .map(|(d, _)| d.as_str())
        .collect();
    // LR-3: `lean` asks only for what this function reads (see `source::conversation`)
    let mut req = json!({"docs": asked.iter().map(|(d, _)| d.as_str()).collect::<Vec<_>>(), "days": DIRECT_DAYS,
                         "later_days": LATER_DAYS, "lean": true, "anchors_max": ANCHORS_MAX, "short_messages": SHORT_MESSAGES,
                         "linked_days": LINKED_DAYS, "linked": link});
    if let Some(d) = as_of {
        req["as_of"] = json!(d);
    }
    let conv = run.call(super::source::CONVERSATION_OP, req);
    let reader = s(&conv, "reader").to_string();
    let info: HashMap<&str, &Value> = conv
        .get("docs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|c| (s(c, "doc_id"), c))
        .collect();
    // per matching chat document (in page order): its neighbours, best first (LR-1: of any length, its later documents too)
    let mut cands: Vec<Anchor> = Vec::new();
    for (d, i) in &asked {
        let Some(c) = info.get(d.as_str()) else {
            continue;
        };
        let messages = c.get("messages").and_then(Value::as_u64).unwrap_or(u64::MAX);
        if messages == 0 || messages == u64::MAX || cands.len() >= ANCHORS_MAX {
            continue;
        }
        let short = messages <= SHORT_MESSAGES as u64;
        let direct = c.get("direct").and_then(Value::as_bool).unwrap_or(false);
        let authors = strs(c, "authors");
        let date = s(c, "date");
        // a document with a row ranked before the matching row is shown before it already
        let before: HashSet<&str> = picked[..*i]
            .iter()
            .map(|r| s(r, "doc_id").trim_end_matches(".md"))
            .collect();
        let mut near: Vec<Near> = c
            .get("neighbours")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|n| {
                let nd = s(n, "doc_id").to_string();
                let gap = signed_days(date, s(n, "date"))?;
                let busy = super::later::business_days(day(date)?, day(s(n, "date"))?);
                let shared = strs(n, "authors")
                    .intersection(&authors)
                    .filter(|a| **a != reader)
                    .count();
                let people = n.get("shared_people").and_then(Value::as_u64).unwrap_or(0);
                let ids = n.get("shared_ids").and_then(Value::as_u64).unwrap_or(0);
                let words = n.get("shared_words").and_then(Value::as_u64).unwrap_or(0);
                let linked = ids > 0 || words >= LINK_WORDS;
                let strength = ids * LINK_WORDS + words;
                let tie = if direct {
                    if gap >= 0 && (busy <= REPLY_DAYS || (short && gap <= DIRECT_DAYS)) {
                        Some(Tie::Reply)
                    } else if gap < 0 && short && -gap <= DIRECT_DAYS {
                        Some(Tie::Near)
                    } else if gap > 0 && gap <= LATER_DAYS && linked {
                        Some(Tie::Later)
                    } else {
                        None
                    }
                } else if shared == 0 && people == 0 {
                    None
                } else if gap == 0 && short {
                    Some(Tie::Near)
                } else {
                    // a channel's later day holds other conversations of the same people (measured: such rows displaced the
                    // first page's own rows and brought nothing the questions asked)
                    None
                };
                let tie = tie.filter(|_| !before.contains(nd.as_str()) && nd != *d)?;
                // CN-1's own neighbours (a short document's turns within two days) come first, in CN-1's order (more shared
                // authors, fewer days); then LR-1's: replies nearest first, later documents most shared first
                let cn = short && tie != Tie::Later && gap.abs() <= DIRECT_DAYS;
                let key = if cn {
                    (false, Tie::Reply, u64::MAX - shared as u64, gap.unsigned_abs())
                } else {
                    match tie {
                        Tie::Later => (true, tie, u64::MAX - strength, 0),
                        _ => (true, tie, 0, gap.unsigned_abs()),
                    }
                };
                Some((key, s(n, "date").to_string(), nd, tie, cn))
            })
            .collect();
        // XC-1: the documents of other channels that hold one of its distinctive identifiers, after its own channel's, most shared
        // first, then nearest
        for n in c.get("linked").and_then(Value::as_array).into_iter().flatten() {
            let nd = s(n, "doc_id").to_string();
            if before.contains(nd.as_str()) || nd == *d {
                continue;
            }
            let ids = n.get("shared_ids").and_then(Value::as_u64).unwrap_or(0);
            let gap = signed_days(date, s(n, "date")).map_or(u64::MAX, i64::unsigned_abs);
            near.push((
                (true, Tie::Linked, u64::MAX - ids, gap),
                s(n, "date").to_string(),
                nd,
                Tie::Linked,
                false,
            ));
        }
        near.sort_dyn();
        // at most [`CANDIDATES_PER_ANCHOR`] of CN-1's, as many of LR-1's and [`LINKED_CANDIDATES`] of XC-1's
        let mut kept = (0, 0, 0);
        near.retain(|n| {
            let (k, max) = if n.4 {
                (&mut kept.0, CANDIDATES_PER_ANCHOR)
            } else if n.3 == Tie::Linked {
                (&mut kept.2, LINKED_CANDIDATES)
            } else {
                (&mut kept.1, CANDIDATES_PER_ANCHOR)
            };
            *k += 1;
            *k <= max
        });
        cands.push((
            *i,
            direct,
            near.into_iter().map(|(_, _, nd, t, cn)| (t, cn, nd)).collect(),
        ));
    }
    let mut docs: Vec<&str> = Vec::new();
    for (.., list) in &cands {
        for (.., d) in list {
            if !docs.contains(&d.as_str()) {
                docs.push(d);
            }
        }
    }
    if docs.is_empty() {
        return Vec::new();
    }
    let mut q = json!({"doc": docs, "limit": 200});
    if let Some(d) = as_of {
        q["as_of"] = json!(d);
    }
    let rows = super::commitment_rows(&run.call("commitments.query", q));
    // every neighbour's row that says most of the question, then shares most of the matching rows' words; a row that says nothing of
    // the question must share one of their words ([`SHARED_MIN`] for CN-1's neighbours)
    let mut found: Vec<Found<'_>> = Vec::new();
    for (a, (i, direct, list)) in cands.iter().enumerate() {
        // the words of the matching document's rows on the pool
        let anchor_doc = s(picked[*i], "doc_id").trim_end_matches(".md");
        let anchor_words: HashSet<String> = picked
            .iter()
            .filter(|r| s(r, "doc_id").trim_end_matches(".md") == anchor_doc)
            .flat_map(|r| content_words(&format!("{} {}", s(r, "text"), s(r, "quote"))))
            .collect();
        let anchor_cover = coverage(picked[*i], terms, idf);
        for (k, (tie, cn, nd)) in list.iter().enumerate() {
            // (a later document's link is its shared identifiers or words: no row floor)
            let floor = match tie {
                Tie::Near => SHARED_MIN,
                Tie::Reply => 1,
                Tie::Later | Tie::Linked => 0,
            };
            let b = rows
                .iter()
                .enumerate()
                .filter(|(_, r)| s(r, "doc_id").trim_end_matches(".md") == nd)
                .map(|(j, r)| {
                    let shared = content_words(&format!("{} {}", s(r, "text"), s(r, "quote")))
                        .intersection(&anchor_words)
                        .count();
                    (coverage(r, terms, idf), shared, j, r)
                })
                .filter(|b| b.0 > 0.0 || b.1 >= floor)
                .max_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)).then(y.2.cmp(&x.2)));
            if let Some((c, .., r)) = b.filter(|b| *cn || b.0 > 0.0 || anchor_cover > 0.0) {
                // a neighbour says what its matching row asked about: a reply as much as that row, another neighbour half as much
                // (in a channel, where one day holds many conversations, only by its own words)
                let inherit = match tie {
                    // XC-1: a document of another channel ranks by its own words (measured: one that says nothing of the question,
                    // linked by a dashboard or a review id, displaced a row the question needed)
                    Tie::Linked => 0.0,
                    _ if !direct => 0.0,
                    Tie::Reply => 1.0,
                    Tie::Later | Tie::Near => INHERIT,
                };
                found.push((!*cn, c.max(inherit * anchor_cover), *tie, a, k, *i, nd.clone(), r));
            }
        }
    }
    // CN-1's neighbours first, in the matching documents' order (the page's) and CN-1's order; then LR-1's, in the matching documents'
    // order, each document's by what they say of the question, replies first on a tie
    found.sort_by_dyn(|x, y| {
        x.0.cmp(&y.0)
            .then((x.2 == Tie::Linked).cmp(&(y.2 == Tie::Linked)))
            .then(x.3.cmp(&y.3))
            .then_with(|| {
                if x.0 {
                    y.1.total_cmp(&x.1).then(x.2.cmp(&y.2)).then(x.4.cmp(&y.4))
                } else {
                    x.4.cmp(&y.4)
                }
            })
    });
    let mut out: Vec<(usize, Value)> = Vec::new();
    let mut used: HashSet<&str> = HashSet::new();
    let mut per: HashMap<usize, usize> = HashMap::new();
    let (mut later_rows, mut linked_rows) = (0, 0);
    for (lr, rank, tie, a, _, i, nd, r) in &found {
        let n = per.entry(*a).or_default();
        // XC-1's row is one more than the same-channel neighbours' (it comes after all of them)
        let linked = *tie == Tie::Linked;
        if (*lr && *rank <= 0.0)
            || (!linked && (*n >= PER_ANCHOR || out.len() >= NEIGHBOURS_MAX))
            || used.contains(nd.as_str())
        {
            continue;
        }
        // LR-1's rows: at most [`LATER_ROWS`], of the matching documents near the top of the page (each displaces a row of it)
        if linked {
            if linked_rows >= LINKED_ROWS || *i >= LATER_ANCHOR_AT {
                continue;
            }
            linked_rows += 1;
        } else if *lr {
            if later_rows >= LATER_ROWS || *i >= LATER_ANCHOR_AT {
                continue;
            }
            later_rows += 1;
        }
        let mut r = (*r).clone();
        r[CONTEXT_KEY] = json!(s(picked[*i], "doc_id").trim_end_matches(".md"));
        out.push((*i, r));
        used.insert(nd);
        *n += 1;
    }
    out
}
