//! SM-1 / SM-2 (sib-marks, critic3 C3-1): a `later` row of ANOTHER document is no later state of an open row when the two are
//! sibling tickets of one template: another account's, region's, build's or finding's ticket written from the same notice. The
//! commitments fix side already tells such rows apart (DECISIONS DP-1 and DP-2); the recall's `later` join (half the open row's
//! content words) did not, so a row showed its sibling's notice as its own `[closed by D]` / `[updated by D]`. Such a row stays
//! under the open row, marked [`OTHER_ITEM`] (`other item:` on the page), and never makes its mark.
//!
//! - SM-1, DP-1's test: the two rows name different objects. Their object slots ([`object_slots`]: DP-1's ids by shape and the
//!   identifier shapes of the site profile)
//!   differ when both fill a slot and neither's values hold the other's. The registry's people are not a slot here: the person a
//!   done row names is often the one who did the work, not another object.
//! - SM-2, DP-2's test: both rows are templated boilerplate of their own documents and the documents are about different subjects.
//!   A row is templated when its quote (at least [`TEMPLATE_MIN_WORDS`] words; an event's at any digit count, any other row's only
//!   with no digit, as DP-2) stands only in lines no person of the registry wrote (a bot's or a role's message, or the document's
//!   own body) and one of those lines is a template line: its form ([`template_form`], numbers and dates folded) is a line of no
//!   person in [`crate::xlink::BROADCAST_DOCS`] documents of [`crate::xlink::BROADCAST_THREADS`] threads of the window (RX-2's
//!   thresholds, as XP-1 restates them). A document's subject is its ticket `Id:`, else its thread (`Subject:` / `Title:`), else its
//!   id ([`crate::xlink::thread_of`]). The window is every document dated from [`WINDOW_DAYS`] days before the earliest asked one
//!   to as many days after the latest (not after `as_of`), as XL-1 reads.
//!
//! Same-document `later` rows are untouched: a document's own later row is its item's later state.

use super::{Run, s};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashSet};

/// The `relation` of a `later` row SM-1 or SM-2 found to be another item's: it stays under the open row (it is a row of the pool
/// on the open row's words, often a sibling ticket a question asks about) as `other item:`, and never makes the open row's
/// `[closed by D]` / `[updated by D]` mark.
pub const OTHER_ITEM: &str = "other_item";
/// DP-2's shortest templated quote, in words (`tks-commitment-fix` `template::TEMPLATE_MIN_WORDS`).
pub const TEMPLATE_MIN_WORDS: usize = 6;
/// The window of documents the template test counts in, in days either side of an asked document (XL-1's `LINK_DAYS`).
pub const WINDOW_DAYS: i64 = 14;
/// At most this many pairs of rows are asked about in one read.
const PAIRS_MAX: usize = 24;
/// SM-4: at most this many of an open row's `later` candidates (newest first) are tested before [`keep`] picks the shown ones.
pub const SCAN_MAX: usize = 8;
/// SM-4: an open row shows at most this many `later` rows: its own first, then other items' rows in the places left.
pub const KEEP: usize = 2;

/// SM-4 (debt10-fix SM-TRUNC): the `later` rows an open row `r` shows, from its pruned candidates (newest first): the [`KEEP`]
/// newest that are not [`OTHER_ITEM`], then the newest that are, while fewer than [`KEEP`] rows are kept; in their order. Keeping the
/// two newest BEFORE [`prune`] cut the row's own closer whenever two sibling tickets' rows were newer. A candidate older than the
/// [`KEEP`] newest is the row's own only on evidence that it is: a row of the same document, or one that names the same object
/// ([`names_same`]); the older a candidate, the likelier it is a sibling no slot tells apart (`... is associated with 3 open findings`).
/// A row shows at most [`KEEP`] rows as before, so the page holds as many bytes of `later` rows.
#[must_use]
pub fn keep(r: &Value, found: Vec<Value>) -> Vec<Value> {
    let ok = |j: usize, x: &Value| {
        s(x, "relation") != OTHER_ITEM
            && (j < KEEP || doc_of(x) == doc_of(r) || names_same(s(r, "text"), s(x, "text")))
    };
    let own = found
        .iter()
        .enumerate()
        .filter(|(j, x)| ok(*j, x))
        .count()
        .min(KEEP);
    let (mut mine, mut other) = (0, 0);
    found
        .into_iter()
        .enumerate()
        .filter(|(j, x)| {
            if ok(*j, x) {
                mine += 1;
                mine <= KEEP
            } else if s(x, "relation") == OTHER_ITEM {
                other += 1;
                other + own <= KEEP
            } else {
                false
            }
        })
        .map(|(_, x)| x)
        .collect()
}

/// SM-4: do two row texts name the same object: a slot of [`object_slots`] both fill, the values of one holding the other's?
#[must_use]
pub fn names_same(a: &str, b: &str) -> bool {
    let (x, y) = (object_slots(a), object_slots(b));
    x.iter()
        .zip(&y)
        .any(|(p, q)| !p.is_empty() && !q.is_empty() && (p.is_subset(q) || q.is_subset(p)))
}

/// SM-1's object slots of a text (DP-1's, `tks_asks::objects`, without the registry's people): slot 0 the ids by shape (DP-1's
/// reader, [`tks_asks::closure::ids_in`]: `PREFIX-123`, a capital and 7+ digits, a UUID), then one slot per slot name of the site
/// profile's `object_shapes` (`tks_site`; an infrastructure account, a region or a zone of the organisation), in their order. Lower
/// case.
#[must_use]
pub fn object_slots(text: &str) -> Vec<BTreeSet<String>> {
    let shapes = &tks_site::site().object_shapes;
    let mut names: Vec<&str> = Vec::new();
    for sh in shapes {
        if !names.contains(&sh.slot.as_str()) {
            names.push(&sh.slot);
        }
    }
    let mut out: Vec<BTreeSet<String>> = vec![BTreeSet::new(); 1 + names.len()];
    out[0] = tks_asks::closure::ids_in(text)
        .into_iter()
        .map(|i| i.to_lowercase())
        .collect();
    for sh in shapes {
        let i = 1 + names.iter().position(|n| *n == sh.slot).unwrap_or(0);
        for m in sh.pattern.find_iter(text) {
            out[i].insert(m.as_str().to_lowercase());
        }
    }
    out
}

/// SM-1 (DP-1's test): do two row texts name different objects: a slot of [`object_slots`] both fill with values neither of which
/// holds the other's?
#[must_use]
pub fn names_apart(a: &str, b: &str) -> bool {
    let (x, y) = (object_slots(a), object_slots(b));
    x.iter()
        .zip(&y)
        .any(|(p, q)| !p.is_empty() && !q.is_empty() && !p.is_subset(q) && !q.is_subset(p))
}

/// SM-2: may a row be templated boilerplate of its document at all (DP-2's gate before the line test)? Its quote has at least
/// [`TEMPLATE_MIN_WORDS`] words, and holds no digit unless the row is an event.
fn may_be_template(r: &Value) -> bool {
    let q = s(r, "quote");
    q.split_whitespace().count() >= TEMPLATE_MIN_WORDS
        && (s(r, "record_kind") == "event" || !q.chars().any(|c| c.is_ascii_digit()))
}

/// The comparison form of a template line: [`crate::xlink::line_form`] (numbers folded to `#`), and a month name (or its 3+ letter
/// start) next to a `#` folded too, so a notice stamped `updated on 23 Nov` and one stamped `09 Dec` have one form.
#[must_use]
pub fn template_form(line: &str) -> String {
    const MONTHS: &str =
        "january february march april may june july august september october november december";
    let f = crate::xlink::line_form(line);
    let w: Vec<&str> = f.split(' ').collect();
    let mut out = String::new();
    for (i, x) in w.iter().enumerate() {
        let near = (i > 0 && w[i - 1] == "#") || w.get(i + 1) == Some(&"#");
        let month = x.len() >= 3 && MONTHS.split(' ').any(|m| m.starts_with(x));
        if i > 0 {
            out.push(' ');
        }
        out.push_str(if near && month { "#" } else { x });
    }
    out
}

fn doc_of(r: &Value) -> &str {
    s(r, "doc_id").trim_end_matches(".md")
}

/// SM-1 and SM-2 over the `later` rows of the open rows (`(open row, its later rows)`): a row of another document is marked
/// [`OTHER_ITEM`] when it names another object than the open row (SM-1), or when both rows are templated boilerplate of documents
/// about different subjects (SM-2, one [`crate::xlink::LINKS_OP`] read with every such pair; a backend without it leaves them as they are).
pub(crate) fn prune(run: &mut Run<'_>, cands: &mut [(&Value, Vec<Value>)], as_of: Option<&str>) {
    // SM-1 on every pair; SM-2's pairs (both rows may be templated) are asked in one read and answered in this order
    let mut ask: Vec<Value> = Vec::new();
    let mut at: Vec<(usize, usize)> = Vec::new();
    // SM-4: each row's two newest candidates are asked first (in row order), then the older ones, so the [`PAIRS_MAX`] budget goes
    // where it went before the older candidates were tested
    for older in [false, true] {
        for (i, (r, found)) in cands.iter_mut().enumerate() {
            for (j, x) in found.iter_mut().enumerate() {
                if (j >= KEEP) != older || doc_of(x) == doc_of(r) {
                    continue;
                }
                if names_apart(s(r, "text"), s(x, "text")) {
                    x["relation"] = json!(OTHER_ITEM);
                } else if may_be_template(r) && may_be_template(x) && ask.len() < PAIRS_MAX {
                    ask.push(json!([doc_of(r), s(r, "quote"), doc_of(x), s(x, "quote")]));
                    at.push((i, j));
                }
            }
        }
    }
    if ask.is_empty() {
        return;
    }
    let got = run.call(
        crate::xlink::LINKS_OP,
        json!({"anchors": [], "pairs": ask, "days": WINDOW_DAYS, "until": as_of}),
    );
    for ((i, j), b) in at
        .into_iter()
        .zip(got.get("apart").and_then(Value::as_array).into_iter().flatten())
    {
        if *b == true {
            cands[i].1[j]["relation"] = json!(OTHER_ITEM);
        }
    }
}

/// A pair's side `i` (0 or 1): its document and quote.
pub(crate) fn side(p: &Value, i: usize) -> (&str, &str) {
    (
        p[2 * i].as_str().unwrap_or("").trim_end_matches(".md"),
        p[2 * i + 1].as_str().unwrap_or(""),
    )
}

/// SM-2 over the pairs `[doc, quote, other doc, other quote]` (asked through [`crate::xlink::LINKS_OP`], which reads the window of
/// the documents they name): per pair, are both quotes templated boilerplate of their documents (see the module docs; XP-1's line
/// test with DP-2's rules) and the documents' subjects ([`crate::xlink::thread_of`]) different?
pub(crate) fn apart(people: &HashSet<String>, pairs: &[Value], window: &[(&str, &str)]) -> Vec<bool> {
    let mut docs: Vec<(&str, &str, Vec<String>)> = Vec::new();
    for (d, q) in pairs.iter().flat_map(|p| [side(p, 0), side(p, 1)]) {
        match docs.iter_mut().find(|x| x.0 == d) {
            Some(x) => x.2.push(q.to_string()),
            None => docs.push((
                d,
                window.iter().find(|w| w.0 == d).map_or("", |w| w.1),
                vec![q.to_string()],
            )),
        }
    }
    // a template line (numbers and dates folded); a body line without an author is asked too; a service account's message is no
    // automation's unless its line is a template line
    let rules = crate::xlink::Rules {
        form: template_form,
        machine: false,
        authorless: true,
    };
    let lines = crate::xlink::automation_lines(people, &docs, window, rules);
    let subject = |(d, q): (&str, &str)| {
        lines
            .get(d)
            .filter(|l| crate::xlink::by_automation(&json!({"quote": q}), l, template_form))
            .map(|_| crate::xlink::thread_of(d, docs.iter().find(|x| x.0 == d).map_or("", |x| x.1)))
    };
    pairs
        .iter()
        .map(|p| matches!((subject(side(p, 0)), subject(side(p, 1))), (Some(a), Some(b)) if a != b))
        .collect()
}
